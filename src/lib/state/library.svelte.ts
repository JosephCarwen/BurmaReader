import { SvelteSet } from 'svelte/reactivity';
import { api, type ApiError, type BookRow, type SortSpec } from '../api';
import type { ColumnKey } from '../columns';

export type SortDirection = 'asc' | 'desc';

/** Строки приходят из ядра порциями по CHUNK; в памяти держим не больше MAX_CHUNKS порций. */
const CHUNK = 100;
const MAX_CHUNKS = 40;

/** Столбцы, по которым ядро уже умеет сортировать (остальные — на этапе 3). */
const SORTABLE: Partial<Record<ColumnKey, SortSpec['column']>> = { title: 'title', added: 'added' };

interface Chunk {
  generation: number;
  rows: BookRow[];
}

/**
 * Список книг: размер, порции строк, выделение, текущая книга, сортировка, строка поиска.
 * Вся библиотека в память не грузится: строки запрашиваются для видимой области.
 */
class LibraryState {
  path = $state('');
  error = $state<ApiError | null>(null);
  loaded = $state(false);
  total = $state(0);
  /** Растёт при каждой загруженной порции — таблица и сетка перечитывают строки. */
  revision = $state(0);
  /** Растёт при изменениях библиотеки — дерево фильтров и подробности перечитывают данные. */
  dataVersion = $state(0);

  /** id выделенных книг. */
  readonly selected = new SvelteSet<number>();
  /** Строка, от которой считается выделение с Shift. */
  anchorIndex = $state<number | null>(null);
  /** Строка с фокусом клавиатуры. */
  currentIndex = $state<number | null>(null);
  /** Книга в панели подробностей. */
  currentId = $state<number | null>(null);

  query = $state('');
  sortColumn = $state<ColumnKey>('title');
  sortDirection = $state<SortDirection>('asc');

  #chunks = new Map<number, Chunk>();
  #pending = new Map<number, Promise<void>>();
  #generation = 0;
  #lastChunk = 0;

  get sort(): SortSpec {
    return { column: SORTABLE[this.sortColumn] ?? 'title', descending: this.sortDirection === 'desc' };
  }

  isSortable(column: ColumnKey): boolean {
    return column in SORTABLE;
  }

  /**
   * Перечитывает сведения о библиотеке. Загруженные строки остаются на экране,
   * пока не придут свежие, поэтому таблица не мигает во время импорта.
   */
  async refresh(options: { keepRows?: boolean } = {}): Promise<void> {
    const info = await api.libraryInfo();
    this.path = info.path;
    this.error = info.error;
    this.total = info.total;
    this.loaded = true;
    this.#generation++;
    this.#pending.clear();
    if (!options.keepRows) this.#chunks.clear();
    this.dataVersion++;
    this.revision++;
  }

  /** Сведения о библиотеке и первая порция строк — до показа окна. */
  async preload(): Promise<void> {
    await this.refresh();
    if (this.total > 0) await this.#load(0);
  }

  /** Строка по номеру или undefined, если её порция ещё загружается. */
  rowAt(index: number): BookRow | undefined {
    const c = Math.floor(index / CHUNK);
    const chunk = this.#chunks.get(c);
    if (!chunk || chunk.generation !== this.#generation) void this.#load(c);
    return chunk?.rows[index - c * CHUNK];
  }

  #load(c: number): Promise<void> {
    const existing = this.#pending.get(c);
    if (existing) return existing;
    const generation = this.#generation;
    this.#lastChunk = c;
    const promise = api
      .listBooks(this.sort, '', c * CHUNK, CHUNK)
      .then(({ rows }) => {
        if (generation !== this.#generation) return;
        this.#chunks.set(c, { generation, rows });
        this.#evict();
        this.revision++;
      })
      .catch((err) => console.error('list_books', err))
      .finally(() => {
        if (this.#pending.get(c) === promise) this.#pending.delete(c);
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
    const row = this.rowAt(index);
    if (row) return row.id;
    const [id] = await api.bookIds(this.sort, '', index, 1);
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
    const ids = await api.bookIds(this.sort, '', from, to - from + 1);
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

  async selectAll(): Promise<void> {
    const ids = await api.bookIds(this.sort, '', 0, this.total);
    for (const id of ids) this.selected.add(id);
  }

  clearSelection(): void {
    this.selected.clear();
    this.anchorIndex = null;
    this.currentIndex = null;
    this.currentId = null;
  }

  /** Возвращает false, если по столбцу пока нельзя сортировать. */
  toggleSort(column: ColumnKey): boolean {
    if (!this.isSortable(column)) return false;
    if (this.sortColumn === column) {
      this.sortDirection = this.sortDirection === 'asc' ? 'desc' : 'asc';
    } else {
      this.sortColumn = column;
      this.sortDirection = column === 'added' ? 'desc' : 'asc';
    }
    // Номера строк после сортировки другие; выделение по id сохраняется.
    this.anchorIndex = null;
    this.currentIndex = null;
    this.#generation++;
    this.#pending.clear();
    this.#chunks.clear();
    this.revision++;
    return true;
  }
}

export const library = new LibraryState();
