/** Чтение в главном окне: оставшееся время и скорость по данным ядра (library/reading.rs). */
import type { BookReading } from './api';
import { fmt, t } from './i18n';

/** Сколько нужно почитать книгу, чтобы считать по её собственной скорости. */
const OWN_SPEED_MS = 5 * 60_000;
/** Скорость показывается, когда прочитано хотя бы столько. */
const SPEED_MS = 60_000;

/** Оставшееся время книги, мс; null — книгу читали слишком мало или уже дочитали. */
export function bookRemainingMs(r: BookReading): number | null {
  if (r.finished || r.formatMs < OWN_SPEED_MS || r.bytes <= 0 || r.bookBytes <= 0) return null;
  return ((1 - r.percent) * r.bookBytes * r.formatMs) / r.bytes;
}

/** Знаков в минуту; null — читали слишком мало. */
export function charsPerMinute(chars: number, ms: number): number | null {
  return ms >= SPEED_MS && chars > 0 ? Math.round(chars / (ms / 60_000)) : null;
}

/** Страниц в час; null — читали слишком мало. */
export function pagesPerHour(pages: number, ms: number): number | null {
  return ms >= SPEED_MS && pages > 0 ? Math.round(pages / (ms / 3_600_000)) : null;
}

/** Страницы, а не текст (PDF, комиксы): скорость в страницах (как Format::is_paged в ядре). */
export const isPaged = (format: string): boolean => format === 'PDF' || format === 'CBZ';

/** Скорость строкой: знаков в минуту для текста, страниц в час для PDF и комиксов; null — нечего показать. */
export function speedText(chars: number, pages: number, ms: number, paged: boolean): string | null {
  const rate = paged ? pagesPerHour(pages, ms) : charsPerMinute(chars, ms);
  if (rate === null) return null;
  return paged ? t.stats.pagesPerHour(fmt.number(rate)) : t.stats.charsPerMinute(fmt.number(rate));
}
