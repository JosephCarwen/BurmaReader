/** Поиск по книге в окне читалки: запрос, найденное (по мере поиска), текущее совпадение и подсветка. */
import * as CFI from '../../vendor/foliate-js/epubcfi.js';
import type { Location, View } from '../../vendor/foliate-js/view.js';
import { foldQuery, rangesIn, searchable, searchBook, TEXT_LAYER_EVENT, type SearchHit } from './search';

/** Больше совпадений не ищется: подсветка и список остаются быстрыми. */
export const MAX_HITS = 5000;
/** Имена подсветки ::highlight() в стилях страниц (settings.svelte.ts, pdf.ts). */
const ALL = 'burma-search';
const CURRENT = 'burma-search-current';

interface Host {
  readonly view: View | null;
  readonly location: Location | null;
  readonly fixedLayout: boolean;
  goTo(cfi: string): void;
}

type PageWindow = Window & typeof globalThis;

/** Номер первого совпадения не раньше места here (CFI); hits.length — все раньше. Совпадения — по порядку книги. */
function firstFrom(hits: SearchHit[], here: string): number {
  let lo = 0;
  let hi = hits.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (CFI.compare(hits[mid].cfi, here) < 0) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

function unmark(doc: Document): void {
  const registry = (doc.defaultView as PageWindow | null)?.CSS?.highlights;
  registry?.delete(ALL);
  registry?.delete(CURRENT);
}

export class SearchState {
  /** Запрос, по которому искали (как его ввели); пустой — поиска нет. */
  query = $state('');
  hits = $state.raw<SearchHit[]>([]);
  /** Текущее совпадение (номер в hits); −1 — к найденному ещё не переходили. */
  current = $state(-1);
  running = $state(false);
  /** Доля просмотренных разделов. */
  progress = $state(0);
  /** Найдено больше MAX_HITS: показаны первые. */
  truncated = $state(false);
  /** Поиск прошёл, а текста в книге нет (скан без распознанного текста). */
  noText = $state(false);

  readonly #host: Host;
  /** Запрос в виде для поиска (foldQuery). */
  #folded = '';
  /** Номер поиска: новый запрос останавливает прежний. */
  #run = 0;
  /** Перейти к первому совпадению от текущего места, как только оно найдётся. */
  #jump = false;
  #bySection = new Map<number, SearchHit[]>();
  /** Совпадения в загруженных документах: диапазоны по порядку. */
  #ranges = new WeakMap<Document, Range[]>();
  /** Подсветка на страницах: видна, пока открыта панель поиска, и после перехода к совпадению. */
  #visible = false;

  constructor(host: Host) {
    this.#host = host;
  }

  /** Есть ли в книге текст для поиска (в комиксах нет). */
  get available(): boolean {
    const view = this.#host.view;
    return !!view && searchable(view.book);
  }

  /** Ищет text; jump — перейти к первому совпадению от текущего места. */
  async start(text: string, jump = true): Promise<void> {
    const view = this.#host.view;
    this.clear();
    const query = foldQuery(text);
    if (!view || !query) return;
    const run = this.#run;
    this.query = text;
    this.#folded = query;
    this.#jump = jump;
    this.running = true;
    // Сначала — от текущего раздела до конца книги (к ближайшему совпадению можно перейти сразу), потом с начала.
    const from = this.#host.location?.section?.current ?? 0;
    const head: SearchHit[] = [];
    const tail: SearchHit[] = [];
    let chars = 0;
    try {
      const parts = searchBook(view, query, {
        from,
        limit: () => MAX_HITS - head.length - tail.length,
        cancelled: () => run !== this.#run,
      });
      for await (const part of parts) {
        chars += part.chars;
        this.progress = part.progress;
        if (part.hits.length) {
          this.#bySection.set(part.index, part.hits);
          if (part.index >= from) tail.push(...part.hits);
          else {
            // Найденное в начале книги встаёт перед прежним: текущее совпадение сдвигается.
            if (this.current >= head.length) this.current += part.hits.length;
            head.push(...part.hits);
          }
          this.hits = head.concat(tail);
          this.#markLoaded(part.index);
          if (this.#jump) this.#jumpAhead(false);
        }
        if (head.length + tail.length >= MAX_HITS) {
          this.truncated = part.total > part.hits.length || part.progress < 1;
          break;
        }
      }
    } finally {
      if (run === this.#run) {
        this.running = false;
        this.noText = chars === 0;
        if (this.#jump) this.#jumpAhead(true);
      }
    }
  }

  /** Сбрасывает поиск и подсветку. */
  clear(): void {
    this.#run++;
    this.query = '';
    this.hits = [];
    this.current = -1;
    this.running = false;
    this.progress = 0;
    this.truncated = false;
    this.noText = false;
    this.#folded = '';
    this.#jump = false;
    this.#bySection.clear();
    this.#ranges = new WeakMap();
    for (const { doc } of this.#host.view?.renderer.getContents() ?? []) unmark(doc);
  }

  /** Показать подсветку найденного (открыта панель поиска). */
  show(): void {
    if (this.#visible) return;
    this.#visible = true;
    this.#markAll();
  }

  /** Спрятать подсветку (панель поиска закрыта); найденное остаётся, F3 покажет его снова. */
  hide(): void {
    if (!this.#visible) return;
    this.#visible = false;
    this.#markAll();
  }

  /** Переход к совпадению i. */
  go(i: number): void {
    const hit = this.hits[i];
    if (!hit) return;
    this.#jump = false;
    this.current = i;
    this.#visible = true;
    this.#host.goTo(hit.cfi);
    this.#markAll();
  }

  /** Следующее (dir = 1) или предыдущее совпадение; первое — от текущего места в книге. */
  step(dir: 1 | -1): void {
    const count = this.hits.length;
    if (count === 0) return;
    if (this.current >= 0) {
      this.go((this.current + dir + count) % count);
      return;
    }
    const here = this.#host.location?.cfi;
    const at = here ? firstFrom(this.hits, here) : 0;
    this.go(((dir > 0 ? at : at - 1) + count) % count);
  }

  /** Первое совпадение от текущего места; done — поиск кончился (тогда хотя бы первое в книге). */
  #jumpAhead(done: boolean): void {
    const here = this.#host.location?.cfi;
    const i = here ? firstFrom(this.hits, here) : 0;
    if (i < this.hits.length) this.go(i);
    else if (done && this.hits.length) this.go(0);
  }

  /** Загружен документ раздела: подсветить найденное (у PDF — когда готов слой текста). */
  attach(doc: Document, index: number): void {
    if (this.#host.fixedLayout) {
      doc.addEventListener(TEXT_LAYER_EVENT, () => {
        this.#ranges.delete(doc);
        this.mark(doc, index);
      });
    } else this.mark(doc, index);
  }

  /** Подсвечивает найденное в загруженном документе раздела index (и текущее совпадение). */
  mark(doc: Document, index: number): void {
    const win = doc.defaultView as PageWindow | null;
    const registry = win?.CSS?.highlights;
    if (!win || !registry) return;
    if (!this.#visible || !this.#folded || !this.#bySection.has(index)) {
      unmark(doc);
      return;
    }
    let ranges = this.#ranges.get(doc);
    if (!ranges) {
      const root = this.#host.fixedLayout ? doc.querySelector('.textLayer') : doc.body;
      if (!root) return;
      ranges = rangesIn(root, this.#folded);
      this.#ranges.set(doc, ranges);
    }
    registry.set(ALL, new win.Highlight(...ranges));
    const current = this.hits[this.current];
    const range = current?.index === index ? ranges[current.nth] : undefined;
    if (range) registry.set(CURRENT, new win.Highlight(range));
    else registry.delete(CURRENT);
  }

  #markAll(): void {
    for (const { doc, index } of this.#host.view?.renderer.getContents() ?? []) this.mark(doc, index ?? -1);
  }

  #markLoaded(index: number): void {
    for (const content of this.#host.view?.renderer.getContents() ?? []) {
      if (content.index === index) this.mark(content.doc, index);
    }
  }
}
