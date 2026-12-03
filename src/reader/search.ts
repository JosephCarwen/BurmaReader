/**
 * Поиск по тексту книги. Без учёта регистра, «ё» = «е»; ударения, мягкие переносы и невидимые
 * знаки не мешают, пробелы и границы абзацев — один пробел. Встроенный поиск foliate-js без учёта
 * регистра сравнивает строки через Intl.Collator в каждой позиции текста — секунды на книгу.
 * Найденное на странице подсвечивается CSS Custom Highlight API (::highlight(burma-search)):
 * без своих элементов на странице и без перерисовки при вёрстке.
 */
import type { Book } from '../../vendor/foliate-js/types';
import type { TocItem, View } from '../../vendor/foliate-js/view.js';

/** Текст раздела по кускам (текстовые узлы документа или строки страницы PDF). */
export interface TextChunks {
  strs: string[];
  /** Перед куском — граница абзаца или строки (как пробел). */
  gaps: boolean[];
}

export interface DocText extends TextChunks {
  nodes: Node[];
  /** Перед куском — граница абзаца (не только <br>): для чтения вслух — пауза. */
  blocks: boolean[];
}

export interface Excerpt {
  pre: string;
  match: string;
  post: string;
}

export interface SearchHit {
  /** Раздел книги (у PDF — страница). */
  index: number;
  /** Номер совпадения в разделе: по нему совпадение находится на загруженной странице. */
  nth: number;
  cfi: string;
  excerpt: Excerpt;
  chapter: string | null;
  /** Место в книге, 0–1. */
  fraction: number;
}

/** Найденное в разделе и сколько в нём текста (0 — текста нет: скан, комикс). */
export interface SectionResult {
  index: number;
  hits: SearchHit[];
  /** Совпадений в разделе (hits — не больше limit()). */
  total: number;
  chars: number;
  /** Доля просмотренных разделов. */
  progress: number;
}

/** Событие документа страницы PDF: pdf.js нарисовал слой текста (по нему подсвечивается найденное). */
export const TEXT_LAYER_EVENT = 'burma-textlayer';

/** Поиск отдаёт поток интерфейсу, проработав столько, мс (книга в памяти, MOBI, иначе ищется без перерыва). */
const SLICE_MS = 8;

/** Разделов, которые грузятся заранее, пока ищется в текущем. */
const PREFETCH = 4;
/** Знаков отрывка до и после совпадения. */
const CONTEXT = 60;

const BLOCKS = new Set([
  'address', 'article', 'aside', 'blockquote', 'body', 'caption', 'dd', 'details', 'div', 'dl', 'dt',
  'figcaption', 'figure', 'footer', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'header', 'hgroup', 'hr', 'li',
  'main', 'nav', 'ol', 'p', 'pre', 'section', 'summary', 'table', 'tbody', 'td', 'tfoot', 'th', 'thead',
  'tr', 'ul',
]);
const SKIPPED_ELEMENTS = new Set(['script', 'style', 'template', 'head', 'rt', 'rp']);
const NOTE_TYPES = /(^|\s)(footnote|endnote|note|rearnote)(\s|$)/;
const OPS_NS = 'http://www.idpf.org/2007/ops';

export function isSpace(c: number): boolean {
  return c === 32 || (c >= 9 && c <= 13) || c === 0xa0 || c === 0x1680 || (c >= 0x2000 && c <= 0x200a) || c === 0x2028 || c === 0x2029 || c === 0x202f || c === 0x205f || c === 0x3000;
}

/** Мягкий перенос, знаки нулевой ширины, ударения и «¨» (ё, набранная как е + ¨) — не мешают поиску. */
function isSkipped(c: number): boolean {
  return c === 0xad || (c >= 0x200b && c <= 0x200d) || c === 0x2060 || c === 0xfeff || c === 0x300 || c === 0x301 || c === 0x308;
}

/** Запрос в виде для поиска; пустая строка — искать нечего. */
export function foldQuery(query: string): string {
  return fold({ strs: [query], gaps: [false] }).folded;
}

export interface Haystack {
  /** Текст для поиска: строчные, «ё» → «е», без пропускаемых знаков, пробелы слиты. */
  folded: string;
  /** Тот же текст как в книге (регистр, «ё») — для отрывков. */
  shown: string;
  /** Для каждого знака folded — кусок и смещение в нём. */
  chunkOf: Int32Array;
  offsetOf: Int32Array;
}

const utf16 = new TextDecoder('utf-16le');

export function fold(text: TextChunks): Haystack {
  let total = 0;
  for (const s of text.strs) total += s.length + 1;
  const folded = new Uint16Array(total);
  const shown = new Uint16Array(total);
  const chunkOf = new Int32Array(total);
  const offsetOf = new Int32Array(total);
  let n = 0;
  let space = false;
  text.strs.forEach((str, chunk) => {
    if (text.gaps[chunk]) space = true;
    const lower = str.toLowerCase();
    const same = lower.length === str.length;
    for (let i = 0; i < str.length; i++) {
      const c = str.charCodeAt(i);
      if (isSpace(c)) {
        space = true;
        continue;
      }
      if (isSkipped(c)) continue;
      if (space) {
        if (n > 0) {
          folded[n] = 32;
          shown[n] = 32;
          chunkOf[n] = chunk;
          offsetOf[n] = i;
          n++;
        }
        space = false;
      }
      let f = same ? lower.charCodeAt(i) : String.fromCharCode(c).toLowerCase().charCodeAt(0);
      if (f === 0x451) f = 0x435; // ё → е
      folded[n] = f;
      shown[n] = c;
      chunkOf[n] = chunk;
      offsetOf[n] = i;
      n++;
    }
  });
  return {
    folded: utf16.decode(folded.subarray(0, n)),
    shown: utf16.decode(shown.subarray(0, n)),
    chunkOf: chunkOf.subarray(0, n),
    offsetOf: offsetOf.subarray(0, n),
  };
}

/** Начала совпадений (без перекрытий). */
export function find(folded: string, query: string): number[] {
  const starts: number[] = [];
  for (let at = folded.indexOf(query); at >= 0; at = folded.indexOf(query, at + query.length)) starts.push(at);
  return starts;
}

function excerpt(h: Haystack, start: number, end: number): Excerpt {
  const { shown } = h;
  let from = Math.max(0, start - CONTEXT);
  let to = Math.min(shown.length, end + CONTEXT);
  // Отрывок начинается и кончается на границе слова.
  if (from > 0) {
    const space = shown.indexOf(' ', from);
    if (space >= 0 && space < start) from = space + 1;
  }
  if (to < shown.length) {
    const space = shown.lastIndexOf(' ', to);
    if (space > end) to = space;
  }
  return {
    pre: (from > 0 ? '…' : '') + shown.slice(from, start),
    match: shown.slice(start, end),
    post: shown.slice(end, to) + (to < shown.length ? '…' : ''),
  };
}

function isHiddenNote(el: Element): boolean {
  if (el.localName !== 'aside') return false;
  const type = el.getAttributeNS(OPS_NS, 'type') ?? el.getAttribute('epub:type');
  return !!type && NOTE_TYPES.test(type);
}

/** Текстовые узлы документа по порядку; сноски, которые читалка прячет, пропускаются. */
export function docText(root: Node): DocText {
  const doc = root.ownerDocument ?? (root as Document);
  const nodes: Node[] = [];
  const strs: string[] = [];
  const gaps: boolean[] = [];
  const blocks: boolean[] = [];
  const walker = doc.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT | NodeFilter.SHOW_CDATA_SECTION, {
    acceptNode: (node) => {
      if (node.nodeType !== Node.ELEMENT_NODE) return NodeFilter.FILTER_ACCEPT;
      const el = node as Element;
      if (SKIPPED_ELEMENTS.has(el.localName) || isHiddenNote(el)) return NodeFilter.FILTER_REJECT;
      return el.localName === 'br' ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP;
    },
  });
  let gap = false;
  let lastBlock: Element | null = null;
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node.nodeType === Node.ELEMENT_NODE) {
      gap = true; // <br>
      continue;
    }
    const text = node.nodeValue ?? '';
    if (!text) continue;
    let block = node.parentElement;
    while (block && !BLOCKS.has(block.localName)) block = block.parentElement;
    nodes.push(node);
    strs.push(text);
    gaps.push(gap || block !== lastBlock);
    blocks.push(block !== lastBlock);
    lastBlock = block;
    gap = false;
  }
  return { nodes, strs, gaps, blocks };
}

export function toRange(doc: Document, text: DocText, h: Haystack, start: number, end: number): Range {
  const range = doc.createRange();
  range.setStart(text.nodes[h.chunkOf[start]], h.offsetOf[start]);
  range.setEnd(text.nodes[h.chunkOf[end - 1]], h.offsetOf[end - 1] + 1);
  return range;
}

/** Совпадения в загруженном документе (для подсветки): в том же порядке, что при поиске по книге. */
export function rangesIn(root: Node, query: string): Range[] {
  const doc = root.ownerDocument ?? (root as Document);
  const text = docText(root);
  const h = fold(text);
  return find(h.folded, query).map((start) => toRange(doc, text, h, start, start + query.length));
}

/**
 * Главы совпадений раздела (совпадения — по порядку). Глава меняется редко, а её поиск для одного
 * совпадения перебирает якоря оглавления в документе — поэтому делением пополам.
 */
export function chaptersOf(view: View, index: number, ranges: Range[]): (string | null)[] {
  const items = new Array<TocItem | null>(ranges.length).fill(null);
  const item = (i: number) => (items[i] = view.getProgressOf(index, ranges[i]).tocItem ?? null);
  const fill = (lo: number, hi: number) => {
    if (hi - lo < 2) return;
    if (items[lo] === items[hi]) {
      for (let i = lo + 1; i < hi; i++) items[i] = items[lo];
      return;
    }
    const mid = (lo + hi) >> 1;
    item(mid);
    fill(lo, mid);
    fill(mid, hi);
  };
  if (ranges.length) {
    item(0);
    item(ranges.length - 1);
    fill(0, ranges.length - 1);
  }
  return items.map((tocItem) => tocItem?.label ?? null);
}

export function yieldToUi(): Promise<void> {
  const scheduler = (globalThis as { scheduler?: { yield?: () => Promise<void> } }).scheduler;
  return scheduler?.yield ? scheduler.yield() : new Promise((resolve) => setTimeout(resolve, 0));
}

export type Loaded = { doc: Document; text: DocText } | { doc: null; text: TextChunks } | null;

export async function loadSection(book: Book, index: number): Promise<Loaded> {
  const section = book.sections[index];
  if (section.createDocument) {
    const doc = await section.createDocument();
    return doc.body ? { doc, text: docText(doc.body) } : null;
  }
  if (book.pageText) return { doc: null, text: await book.pageText(index) };
  return null;
}

/** Есть ли в книге текст, по которому можно искать (в комиксах нет). */
export function searchable(book: Book): boolean {
  return !!book.pageText || book.sections.some((section) => section.createDocument);
}

export interface SearchOptions {
  /** Первый раздел: поиск идёт от него до конца книги, потом с начала. */
  from: number;
  /** Сколько ещё совпадений нужно: остальные в разделе только считаются (позиция — самое дорогое). */
  limit: () => number;
  /** Поиск больше не нужен (новый запрос): генератор останавливается. */
  cancelled: () => boolean;
}

/** Ищет query (из foldQuery) по разделам книги; следующие разделы грузятся заранее. */
export async function* searchBook(view: View, query: string, { from, limit, cancelled }: SearchOptions): AsyncGenerator<SectionResult> {
  const book = view.book;
  const count = book.sections.length;
  const fractions = view.getSectionFractions();
  const first = Math.min(Math.max(0, from), Math.max(0, count - 1));
  const order: number[] = [];
  for (let i = first; i < count; i++) order.push(i);
  for (let i = 0; i < first; i++) order.push(i);
  const ahead = new Map<number, Promise<Loaded>>();
  const request = (index: number) => {
    if (index < count && !ahead.has(index)) {
      // Каждый раздел — своей задачей: книга в памяти (MOBI) иначе разбирала бы все заранее
      // запрошенные разделы за один раз, и окно замирало на 100 мс.
      const loaded = yieldToUi()
        .then(() => loadSection(book, index))
        .catch((err) => {
          console.error('search section', index, err);
          return null;
        });
      ahead.set(index, loaded);
    }
  };
  let slice = performance.now();
  for (let k = 0; k < order.length; k++) {
    for (let j = k; j < Math.min(order.length, k + PREFETCH); j++) request(order[j]);
    const index = order[k];
    const loaded = await ahead.get(index);
    ahead.delete(index);
    if (performance.now() - slice > SLICE_MS) {
      await yieldToUi();
      slice = performance.now();
    }
    if (cancelled()) return;
    const hits: SearchHit[] = [];
    let chars = 0;
    let total = 0;
    if (loaded) {
      const h = fold(loaded.text);
      chars = h.folded.length;
      const start = fractions[index] ?? 0;
      const size = (fractions[index + 1] ?? 1) - start;
      const starts = find(h.folded, query);
      total = starts.length;
      const taken = starts.slice(0, Math.max(0, limit()));
      const fraction = (at: number) => start + (size * at) / Math.max(1, h.folded.length);
      if (loaded.doc) {
        const doc = loaded.doc;
        const ranges = taken.map((at) => toRange(doc, loaded.text as DocText, h, at, at + query.length));
        const chapters = chaptersOf(view, index, ranges);
        const cache = new Map<Node, unknown>();
        taken.forEach((at, nth) => {
          const cfi = view.getCFI(index, ranges[nth], cache);
          hits.push({ index, nth, cfi, excerpt: excerpt(h, at, at + query.length), chapter: chapters[nth], fraction: fraction(at) });
        });
      } else {
        // Страница PDF: позиция — сама страница.
        const cfi = view.getCFI(index);
        const chapter = view.getProgressOf(index).tocItem?.label ?? null;
        taken.forEach((at, nth) => hits.push({ index, nth, cfi, excerpt: excerpt(h, at, at + query.length), chapter, fraction: fraction(at) }));
      }
    }
    yield { index, hits, total, chars, progress: (k + 1) / order.length };
  }
}
