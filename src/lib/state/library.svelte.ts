import { SvelteSet } from 'svelte/reactivity';
import { api, type ApiError, type BookPage, type BookRow, type Cursor, type SortSpec } from '../api';
import { COLUMN_DEFS, isCustomKey, type ColumnKey, type ListSort } from '../columns';
import { t } from '../i18n';
import { wireSort } from './custom.svelte';
import { ui } from './ui.svelte';

export type SortDirection = 'asc' | 'desc';

/** Строки приходят из ядра порциями по CHUNK; в памяти держим не больше MAX_CHUNKS порций. */
const CHUNK = 100;
const MAX_CHUNKS = 40;
/**
 * Сколько порций может грузиться одновременно. Запросы к базе идут по одному соединению,
 * поэтому при быстрой прокрутке очередь из пролистанных порций задержала бы нужные.
 */
const MAX_LOADS = 2;
const SORT_STORAGE_KEY = 'burma.sort';
/** Столбцы, которые при первом щелчке сортируются по убыванию (сначала новые, лучшие, большие). */
const DESCENDING_FIRST = new Set<ColumnKey>(['added', 'rating', 'size', 'published']);

interface Chunk {
  generation: number;
  rows: BookRow[];
  /** Курсор для следующей порции (keyset-пагинация). */
  next: Cursor | null;
}

interface ReloadRequest {
  query: string;
  sort: ListSort;
  /** Список заведомо новый (другая библиотека): прокрутка в начало, даже если поиск тот же. */
  fresh: boolean;
  /** Заодно перечитать сведения о библиотеке (после изменений в ней). */
  withInfo: boolean;
}

function loadSort(): ListSort {
  try {
    const saved = JSON.parse(localStorage.getItem(SORT_STORAGE_KEY) ?? 'null') as Partial<ListSort> | null;
    const column = String(saved?.column ?? '');
    if (saved && (COLUMN_DEFS.has(column) || isCustomKey(column))) {
      return { column: saved.column as ColumnKey, descending: Boolean(saved.descending) };
    }
  } catch {
    // испорченная запись — сортировка по умолчанию
  }
  return { column: 'title', descending: false };
}

const sameSort = (a: ListSort, b: ListSort) => a.column === b.column && a.descending === b.descending;

/**
 * Список книг: поиск, сортировка, порции строк, выделение, текущая книга.
 * Вся библиотека в память не грузится: строки запрашиваются для видимой области.
 */
class LibraryState {
  path = $state('');
  error = $state<ApiError | null>(null);
  loaded = $state(false);
  /** Книг в библиотеке всего (в текущей виртуальной библиотеке, если она выбрана). */
  libraryTotal = $state(0);
  /** Текущая виртуальная библиотека. */
  virtualLibrary = $state<string | null>(null);
  /** Книг в текущем списке (с учётом поиска). */
  total = $state(0);
  /** Растёт при каждой загруженной порции — таблица и сетка перечитывают строки. */
  revision = $state(0);
  /** Растёт при изменениях библиотеки — дерево фильтров и подробности перечитывают данные. */
  dataVersion = $state(0);
  /** Растёт, когда список новый (поиск, сортировка): таблица и сетка прокручиваются в начало. */
  scrollResets = $state(0);
  /** Сколько миллисекунд занял последний поиск или сортировка (до прихода данных). */
  lastReloadMs = $state(0);

  /** id выделенных книг. */
  readonly selected = new SvelteSet<number>();
  /** Строка, от которой считается выделение с Shift. */
  anchorIndex = $state<number | null>(null);
  /** Строка с фокусом клавиатуры. */
  currentIndex = $state<number | null>(null);
  /** Книга в панели подробностей. */
  currentId = $state<number | null>(null);

  /** Текст в строке поиска. */
  query = $state('');
  /** Запрос, по которому показан список. */
  appliedQuery = $state('');
  /** Сортировка показанного списка. */
  sortColumn = $state<ColumnKey>('title');
  sortDirection = $state<SortDirection>('asc');

  #chunks = new Map<number, Chunk>();
  #pending = new Map<number, Promise<void>>();
  /** Порции, нужные для показа сейчас (по порядку важности); пролистанные сюда не попадают. */
  #queue: number[] = [];
  #generation = 0;
  #lastChunk = 0;
  /** Номер последнего запроса поиска/сортировки: ответы на устаревшие запросы отбрасываются. */
  #reloadSeq = 0;
  /** Последний запрошенный поиск и сортировка (ответ на них мог ещё не прийти). */
  #requested: { query: string; sort: ListSort };

  constructor() {
    const sort = loadSort();
    this.sortColumn = sort.column;
    this.sortDirection = sort.descending ? 'desc' : 'asc';
    this.#requested = { query: '', sort };
  }

  get sort(): ListSort {
    return { column: this.sortColumn, descending: this.sortDirection === 'desc' };
  }

  /** Текущая сортировка для команд ядра. */
  get apiSort(): SortSpec {
    return wireSort(this.sort);
  }

  /**
   * Первая порция и число найденных книг приходят одним запросом, после чего список
   * заменяется целиком: старые строки видны до прихода новых, пустого кадра нет.
   */
  async #reload(request: ReloadRequest): Promise<void> {
    const seq = ++this.#reloadSeq;
    this.#requested = { query: request.query, sort: request.sort };
    const started = performance.now();
    try {
      let listError: unknown = null;
      const [page, info] = await Promise.all([
        api.listBooks(wireSort(request.sort), request.query, 0, CHUNK, null, true).catch((err: unknown) => {
          // Библиотека недоступна — об этом скажут сведения о ней, список будет пуст.
          if (!request.withInfo) throw err;
          listError = err;
          return null;
        }),
        request.withInfo ? api.libraryInfo() : null,
      ]);
      if (seq !== this.#reloadSeq) return;
      if (info) {
        this.path = info.path;
        this.error = info.error;
        this.libraryTotal = info.total;
        this.virtualLibrary = info.virtualLibrary;
      }
      if (!page && !info?.error) throw listError;
      this.#apply(request, page ?? { rows: [], next: null, total: 0 });
      this.lastReloadMs = performance.now() - started;
    } catch (err) {
      if (seq === this.#reloadSeq) this.#requested = { query: this.appliedQuery, sort: this.sort };
      throw err;
    }
  }

  #apply(request: ReloadRequest, page: BookPage): void {
    const sortChanged = !sameSort(request.sort, this.sort);
    const fresh = request.fresh || !this.loaded || request.query !== this.appliedQuery || sortChanged;
    this.appliedQuery = request.query;
    this.sortColumn = request.sort.column;
    this.sortDirection = request.sort.descending ? 'desc' : 'asc';
    if (sortChanged) localStorage.setItem(SORT_STORAGE_KEY, JSON.stringify(request.sort));
    this.total = page.total ?? page.rows.length;
    this.#generation++;
    this.#pending.clear();
    this.#queue = [];
    if (fresh) {
      this.#chunks.clear();
      this.anchorIndex = null;
      this.currentIndex = null;
      this.scrollResets++;
    }
    this.#chunks.set(0, { generation: this.#generation, rows: page.rows, next: page.next });
    this.loaded = true;
    this.revision++;
  }

  /** Сведения о библиотеке и первая порция строк — до показа окна. */
  async preload(): Promise<void> {
    await this.#reload({ query: '', sort: this.#requested.sort, fresh: true, withInfo: true });
  }

  /** Перечитать после изменений в библиотеке; загруженные строки видны, пока не придут свежие. */
  async refresh(): Promise<void> {
    await this.#reload({ ...this.#requested, fresh: false, withInfo: true });
    this.dataVersion++;
  }

  /** Открыта другая библиотека: поиск и выделение сбрасываются. */
  async reset(): Promise<void> {
    this.clearSelection();
    this.query = '';
    await this.#reload({ query: '', sort: this.#requested.sort, fresh: true, withInfo: true });
    this.dataVersion++;
  }

  /** Сменилась виртуальная библиотека: список с начала, выделение сбрасывается. */
  async rescope(): Promise<void> {
    this.clearSelection();
    await this.#reload({ ...this.#requested, fresh: true, withInfo: true });
    this.dataVersion++;
  }

  /** Показать книги по строке поиска (если она изменилась). */
  async applyQuery(query: string): Promise<void> {
    const q = query.trim();
    if (q === this.#requested.query) return;
    try {
      await this.#reload({ query: q, sort: this.#requested.sort, fresh: false, withInfo: false });
    } catch (err) {
      console.error('search', err);
      ui.notify(t.search.failed);
    }
  }

  /** Поставить строку поиска и сразу искать. */
  async search(query: string): Promise<void> {
    this.query = query;
    await this.applyQuery(query);
  }

  /** Сортировка по столбцу; повторный выбор того же столбца меняет направление. */
  async toggleSort(column: ColumnKey): Promise<void> {
    const current = this.#requested.sort;
    const descending = current.column === column ? !current.descending : DESCENDING_FIRST.has(column);
    try {
      await this.#reload({ query: this.#requested.query, sort: { column, descending }, fresh: false, withInfo: false });
    } catch (err) {
      console.error('sort', err);
      ui.notify(t.search.failed);
    }
  }

  #fresh(c: number): Chunk | undefined {
    const chunk = this.#chunks.get(c);
    return chunk && chunk.generation === this.#generation ? chunk : undefined;
  }

  /** Строка по номеру, если её порция уже загружена (устаревшая — тоже: она видна до обновления). */
  #rowAt(index: number): BookRow | undefined {
    const c = Math.floor(index / CHUNK);
    return this.#chunks.get(c)?.rows[index - c * CHUNK];
  }

  /**
   * Видимые строки с first по last - 1 (undefined — порция ещё грузится). Недостающие порции
   * этого диапазона ставятся в очередь вместо прежних: пролистанные порции не запрашиваются.
   * Когда видимое загружено, заранее подгружаются соседние порции.
   */
  rows(first: number, last: number): (BookRow | undefined)[] {
    const out: (BookRow | undefined)[] = [];
    const missing: number[] = [];
    for (let i = first; i < last; i++) {
      const c = Math.floor(i / CHUNK);
      if (!this.#fresh(c) && !missing.includes(c)) missing.push(c);
      out.push(this.#rowAt(i));
    }
    if (missing.length === 0 && last > first) {
      const lastChunk = Math.ceil(this.total / CHUNK) - 1;
      for (const c of [Math.floor((last - 1) / CHUNK) + 1, Math.floor(first / CHUNK) - 1]) {
        if (c >= 0 && c <= lastChunk && !this.#fresh(c)) missing.push(c);
      }
    }
    this.#queue = missing;
    this.#pump();
    return out;
  }

  #pump(): void {
    while (this.#pending.size < MAX_LOADS && this.#queue.length > 0) {
      const c = this.#queue.shift()!;
      if (!this.#pending.has(c) && !this.#fresh(c)) void this.#load(c);
    }
  }

  #load(c: number): Promise<void> {
    const existing = this.#pending.get(c);
    if (existing) return existing;
    const generation = this.#generation;
    const previous = this.#chunks.get(c - 1);
    // Следующая порция сразу за загруженной — по курсору, без OFFSET.
    const after = previous && previous.generation === generation ? previous.next : null;
    this.#lastChunk = c;
    const promise = api
      .listBooks(wireSort(this.sort), this.appliedQuery, c * CHUNK, CHUNK, after)
      .then((page) => {
        if (generation !== this.#generation) return;
        this.#chunks.set(c, { generation, rows: page.rows, next: page.next });
        this.#evict();
        this.revision++;
      })
      .catch((err) => console.error('list_books', err))
      .finally(() => {
        if (this.#pending.get(c) === promise) this.#pending.delete(c);
        this.#pump();
      });
    this.#pending.set(c, promise);
    return promise;
  }

  /** Выбрасывает порции, дальше всего отстоящие от последней запрошенной. */
  #evict(): void {
    while (this.#chunks.size > MAX_CHUNKS) {
      let farthest = -1;
      let distance = -1;
      for (const c of this.#chunks.keys()) {
        const d = Math.abs(c - this.#lastChunk);
        if (d > distance) [farthest, distance] = [c, d];
      }
      this.#chunks.delete(farthest);
    }
  }

  async #idAt(index: number): Promise<number | undefined> {
    const c = Math.floor(index / CHUNK);
    const row = this.#fresh(c)?.rows[index - c * CHUNK];
    if (row) return row.id;
    const [id] = await api.bookIds(wireSort(this.sort), this.appliedQuery, index, 1);
    return id;
  }

  #setCurrent(index: number, id: number | undefined): void {
    this.currentIndex = index;
    if (id !== undefined) this.currentId = id;
  }

  async selectOnly(index: number): Promise<void> {
    const id = await this.#idAt(index);
    if (id === undefined) return;
    this.selected.clear();
    this.selected.add(id);
    this.anchorIndex = index;
    this.#setCurrent(index, id);
  }

  async toggle(index: number): Promise<void> {
    const id = await this.#idAt(index);
    if (id === undefined) return;
    if (this.selected.has(id)) this.selected.delete(id);
    else this.selected.add(id);
    this.anchorIndex = index;
    this.#setCurrent(index, id);
  }

  /** Выделяет строки от якоря до index; additive — добавить к выделению (Ctrl+Shift). */
  async selectRange(index: number, additive: boolean): Promise<void> {
    const anchor = this.anchorIndex ?? index;
    const [from, to] = anchor <= index ? [anchor, index] : [index, anchor];
    const ids = await api.bookIds(wireSort(this.sort), this.appliedQuery, from, to - from + 1);
    if (!additive) this.selected.clear();
    for (const id of ids) this.selected.add(id);
    this.anchorIndex = anchor;
    this.#setCurrent(index, await this.#idAt(index));
  }

  /** Выделение мышью: Ctrl — переключить, Shift — диапазон, Ctrl+Shift — добавить диапазон. */
  click(index: number, e: MouseEvent): void {
    const ctrl = e.ctrlKey || e.metaKey;
    if (e.shiftKey) void this.selectRange(index, ctrl);
    else if (ctrl) void this.toggle(index);
    else void this.selectOnly(index);
  }

  /** id всех книг текущего списка по порядку. */
  listIds(): Promise<number[]> {
    return api.bookIds(wireSort(this.sort), this.appliedQuery, 0, this.total);
  }

  async selectAll(): Promise<void> {
    const ids = await this.listIds();
    for (const id of ids) this.selected.add(id);
  }

  /** id выделенных книг в порядке текущего списка. */
  async selectedInListOrder(): Promise<number[]> {
    if (this.selected.size <= 1) return [...this.selected];
    const ids = await this.listIds();
    const ordered = ids.filter((id) => this.selected.has(id));
    // Выделенные книги, которых нет в текущем списке (скрыты поиском), — в конце.
    const listed = new Set(ordered);
    for (const id of this.selected) if (!listed.has(id)) ordered.push(id);
    return ordered;
  }

  clearSelection(): void {
    this.selected.clear();
    this.anchorIndex = null;
    this.currentIndex = null;
    this.currentId = null;
  }
}

export const library = new LibraryState();
