/**
 * Место в книге в координатах MoonReader (src-tauri/src/library/moon_sync.rs): у EPUB —
 * «глава@часть#смещение» (файл spine с нуля, часть длинной главы по PART_CHARS знаков и знаки от её
 * начала), у PDF — номер страницы с нуля. Из них ядро пишет файл позиции для MoonReader
 * (синхронизация через WebDAV), а позицию из MoonReader («moon:…») читалка находит при открытии.
 *
 * Знаки — как в ядре (formats/xhtml_split.rs, count_text): текст body без script и style в единицах
 * UTF-16, пробелы ASCII подряд — один знак, пробелы в начале — ни одного. MoonReader считает знаки
 * своей вёрсткой, поэтому место совпадает примерно.
 */
import type { Book } from '../../vendor/foliate-js/types';
import type { View } from '../../vendor/foliate-js/view.js';
import type { BookFormat } from './api';

/** Знаков в части длинной главы (PART_CHARS в moon_sync.rs). */
export const PART_CHARS = 80_000;
/** Процент позиции из MoonReader дальше этого от её главы — глава не та: книга откроется по проценту. */
const PERCENT_SLACK = 0.05;

const isSpace = (code: number) => code === 0x20 || code === 0x09 || code === 0x0a || code === 0x0d || code === 0x0c;

/** Текстовые узлы body без script и style. */
function textNodes(doc: Document): TreeWalker | null {
  const body = doc.body ?? doc.querySelector('body');
  if (!body) return null;
  return doc.createTreeWalker(body, NodeFilter.SHOW_TEXT, {
    acceptNode: (node) =>
      node.parentElement?.closest('script, style') ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT,
  });
}

/** Знаков текста от начала body до места (node, offset). */
export function textOffset(doc: Document, node: Node, offset: number): number {
  const walker = textNodes(doc);
  if (!walker) return 0;
  const point = doc.createRange();
  point.setStart(node, offset);
  let count = 0;
  let space = true;
  for (let text = walker.nextNode() as Text | null; text; text = walker.nextNode() as Text | null) {
    const own = text === node;
    // Текст после места (место — между элементами).
    if (!own && point.comparePoint(text, 0) > 0) break;
    const data = text.data;
    const end = own ? Math.min(offset, data.length) : data.length;
    for (let i = 0; i < end; i++) {
      if (!isSpace(data.charCodeAt(i))) {
        count++;
        space = false;
      } else if (!space) {
        count++;
        space = true;
      }
    }
    if (own) break;
  }
  return count;
}

/**
 * Место по числу знаков от начала body (как считает textOffset): диапазон от него до следующего
 * непробельного знака включительно. Свёрнутый диапазон foliate-js показал бы на предыдущей странице,
 * если страница начинается с переноса строки: пробел в месте переноса висит в конце прошлой строки
 * и ширины не имеет. После конца текста — конец.
 */
export function pointAt(doc: Document, target: number): Range | null {
  const walker = textNodes(doc);
  if (!walker) return null;
  const range = doc.createRange();
  let count = 0;
  let space = true;
  let found = false;
  let last: Text | null = null;
  for (let text = walker.nextNode() as Text | null; text; text = walker.nextNode() as Text | null) {
    const data = text.data;
    for (let i = 0; i < data.length; i++) {
      const code = data.charCodeAt(i);
      const blank = isSpace(code);
      if (!found) {
        if (blank && space) continue;
        if (count < target) {
          count++;
          space = blank;
          continue;
        }
        range.setStart(text, i);
        found = true;
      }
      if (!blank) {
        // Суррогатная пара — один знак.
        const high = code >= 0xd800 && code <= 0xdbff && i + 1 < data.length;
        range.setEnd(text, i + (high ? 2 : 1));
        return range;
      }
    }
    last = text;
  }
  if (found) return range;
  if (!last) return null;
  range.setStart(last, last.data.length);
  return range;
}

/** Координаты MoonReader места: null — у формата их нет (FB2, MOBI…) или места нет. */
export function moonPlace(format: BookFormat, book: Book, index: number, range: Range | null): string | null {
  if (format === 'PDF') return String(index);
  if (format !== 'EPUB' || !range) return null;
  const chapter = book.moonChapters?.[index];
  const doc = range.startContainer.ownerDocument;
  if (!chapter || !doc) return null;
  const offset = chapter.before + textOffset(doc, range.startContainer, range.startOffset);
  return `${chapter.chapter}@${Math.floor(offset / PART_CHARS)}#${offset % PART_CHARS}`;
}

/**
 * Позиция из MoonReader «глава@часть#смещение» в EPUB → CFI. null — нет такой главы или процент
 * позиции не сходится с главой (тогда книга откроется по проценту).
 */
export async function resolveMoon(view: View, book: Book, place: string, percent: number | null): Promise<string | null> {
  const parsed = /^(\d+)@(\d+)#(\d+)$/.exec(place);
  const chapters = book.moonChapters;
  if (!parsed || !chapters) return null;
  const chapter = Number(parsed[1]);
  const target = Number(parsed[2]) * PART_CHARS + Number(parsed[3]);
  // Раздел главы, у большого файла — часть, где знак с этим номером.
  let index = -1;
  for (const [i, c] of chapters.entries()) {
    if (c.chapter === chapter && (index < 0 || c.before <= target)) index = i;
  }
  if (index < 0) return null;
  if (percent !== null) {
    const fractions = view.getSectionFractions();
    const from = fractions[index] ?? 0;
    const to = fractions[index + 1] ?? 1;
    if (percent < from - PERCENT_SLACK || percent > to + PERCENT_SLACK) return null;
  }
  const doc = await book.sections[index]?.createDocument?.();
  if (!doc) return null;
  const range = pointAt(doc, target - chapters[index].before);
  return range ? view.getCFI(index, range) : null;
}
