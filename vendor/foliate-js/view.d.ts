import type { DrawFunction, Overlayer } from './overlayer.js';
import type { Book, Resolved, TocItem } from './types';

export type { Book, Resolved, TocItem };

/** Выделение для foliate-js: value — CFI диапазона (ключ рисунка на слое раздела). */
export interface Annotation {
  value: string;
}

/** Положение в книге (событие relocate). */
export interface Location {
  /** Доля прочитанного во всей книге, 0–1. */
  fraction: number;
  section?: { current: number; total: number };
  location?: { current: number; next: number; total: number };
  time?: { section: number; total: number };
  tocItem?: TocItem | null;
  pageItem?: TocItem | null;
  cfi: string;
  range: Range | null;
  /** BurmaReader: причина — 'page' (листание), 'scroll', 'navigation', 'selection', 'anchor' (перевёрстка), 'snap'. */
  reason?: string | null;
}

/** Отрисовщик: foliate-paginator (текст) или foliate-fxl (фиксированная вёрстка). */
export interface Renderer extends HTMLElement {
  heads?: HTMLElement[] | null;
  feet?: HTMLElement[] | null;
  /** Только у foliate-paginator: true в режиме прокрутки. */
  readonly scrolled?: boolean;
  setStyles?(styles: string | [string, string]): void;
  /** Загруженные документы; у foliate-paginator — с номером раздела и слоем рисунков. */
  getContents(): { doc: Document; index?: number; overlayer?: Overlayer }[];
  goTo(target: Resolved | Promise<Resolved>): Promise<void>;
  next(distance?: number): Promise<void>;
  prev(distance?: number): Promise<void>;
  /** BurmaReader, только у foliate-paginator: можно плавно прокручивать (режим прокрутки, горизонтальный текст). */
  readonly canAutoScroll?: boolean;
  /** BurmaReader, только у foliate-paginator: сдвинуть текст на dy px; false — раздел кончился. */
  autoScroll?(dy: number): boolean;
  /** BurmaReader, только у foliate-paginator: лента страниц (атрибут strip — две колонки и прокрутка). */
  readonly strip?: boolean;
  /** BurmaReader: пикселей сдвига на пиксель вертикальной прокрутки (у ленты — меньше 1). */
  readonly autoScrollScale?: number;
  /** BurmaReader: сдвинуть ленту плавно на dx px; false — край раздела. */
  stripBy?(dx: number): boolean;
  /** Только у foliate-paginator: видимая высота (в режиме страниц — ширина) и высота раздела, px. */
  readonly size?: number;
  readonly viewSize?: number;
  /** Только у foliate-paginator: соседний раздел книги. */
  nextSection?(): Promise<void>;
  prevSection?(): Promise<void>;
  render?(): void;
  focusView?(): void;
  destroy(): void;
}

export interface ViewHistory extends EventTarget {
  readonly canGoBack: boolean;
  readonly canGoForward: boolean;
  back(): void;
  forward(): void;
}

export interface ViewEventMap extends HTMLElementEventMap {
  relocate: CustomEvent<Location>;
  load: CustomEvent<{ doc: Document; index: number }>;
  link: CustomEvent<{ a: HTMLAnchorElement; href: string }>;
  'external-link': CustomEvent<{ a: HTMLAnchorElement; href_: string }>;
  /** Раздел загружен, у него появился слой рисунков: пора добавить его выделения. */
  'create-overlay': CustomEvent<{ index: number }>;
  /** addAnnotation: нарисовать выделение функцией draw. */
  'draw-annotation': CustomEvent<{
    draw: <O>(func: DrawFunction<O>, options: O) => void;
    annotation: Annotation;
    doc: Document;
    range: Range;
  }>;
  /** Щелчок по выделению. */
  'show-annotation': CustomEvent<{ value: string; index: number; range: Range }>;
}

export class View extends HTMLElement {
  book: Book;
  renderer: Renderer;
  isFixedLayout: boolean;
  lastLocation: Location | null | undefined;
  history: ViewHistory;
  open(book: Book): Promise<void>;
  close(): void;
  init(options: { lastLocation?: string | null; showTextStart?: boolean }): Promise<void>;
  goTo(target: string | number): Promise<Resolved | undefined>;
  goToFraction(fraction: number): Promise<void>;
  goToTextStart(): Promise<unknown>;
  prev(distance?: number): Promise<void>;
  next(distance?: number): Promise<void>;
  goLeft(): Promise<void>;
  goRight(): Promise<void>;
  /** cache — для многих диапазонов одного неизменного документа (новый Map на документ). */
  getCFI(index: number, range?: Range | null, cache?: Map<Node, unknown>): string;
  getSectionFractions(): number[];
  /** Глава (и страница печатного издания) места в разделе. */
  getProgressOf(index: number, range?: Range | null): { tocItem?: TocItem | null; pageItem?: TocItem | null };
  resolveCFI(cfi: string): Resolved;
  /** Рисует выделение, если его раздел загружен (событие draw-annotation); remove — стирает. */
  addAnnotation(annotation: Annotation, remove?: boolean): Promise<{ index: number; label: string } | undefined>;
  deleteAnnotation(annotation: Annotation): Promise<{ index: number; label: string } | undefined>;
  deselect(): void;
  addEventListener<K extends keyof ViewEventMap>(
    type: K,
    listener: (this: View, ev: ViewEventMap[K]) => unknown,
    options?: boolean | AddEventListenerOptions,
  ): void;
  addEventListener(
    type: string,
    listener: EventListenerOrEventListenerObject,
    options?: boolean | AddEventListenerOptions,
  ): void;
}

declare global {
  interface HTMLElementTagNameMap {
    'foliate-view': View;
  }
}
