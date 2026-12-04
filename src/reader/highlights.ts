/**
 * Выделения: цвета и виды, рисунок поверх текста (слой overlayer foliate-js), место в книге
 * и экспорт в Markdown.
 */
import { Overlayer } from '../../vendor/foliate-js/overlayer.js';
import type { Section } from '../../vendor/foliate-js/types';
import type { View } from '../../vendor/foliate-js/view.js';
import type { Highlight, ReaderBook } from './api';

export const HIGHLIGHT_COLORS = ['yellow', 'green', 'blue', 'pink', 'purple'] as const;
export type HighlightColor = (typeof HIGHLIGHT_COLORS)[number];

/** Заливка, подчёркивание, зачёркивание и волнистая линия. */
export const HIGHLIGHT_STYLES = ['highlight', 'underline', 'strikethrough', 'squiggly'] as const;
export type HighlightStyle = (typeof HIGHLIGHT_STYLES)[number];

/** Цвета выделений; прозрачность и смешивание заливки с текстом задаёт Reader.svelte (--overlayer-highlight-*). */
const COLOR_VALUES: Record<HighlightColor, string> = {
  yellow: '#f5c400',
  green: '#3ec45a',
  blue: '#3d9bf5',
  pink: '#f0609e',
  purple: '#9b6cf0',
};

const ASSERTION = String.raw`(?:\[(?:\^.|[^\]^])*\])?`;
/** Последний шаг пути CFI до документа раздела (до «!» или до конца CFI) — шаг itemref в spine. */
const SPINE_STEP = new RegExp(String.raw`^epubcfi\((?:\/\d+${ASSERTION})*\/(\d+)${ASSERTION}[!)]`);

function spineStep(cfi: string): number | null {
  const match = SPINE_STEP.exec(cfi);
  return match ? Number(match[1]) : null;
}

/**
 * Раздел книги по шагу spine в CFI, без разбора всего CFI: view.resolveCFI стоит ~30 мкс, а при
 * загрузке первого раздела раздел ищется у каждого выделения книги (тысяча — 30 мс к открытию).
 * null — шаг незнаком или у него несколько разделов (большой файл, поделённый на части): тогда
 * раздел даёт view.resolveCFI.
 */
export function sectionLookup(sections: Section[]): (cfi: string) => number | null {
  const byStep = new Map<number, number | null>();
  sections.forEach((section, index) => {
    // У разделов без своего CFI (FB2, MOBI) foliate-js пишет шаг (index + 1) × 2.
    const step = section.cfi ? spineStep(section.cfi) : (index + 1) * 2;
    if (step !== null) byStep.set(step, byStep.has(step) ? null : index);
  });
  return (cfi) => {
    const step = spineStep(cfi);
    return step === null ? null : (byStep.get(step) ?? null);
  };
}

/** Цвет по имени из базы; незнакомое имя — жёлтый. */
export function colorValue(name: string): string {
  return COLOR_VALUES[name as HighlightColor] ?? COLOR_VALUES.yellow;
}

export interface DrawOptions {
  color: string;
  style: string;
  /** У выделения есть заметка: в его конце — точка. */
  note: boolean;
}

const SVG_NS = 'http://www.w3.org/2000/svg';
const SHAPES: Record<HighlightStyle, typeof Overlayer.highlight> = {
  highlight: Overlayer.highlight,
  underline: Overlayer.underline,
  strikethrough: Overlayer.strikethrough,
  squiggly: Overlayer.squiggly,
};
/** Радиус точки заметки, px. */
const NOTE_DOT = 3;

/** Рисует выделение по прямоугольникам его текста. */
export function drawHighlight(rects: DOMRectList | DOMRect[], options: DrawOptions): SVGElement {
  const list = Array.from(rects);
  const shape = (SHAPES[options.style as HighlightStyle] ?? Overlayer.highlight)(list, { color: options.color, width: 2 });
  const last = list.at(-1);
  if (!options.note || !last) return shape;
  const dot = document.createElementNS(SVG_NS, 'circle');
  dot.setAttribute('cx', String(last.right + NOTE_DOT));
  dot.setAttribute('cy', String(last.top + NOTE_DOT));
  dot.setAttribute('r', String(NOTE_DOT));
  dot.setAttribute('fill', options.color);
  const group = document.createElementNS(SVG_NS, 'g');
  group.append(shape, dot);
  return group;
}

/** Прямоугольник в координатах окна. */
export interface Rect {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/**
 * Видимая часть диапазона из документа книги — в координатах окна. Страницы PDF масштабируются,
 * а документ текста шире окна (колонки): части диапазона вне видимой области не считаются.
 */
export function rangeRect(range: Range, visible: DOMRect): Rect | null {
  const win = range.startContainer.ownerDocument?.defaultView;
  const frame = win?.frameElement?.getBoundingClientRect();
  if (!win || !frame) return null;
  const sx = win.innerWidth ? frame.width / win.innerWidth : 1;
  const sy = win.innerHeight ? frame.height / win.innerHeight : 1;
  let out: Rect | null = null;
  for (const r of range.getClientRects()) {
    const left = frame.left + r.left * sx;
    const right = frame.left + r.right * sx;
    const top = frame.top + r.top * sy;
    const bottom = frame.top + r.bottom * sy;
    if (right <= visible.left || left >= visible.right || bottom <= visible.top || top >= visible.bottom) continue;
    out = out
      ? { left: Math.min(out.left, left), top: Math.min(out.top, top), right: Math.max(out.right, right), bottom: Math.max(out.bottom, bottom) }
      : { left, top, right, bottom };
  }
  return out;
}

/** Точка в документе книги (фрейм раздела или масштабированная страница PDF) — в координатах окна. */
export function framePoint(doc: Document, x: number, y: number): { x: number; y: number } | null {
  const win = doc.defaultView;
  const frame = win?.frameElement?.getBoundingClientRect();
  if (!win || !frame) return null;
  const sx = win.innerWidth ? frame.width / win.innerWidth : 1;
  const sy = win.innerHeight ? frame.height / win.innerHeight : 1;
  return { x: frame.left + x * sx, y: frame.top + y * sy };
}

/**
 * Начало диапазона в книге, 0–1: доли разделов по размеру (как у положения чтения в foliate-js)
 * и доля текста раздела до начала диапазона.
 */
export function rangeFraction(view: View, index: number, range: Range): number {
  const fractions = view.getSectionFractions();
  const start = fractions[index] ?? 0;
  const end = fractions[index + 1] ?? start;
  let inside = 0;
  const body = range.startContainer.ownerDocument?.body;
  const total = body?.textContent?.length ?? 0;
  if (body && total > 0) {
    try {
      const before = body.ownerDocument.createRange();
      before.setStart(body, 0);
      before.setEnd(range.startContainer, range.startOffset);
      inside = before.toString().length / total;
    } catch {
      // Начало диапазона вне body — считаем от начала раздела.
    }
  }
  return Math.min(1, Math.max(0, start + (end - start) * inside));
}

/** Строка текста книги в Markdown: служебные знаки — буквально, а не разметкой. */
function escapeMarkdown(line: string): string {
  return line
    .replace(/[\\`*_[\]<>]/g, '\\$&')
    .replace(/^(\s*)([#+-])(?=\s|$)/, '$1\\$2')
    .replace(/^(\s*\d+)([.)])(?=\s|$)/, '$1\\$2');
}

/** Выделения книги в Markdown: название и авторы, по главам — цитаты и заметки к ним (как написаны). */
export function highlightsMarkdown(info: Pick<ReaderBook, 'title' | 'authors'>, list: readonly Highlight[]): string {
  const out = [`# ${escapeMarkdown(info.title)}`, ''];
  if (info.authors.length) out.push(escapeMarkdown(info.authors.join(', ')), '');
  let chapter: string | null = null;
  for (const h of list) {
    if (h.chapter && h.chapter !== chapter) out.push(`## ${escapeMarkdown(h.chapter)}`, '');
    chapter = h.chapter;
    out.push(h.text.split('\n').map((line) => `> ${escapeMarkdown(line)}`).join('\n>\n'), '');
    if (h.note) out.push(h.note, '');
  }
  return out.join('\n');
}
