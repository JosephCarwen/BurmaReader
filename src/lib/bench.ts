/**
 * Замеры интерфейса для scripts/bench-library.mjs (вызываются через CDP).
 * Модуль грузится только по запросу — window.__burmaBench() — и на обычную работу не влияет.
 */
import { tick } from 'svelte';
import type { ColumnKey } from './columns';
import { filters } from './state/filters.svelte';
import { layout, type ViewMode } from './state/layout.svelte';
import { library } from './state/library.svelte';
import { ui } from './state/ui.svelte';

/** Время в мс: «применено» — данные пришли и состояние обновлено, «отрисовано» — кадр с ними показан. */
export interface Timing {
  appliedMs: number;
  paintedMs: number;
}

export interface FrameStats {
  frames: number;
  /** Пауза между кадрами: медиана, 95-й перцентиль и максимум, мс. */
  medianMs: number;
  p95Ms: number;
  maxMs: number;
  /** Кадры дольше 50 мс. */
  longFrames: number;
  /** Кадры, где были видны строки или карточки без данных (порция ещё грузилась). */
  blankFrames: number;
}

const frame = () => new Promise<number>((resolve) => requestAnimationFrame(resolve));
/** Срабатывает после отрисовки ближайшего кадра. */
const afterPaint = () => new Promise<void>((resolve) => requestAnimationFrame(() => setTimeout(resolve, 0)));

async function timed(action: () => Promise<unknown> | unknown): Promise<Timing> {
  const start = performance.now();
  await action();
  const appliedMs = performance.now() - start;
  await tick();
  await afterPaint();
  return { appliedMs, paintedMs: performance.now() - start };
}

function frameStats(gaps: number[], blankFrames: number): FrameStats {
  const sorted = [...gaps].sort((a, b) => a - b);
  const at = (p: number) => sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))] ?? 0;
  return {
    frames: gaps.length,
    medianMs: at(0.5),
    p95Ms: at(0.95),
    maxMs: sorted.at(-1) ?? 0,
    longFrames: gaps.filter((g) => g > 50).length,
    blankFrames,
  };
}

/** Пустые места: строки таблицы или карточки сетки, чьи данные ещё не пришли. */
function blanks(): number {
  return document.querySelectorAll('.body .row:not(:has(.cell)), .card .pending').length;
}

function viewport(): HTMLElement {
  const el = document.querySelector<HTMLElement>('.center .viewport');
  if (!el) throw new Error('нет списка книг');
  return el;
}

/** Ждёт, пока на экране не останется пустых мест; возвращает время, мс. */
async function untilFilled(start: number, limitMs = 5000): Promise<number> {
  while (blanks() > 0 && performance.now() - start < limitMs) await frame();
  await afterPaint();
  return performance.now() - start;
}

export async function setView(mode: ViewMode): Promise<Timing> {
  return timed(() => layout.setViewMode(mode));
}

/** Поиск (как Enter в строке поиска): время от запроса до кадра с результатом. */
export async function search(query: string): Promise<Timing & { found: number }> {
  await library.search('');
  await afterPaint();
  const timing = await timed(() => library.search(query));
  return { ...timing, found: library.total };
}

/** Щелчок по заголовку столбца (первый — направление по умолчанию, второй — обратное). */
export async function sort(column: ColumnKey): Promise<Timing> {
  return timed(() => library.toggleSort(column));
}

export async function resetQuery(): Promise<void> {
  await library.search('');
  if (library.sortColumn !== 'title' || library.sortDirection !== 'asc') {
    await library.toggleSort('title');
    if (library.sortDirection !== 'asc') await library.toggleSort('title');
  }
  await afterPaint();
}

/** Прокрутка списка: step пикселей за кадр, frames кадров (или до конца списка). */
export async function scroll(step: number, frames: number): Promise<FrameStats> {
  const el = viewport();
  el.scrollTop = 0;
  await afterPaint();
  await untilFilled(performance.now());
  const gaps: number[] = [];
  let blankFrames = 0;
  let last = await frame();
  for (let i = 0; i < frames && el.scrollTop + el.clientHeight < el.scrollHeight - 1; i++) {
    el.scrollTop += step;
    const now = await frame();
    gaps.push(now - last);
    last = now;
    if (blanks() > 0) blankFrames++;
  }
  return frameStats(gaps, blankFrames);
}

/** Прыжок полосой прокрутки в долю списка (0–1): время до заполненного экрана. */
export async function jump(fraction: number): Promise<{ filledMs: number }> {
  const el = viewport();
  const start = performance.now();
  el.scrollTop = (el.scrollHeight - el.clientHeight) * fraction;
  await frame();
  return { filledMs: await untilFilled(start) };
}

/** Сетка: время до кадра, где все видимые обложки загружены и декодированы. */
export async function coversLoaded(limitMs = 5000): Promise<{ ms: number; images: number }> {
  const start = performance.now();
  for (;;) {
    const images = [...document.querySelectorAll<HTMLImageElement>('.card img')];
    if ((images.length > 0 && images.every((img) => img.complete)) || performance.now() - start > limitMs) {
      await afterPaint();
      return { ms: performance.now() - start, images: images.length };
    }
    await frame();
  }
}

/** Прокрутка дерева фильтров. */
export async function scrollTree(step: number, frames: number): Promise<FrameStats> {
  const el = document.querySelector<HTMLElement>('.tree .scroll');
  if (!el) throw new Error('нет дерева фильтров');
  el.scrollTop = 0;
  await afterPaint();
  const gaps: number[] = [];
  let last = await frame();
  for (let i = 0; i < frames && el.scrollTop + el.clientHeight < el.scrollHeight - 1; i++) {
    el.scrollTop += step;
    const now = await frame();
    gaps.push(now - last);
    last = now;
  }
  return frameStats(gaps, 0);
}

/** Набор текста в поле «Найти в фильтрах»: время до кадра с отфильтрованным деревом. */
export async function findInTree(text: string): Promise<Timing & { rows: number }> {
  const input = document.querySelector<HTMLInputElement>('.tree .find input');
  if (!input) throw new Error('нет поля поиска по дереву');
  const timing = await timed(() => {
    input.value = text;
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  return { ...timing, rows: document.querySelector('.tree .canvas')?.clientHeight ?? 0 };
}

/** Ctrl+A: выделить все книги списка. */
export async function selectAll(): Promise<Timing & { selected: number }> {
  library.clearSelection();
  await afterPaint();
  const timing = await timed(() => library.selectAll());
  const selected = library.selected.size;
  library.clearSelection();
  return { ...timing, selected };
}

/** Открытие редактора книги (первый раз — с загрузкой его кода): до кадра с заполненным окном. */
export async function openEditor(): Promise<{ ms: number }> {
  await library.selectOnly(0);
  const start = performance.now();
  ui.editor = { kind: 'single', id: [...library.selected][0], index: 0 };
  while (!document.querySelector<HTMLInputElement>('dialog.modal[open] #ed-title')?.value) {
    if (performance.now() - start > 5000) throw new Error('редактор не открылся');
    await frame();
  }
  await afterPaint();
  const ms = performance.now() - start;
  document.querySelector<HTMLDialogElement>('dialog.modal')?.close();
  await afterPaint();
  library.clearSelection();
  return { ms };
}

export function info() {
  const memory = (performance as unknown as { memory?: { usedJSHeapSize: number } }).memory;
  return {
    total: library.libraryTotal,
    authors: filters.names.authors.length,
    viewport: { width: window.innerWidth, height: window.innerHeight },
    jsHeapMb: memory ? Math.round(memory.usedJSHeapSize / 1048576) : null,
  };
}
