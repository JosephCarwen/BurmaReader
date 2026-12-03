/**
 * Места выделений и закладок, перенесённых из MoonReader (src-tauri/src/library/moon.rs). Их позиция —
 * `moon:глава@часть#смещение` (у PDF — `moon:страница`): главы MoonReader с разделами книги не совпадают,
 * поэтому место находится по тексту — один раз, в фоне после открытия книги.
 *
 * Первый проход собирает все совпадения (раздел и место в тексте, без CFI), разделы — по одному, своей
 * задачей, как поиск по книге. Записи идут по порядку MoonReader, их места в книге — в том же порядке:
 * текст, который в книге один, — опора, а запись с повторяющимся текстом берёт первое совпадение не раньше
 * места предыдущей записи и не позже следующей опоры. Второй проход считает CFI только выбранных совпадений.
 */
import type { View } from '../../vendor/foliate-js/view.js';
import { t } from '../lib/i18n';
import type { Bookmark, Highlight } from './api';
import { chaptersOf, find, fold, foldQuery, loadSection, toRange, yieldToUi, type DocText, type Haystack } from './search';

/** Место ещё не найдено (library::moon::UNRESOLVED). */
export const PENDING = 'moon:';
/** Текста в книге нет: место больше не ищется (library::moon::LOST). */
export const LOST = 'moonx:';

export const isPending = (position: string): boolean => position.startsWith(PENDING);
export const isLost = (position: string): boolean => position.startsWith(LOST);
/** Перенесённое без места в книге: ищется или не нашлось. */
export const isImported = (position: string): boolean => isPending(position) || isLost(position);

/** Страница позиции из MoonReader у PDF и комиксов (`moon:12` → 12, от 0) или null. */
export function importedPage(position: string | null | undefined): number | null {
  if (!position?.startsWith(PENDING)) return null;
  const page = Number(position.slice(PENDING.length));
  return Number.isInteger(page) && page >= 0 ? page : null;
}

/** Найденное место (команда resolve_imported). */
export interface FoundPlace {
  kind: 'highlight' | 'bookmark';
  id: number;
  /** CFI с приставкой разметки; null — текста в книге нет. */
  position: string | null;
  percent: number;
  /** Глава (закладке без названия — название). */
  chapter: string | null;
}

/** Сколько совпадений одного текста запоминать (короткий текст бывает в книге тысячи раз). */
const MAX_CANDIDATES = 5000;
/** Закладка ищется по началу страницы: столько знаков. */
const BOOKMARK_QUERY = 80;
/** Текст длиннее этого, не найденный целиком, ищется по началу и концу (EDGE знаков). */
const LONG = 80;
const EDGE = 40;
/** Поиск отдаёт поток окну, проработав столько, мс. */
const SLICE_MS = 8;

/** Совпадение: раздел, место в тексте раздела (после fold) и доля книги до него. */
interface Candidate {
  /** 0 — текст целиком, 1 — без пробелов, 2 — по началу и концу. */
  quality: number;
  index: number;
  start: number;
  end: number;
  fraction: number;
}

interface Item {
  kind: 'highlight' | 'bookmark';
  id: number;
  /** Порядок в MoonReader: глава, часть, смещение. */
  order: number[];
  /** Текст для поиска (foldQuery) и он же без пробелов. */
  query: string;
  compact: string;
  candidates: Candidate[];
}

function item(kind: Item['kind'], id: number, position: string, text: string): Item {
  const order = position
    .slice(PENDING.length)
    .split(/[@#]/)
    .map((n) => Number(n) || 0);
  let query = foldQuery(text);
  // Текст закладки — начало страницы в MoonReader, иногда с многоточием на конце.
  if (kind === 'bookmark') query = query.slice(0, BOOKMARK_QUERY).replace(/[\s.…]+$/, '');
  return { kind, id, order, query, compact: query.replaceAll(' ', ''), candidates: [] };
}

const byOrder = (a: Item, b: Item) =>
  a.order[0] - b.order[0] || (a.order[1] ?? 0) - (b.order[1] ?? 0) || (a.order[2] ?? 0) - (b.order[2] ?? 0);

/** Текст раздела без пробелов и место каждого его знака в folded. */
interface Compact {
  text: string;
  at: Int32Array;
}

function compactOf(folded: string): Compact {
  const at = new Int32Array(folded.length);
  let n = 0;
  for (let i = 0; i < folded.length; i++) if (folded.charCodeAt(i) !== 32) at[n++] = i;
  return { text: folded.replaceAll(' ', ''), at: at.subarray(0, n) };
}

type Add = (quality: number, start: number, end: number) => void;
type Matcher = (h: Haystack, compact: () => Compact, item: Item, add: Add) => void;

const exact: Matcher = (h, _compact, item, add) => {
  for (const at of find(h.folded, item.query)) add(0, at, at + item.query.length);
};

/** Без пробелов (абзацы и переносы в книге и в MoonReader разделены по-разному), а длинный текст —
 * по началу и концу (середина могла разойтись: сноски, картинки). */
const loose: Matcher = (_h, compact, item, add) => {
  const c = compact();
  const needle = item.compact;
  let found = false;
  for (let at = c.text.indexOf(needle); at >= 0; at = c.text.indexOf(needle, at + needle.length)) {
    add(1, c.at[at], c.at[at + needle.length - 1] + 1);
    found = true;
  }
  if (found || needle.length < LONG) return;
  const head = needle.slice(0, EDGE);
  const tail = needle.slice(-EDGE);
  for (let at = c.text.indexOf(head); at >= 0; at = c.text.indexOf(head, at + EDGE)) {
    const end = c.text.indexOf(tail, at + EDGE);
    if (end < 0) break;
    if (end + EDGE - at <= needle.length * 2) add(2, c.at[at], c.at[end + EDGE - 1] + 1);
  }
};

/** Первый проход: совпадения записей во всех разделах книги; false — поиск отменён. */
async function scan(view: View, items: Item[], match: Matcher, cancelled: () => boolean): Promise<boolean> {
  const book = view.book;
  const fractions = view.getSectionFractions();
  let slice = performance.now();
  for (let index = 0; index < book.sections.length; index++) {
    if (!book.sections[index].createDocument) continue;
    // Каждый раздел — своей задачей: книга в памяти (MOBI) иначе разбиралась бы за раз.
    await yieldToUi();
    slice = performance.now();
    if (cancelled()) return false;
    const loaded = await loadSection(book, index).catch((err: unknown) => {
      console.error('imported places: section', index, err);
      return null;
    });
    if (!loaded?.doc) continue;
    const h = fold(loaded.text);
    let compact: Compact | null = null;
    const getCompact = () => (compact ??= compactOf(h.folded));
    // Доля книги — по доле текста раздела до совпадения (как место выделения, но без Range).
    const from = fractions[index] ?? 0;
    const to = fractions[index + 1] ?? from;
    const length = Math.max(1, h.folded.length);
    for (const it of items) {
      if (!it.query) continue;
      match(h, getCompact, it, (quality, start, end) => {
        if (it.candidates.length >= MAX_CANDIDATES) return;
        it.candidates.push({ quality, index, start, end, fraction: from + ((to - from) * start) / length });
      });
      if (performance.now() - slice > SLICE_MS) {
        await yieldToUi();
        slice = performance.now();
        if (cancelled()) return false;
      }
    }
  }
  return true;
}

/** Совпадения лучшего качества, по порядку в книге. */
function bestOf(it: Item): Candidate[] {
  let best = Infinity;
  for (const c of it.candidates) best = Math.min(best, c.quality);
  return it.candidates.filter((c) => c.quality === best);
}

/** Совпадение для каждой записи (по порядку MoonReader; см. начало файла). */
export function choose(items: Item[]): Map<Item, Candidate> {
  const ordered = [...items].sort(byOrder);
  const pools = ordered.map(bestOf);
  // Ближайшая опора после записи — верхняя граница её места.
  const upper = new Array<number>(ordered.length);
  let bound = Infinity;
  for (let i = ordered.length - 1; i >= 0; i--) {
    upper[i] = bound;
    if (pools[i].length === 1) bound = pools[i][0].fraction;
  }
  const chosen = new Map<Item, Candidate>();
  let last = -Infinity;
  ordered.forEach((it, i) => {
    const pool = pools[i];
    if (pool.length === 0) return;
    const pick =
      pool.find((c) => c.fraction >= last && c.fraction <= upper[i]) ??
      pool.find((c) => c.fraction >= last) ??
      pool[pool.length - 1];
    chosen.set(it, pick);
    last = pick.fraction;
  });
  return chosen;
}

/** Второй проход: CFI и главы выбранных совпадений; null — отменён. */
async function place(view: View, prefix: string, chosen: Map<Item, Candidate>, cancelled: () => boolean): Promise<Map<Item, FoundPlace> | null> {
  const bySection = new Map<number, [Item, Candidate][]>();
  for (const [it, c] of chosen) {
    const list = bySection.get(c.index);
    if (list) list.push([it, c]);
    else bySection.set(c.index, [[it, c]]);
  }
  const placed = new Map<Item, FoundPlace>();
  for (const index of [...bySection.keys()].sort((a, b) => a - b)) {
    await yieldToUi();
    if (cancelled()) return null;
    const loaded = await loadSection(view.book, index).catch(() => null);
    if (!loaded?.doc) continue;
    const doc = loaded.doc;
    const text = loaded.text as DocText;
    const h = fold(text);
    const list = bySection.get(index)!.sort((a, b) => a[1].start - b[1].start);
    const ranges = list.map(([it, c]) => {
      const range = toRange(doc, text, h, c.start, c.end);
      // Закладка — место начала страницы.
      if (it.kind === 'bookmark') range.collapse(true);
      return range;
    });
    const chapters = chaptersOf(view, index, ranges);
    const cache = new Map<Node, unknown>();
    let slice = performance.now();
    for (let n = 0; n < list.length; n++) {
      const [it, c] = list[n];
      placed.set(it, {
        kind: it.kind,
        id: it.id,
        position: prefix + view.getCFI(index, ranges[n], cache),
        percent: c.fraction,
        chapter: chapters[n],
      });
      if (performance.now() - slice > SLICE_MS) {
        await yieldToUi();
        slice = performance.now();
        if (cancelled()) return null;
      }
    }
  }
  return placed;
}

const notFound = (it: Item): FoundPlace => ({ kind: it.kind, id: it.id, position: null, percent: 0, chapter: null });

/** PDF и комиксы: место — страница. */
function pagePlace(view: View, prefix: string, it: Item): FoundPlace {
  const page = it.order[0];
  if (!(page >= 0 && page < view.book.sections.length)) return notFound(it);
  return {
    kind: it.kind,
    id: it.id,
    position: prefix + view.getCFI(page),
    percent: view.getSectionFractions()[page] ?? 0,
    chapter: view.getProgressOf(page).tocItem?.label ?? t.reader.page(page + 1),
  };
}

/**
 * Места выделений и закладок, перенесённых из MoonReader, которые ещё не искались. Пустой список —
 * искать нечего или поиск отменён (cancelled: книгу закрыли или открыли заново).
 */
export async function findImported(
  view: View,
  prefix: string,
  highlights: Highlight[],
  bookmarks: Bookmark[],
  cancelled: () => boolean,
): Promise<FoundPlace[]> {
  const items = [
    ...highlights.filter((h) => isPending(h.position)).map((h) => item('highlight', h.id, h.position, h.text)),
    ...bookmarks.filter((b) => isPending(b.position)).map((b) => item('bookmark', b.id, b.position, b.excerpt ?? '')),
  ];
  if (items.length === 0) return [];
  if (view.isFixedLayout) return items.map((it) => pagePlace(view, prefix, it));
  if (!(await scan(view, items, exact, cancelled))) return [];
  const rest = items.filter((it) => it.candidates.length === 0 && it.compact.length >= 4);
  if (rest.length > 0 && !(await scan(view, rest, loose, cancelled))) return [];
  const placed = await place(view, prefix, choose(items), cancelled);
  if (!placed) return [];
  // Совпадение, раздел которого второй раз не загрузился, ищется при следующем открытии.
  return items.flatMap((it) => placed.get(it) ?? (it.candidates.length === 0 ? [notFound(it)] : []));
}
