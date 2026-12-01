/**
 * Объём книги в единицах размера разделов — так же, как считает foliate-js (байты файлов разделов,
 * у PDF — PDF_PAGE_SIZE на страницу): где начинается страница и где кончается глава, сколько
 * осталось до конца главы и книги, скорость чтения в этих единицах.
 */
import type { Book, TocItem } from '../../vendor/foliate-js/types';
import type { Location } from '../../vendor/foliate-js/view.js';
import type { ReadingSpeed } from './api';

/** view.js: new SectionProgress(sections, 1500, 1600) — время в Location это единицы размера / 1600. */
const UNITS_PER_TIME = 1600;
/** Размер страницы PDF в единицах размера (pdf.ts). */
export const PDF_PAGE_SIZE = 1000;

/** Знаков в минуту, пока о читателе ничего не известно. */
const DEFAULT_CHARS_PER_MINUTE = 1200;
/** Страниц PDF в минуту, пока о читателе ничего не известно. */
const DEFAULT_PDF_PAGES_PER_MINUTE = 1;
/** Сколько нужно почитать, чтобы считать по своей скорости. */
const OWN_SPEED_MS = 5 * 60_000;
/** Знаков на единицу размера, пока не измерено (UTF-8 и разметка XHTML). */
const DEFAULT_CHARS_PER_UNIT = 0.45;
/** После стольких пройденных единиц отношение знаков к размеру берётся из прочитанного. */
const RATIO_UNITS = 5_000;

/** Начало пункта оглавления: раздел и якорь в нём (доля текста раздела до якоря). */
interface Bound {
  section: number;
  fragment: string | null;
  offset: number;
  measured: boolean;
}

const flatten = (items: TocItem[]): TocItem[] =>
  items.flatMap((item) => [item, ...(item.subitems ? flatten(item.subitems) : [])]);

export class BookMap {
  readonly sizes: number[];
  readonly starts: number[] = [];
  readonly total: number;
  /** Границы глав готовы (init). */
  ready = false;
  #bounds: Bound[] = [];

  constructor(book: Book) {
    this.sizes = book.sections.map((s) => (s.linear !== 'no' && s.size > 0 ? s.size : 0));
    let sum = 0;
    for (const size of this.sizes) {
      this.starts.push(sum);
      sum += size;
    }
    this.total = sum;
  }

  /** Начала глав по оглавлению — после показа окна: у большого оглавления это заметная работа. */
  async init(book: Book): Promise<void> {
    const first = new Map<unknown, number>();
    const count = new Map<unknown, number>();
    book.sections.forEach((section, index) => {
      if (!first.has(section.id)) first.set(section.id, index);
      count.set(section.id, (count.get(section.id) ?? 0) + 1);
    });
    for (const item of flatten(book.toc ?? [])) {
      if (!item.href) continue;
      try {
        const [id, fragment] = ((await book.splitTOCHref?.(item.href)) ?? []) as [unknown, unknown];
        let index = first.get(id);
        // Раздел-файл поделён на части (или адрес записан иначе) — часть с якорем найдёт resolveHref.
        if (index === undefined || (fragment && (count.get(id) ?? 1) > 1)) {
          index = (await book.resolveHref(item.href))?.index ?? index;
        }
        if (index === undefined) continue;
        const anchor = typeof fragment === 'string' && fragment ? fragment : null;
        this.#bounds.push({ section: index, fragment: anchor, offset: 0, measured: !anchor });
      } catch {
        // битая ссылка оглавления — без этой границы
      }
    }
    this.ready = true;
  }

  /**
   * Раздел загружен: место якорей оглавления в нём — по доле текста до якоря. Возвращает,
   * изменилось ли что-нибудь.
   */
  refine(book: Book, doc: Document, index: number): boolean {
    let changed = false;
    let total: number | null = null;
    const body = doc.body ?? doc.documentElement;
    for (const bound of this.#bounds) {
      if (bound.section !== index || bound.measured || !bound.fragment) continue;
      bound.measured = true;
      const el = (book.getTOCFragment?.(doc, bound.fragment) ?? doc.getElementById(bound.fragment)) as Node | null;
      if (!el || el === body || el === doc.documentElement || !body.contains(el)) continue;
      total ??= body.textContent?.length ?? 0;
      if (!total) continue;
      try {
        const range = doc.createRange();
        range.setStart(body, 0);
        range.setEndBefore(el);
        bound.offset = Math.min(1, range.toString().length / total);
        changed = true;
      } catch {
        // якорь вне текста — граница в начале раздела
      }
    }
    return changed;
  }

  /** Начало видимой страницы, единицы размера. */
  pageStart(location: Location): number {
    return Math.max(0, this.total - (location.time?.total ?? 0) * UNITS_PER_TIME);
  }

  /** Конец видимой страницы. */
  pageEnd(location: Location): number {
    return Math.max(this.pageStart(location), (location.fraction ?? 0) * this.total);
  }

  /** Конец главы, в которой место at: начало следующего пункта оглавления или конец книги. */
  chapterEnd(at: number): number {
    let end = this.total;
    for (const bound of this.#bounds) {
      const position = this.starts[bound.section] + bound.offset * this.sizes[bound.section];
      if (position > at + 0.5 && position < end) end = position;
    }
    return end;
  }
}

/** Прочитано в этом окне (закрытые и текущая сессии). */
export interface Totals {
  units: number;
  chars: number;
  pages: number;
  activeMs: number;
}

/**
 * Скорость в единицах размера в минуту: по этой книге, когда её читали хотя бы OWN_SPEED_MS;
 * иначе — по книгам того же вида (знаки в минуту на знаки в единице размера этой книги).
 */
export function unitsPerMinute(speed: ReadingSpeed, live: Totals, pdf: boolean, pageRatio: number | null): number {
  const minutes = (ms: number) => ms / 60_000;
  const units = speed.bookBytes + live.units;
  const ms = speed.bookMs + live.activeMs;
  if (ms >= OWN_SPEED_MS && units > 0) return units / minutes(ms);
  const allMs = speed.allMs + live.activeMs;
  if (pdf) {
    const pages = speed.allPages + live.pages;
    const perMinute = allMs >= OWN_SPEED_MS && pages > 0 ? pages / minutes(allMs) : DEFAULT_PDF_PAGES_PER_MINUTE;
    return perMinute * PDF_PAGE_SIZE;
  }
  const allChars = speed.allChars + live.chars;
  const charsPerMinute = allMs >= OWN_SPEED_MS && allChars > 0 ? allChars / minutes(allMs) : DEFAULT_CHARS_PER_MINUTE;
  const chars = speed.bookChars + live.chars;
  const ratio = units >= RATIO_UNITS && chars > 0 ? chars / units : (pageRatio ?? DEFAULT_CHARS_PER_UNIT);
  return charsPerMinute / Math.max(ratio, 0.05);
}
