import type { Book, Resolved, TocItem } from './types';

export type { Book, Resolved, TocItem };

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
}

/** Отрисовщик: foliate-paginator (текст) или foliate-fxl (фиксированная вёрстка). */
export interface Renderer extends HTMLElement {
  heads?: HTMLElement[] | null;
  feet?: HTMLElement[] | null;
  /** Только у foliate-paginator: true в режиме прокрутки. */
  readonly scrolled?: boolean;
  setStyles?(styles: string | [string, string]): void;
  getContents(): { doc: Document; index?: number }[];
  goTo(target: Resolved | Promise<Resolved>): Promise<void>;
  next(distance?: number): Promise<void>;
  prev(distance?: number): Promise<void>;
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
  getCFI(index: number, range?: Range | null): string;
  getSectionFractions(): number[];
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
