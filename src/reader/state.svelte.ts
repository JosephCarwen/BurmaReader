/** Состояние окна читалки: открытие книги, положение, закладки, сохранение позиции. */
import { getCurrentWindow } from '@tauri-apps/api/window';
import { tick } from 'svelte';
import * as CFI from '../../vendor/foliate-js/epubcfi.js';
import '../../vendor/foliate-js/view.js';
import type { Location, TocItem, View } from '../../vendor/foliate-js/view.js';
import { errorText } from '../lib/errors';
import { t } from '../lib/i18n';
import { isApiError } from '../lib/api';
import { readerApi, type Bookmark, type BookFormat, type BookRef, type ReaderBook, type ReadingProgress } from './api';
import { BookLoadError, openBook } from './book';
import { preloadPdf } from './pdf';
import { bookStyles, settings, type ReaderSettings, type ThemeColors } from './settings.svelte';

/** Позиция сохраняется, когда чтение замерло на это время (и при закрытии окна). */
const SAVE_DELAY_MS = 400;
/** Сколько ждать загрузки шрифтов книги перед показом окна. */
const FONTS_WAIT_MS = 150;
/** Две колонки — в окне шире стольких строк текста. */
const WIDE_FACTOR = 1.6;
/** Сколько ждать отрисовки страницы PDF перед показом окна. */
const PAGE_WAIT_MS = 1000;
/** Сколько ждать сохранения позиции при закрытии окна. */
const CLOSE_WAIT_MS = 600;

/** Отметки времени открытия (performance.now(), мс) — для замеров. */
export interface Timings {
  script: number;
  info?: number;
  parsed?: number;
  rendered?: number;
  shown?: number;
  painted?: number;
}

const FORMATS: readonly BookFormat[] = ['EPUB', 'FB2', 'FBZ', 'PDF'];

function refFromUrl(): BookRef {
  const params = new URLSearchParams(location.search);
  const format = params.get('format') as BookFormat;
  return {
    library: params.get('library') ?? '',
    id: Number(params.get('id')),
    format: FORMATS.includes(format) ? format : 'EPUB',
  };
}

const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** Позиция CFI внутри видимого диапазона страницы (у PDF — та же страница). */
function onPage(position: string, location: Location): boolean {
  try {
    const point = CFI.collapse(position);
    return CFI.compare(point, CFI.collapse(location.cfi)) >= 0 && CFI.compare(point, CFI.collapse(location.cfi, true)) <= 0;
  } catch {
    return position === location.cfi;
  }
}

class ReaderState {
  readonly ref = refFromUrl();
  info = $state.raw<ReaderBook | null>(null);
  /** Текст ошибки открытия книги. */
  error = $state<string | null>(null);
  loading = $state(true);
  toc = $state.raw<TocItem[]>([]);
  location = $state.raw<Location | null>(null);
  bookmarks = $state.raw<Bookmark[]>([]);
  fixedLayout = $state(false);
  canGoBack = $state(false);
  canGoForward = $state(false);
  panel = $state<'toc' | 'bookmarks' | null>(null);
  settingsOpen = $state(false);
  fullscreen = $state(false);
  /** Закладки на текущей странице. */
  pageBookmarks: Bookmark[] = $derived.by(() => {
    const location = this.location;
    if (!location) return [];
    return this.bookmarks.filter((b) => {
      const cfi = this.decode(b.position);
      return cfi !== null && onPage(cfi, location);
    });
  });

  view: View | null = null;
  /** Вызывается для каждого загруженного документа книги (обработчики клавиш и мыши). */
  onDocument: ((doc: Document) => void) | null = null;
  timings: Timings = { script: 0 };
  #applied: { s: ReaderSettings; colors: ThemeColors; columns: number } | null = null;
  #info: Promise<ReaderBook> | null = null;
  /** Приставка позиций: у FB2 позиция привязана к версии разметки (см. fb2_html.rs). */
  #prefix = '';
  #saveTimer: ReturnType<typeof setTimeout> | undefined;
  #pending: ReadingProgress | null = null;
  #saved: string | null = null;
  #saving: Promise<void> = Promise.resolve();

  /** Запросы, которые не зависят от интерфейса, — сразу, до монтирования. */
  start(scriptStart: number): void {
    this.timings.script = scriptStart;
    this.#info = readerApi.book(this.ref);
    if (this.ref.format === 'PDF') preloadPdf(this.ref);
    void getCurrentWindow().onCloseRequested(async () => {
      await Promise.race([this.flush(), wait(CLOSE_WAIT_MS)]);
    });
    window.addEventListener('pagehide', () => void this.flush());
  }

  /** Открывает книгу в host и показывает окно. */
  async open(host: HTMLElement): Promise<void> {
    try {
      const info = await this.#info!;
      this.timings.info = performance.now();
      this.info = info;
      this.#prefix = info.fb2 ? `fb2v${info.fb2.version}:` : '';
      this.bookmarks = info.bookmarks;
      this.#saved = info.progress?.position ?? null;
      const book = await openBook(info);
      this.timings.parsed = performance.now();
      performance.mark('parsed');

      const view = document.createElement('foliate-view');
      this.view = view;
      view.addEventListener('relocate', (e) => this.#onRelocate(e.detail));
      view.addEventListener('load', (e) => this.onDocument?.(e.detail.doc));
      view.history.addEventListener('index-change', () => {
        this.canGoBack = view.history.canGoBack;
        this.canGoForward = view.history.canGoForward;
      });
      host.append(view);
      await view.open(book);
      performance.mark('view-opened');
      this.fixedLayout = view.isFixedLayout;
      this.toc = book.toc ?? [];
      this.applySettings(settings.values, settings.colors);
      await view.init({ lastLocation: this.decode(info.progress?.position) });
      // Сохранённая позиция не подошла (файл книги заменили) — по проценту или с начала.
      if (!view.lastLocation) {
        if (info.progress) await view.goToFraction(info.progress.percent);
        else await view.next();
      }
      // Страница PDF рисуется в canvas после загрузки фрейма — дожидаемся её.
      await Promise.race([book.rendered?.(), wait(PAGE_WAIT_MS)]);
      this.timings.rendered = performance.now();
      performance.mark('rendered');
      await this.#fontsReady(FONTS_WAIT_MS);
      performance.mark('fonts');
    } catch (err) {
      console.error('open book', err);
      this.error = this.#describe(err);
    }
    this.loading = false;
    await tick();
    await this.#show();
  }

  async #show(): Promise<void> {
    try {
      await readerApi.ready(this.look);
    } catch (err) {
      console.error('reader_ready', err);
    }
    this.timings.shown = performance.now();
    requestAnimationFrame(() => {
      this.timings.painted = performance.now();
    });
  }

  #describe(err: unknown): string {
    if (isApiError(err)) return errorText(err);
    if (err instanceof BookLoadError) return err.status === 404 ? t.errors.not_found : t.errors.io;
    return t.errors.invalid_book;
  }

  /** Шрифты книги (@font-face), которые ещё грузятся; без них ready ждёт лишнюю перевёрстку. */
  async #fontsReady(limit: number): Promise<void> {
    const docs = this.view?.renderer.getContents().map((c) => c.doc) ?? [];
    const loading = docs.filter((doc) => doc.fonts.status === 'loading');
    if (loading.length) await Promise.race([Promise.all(loading.map((doc) => doc.fonts.ready)), wait(limit)]);
  }

  get look() {
    const colors = settings.colors;
    const hex = colors.background.slice(1);
    const rgb = [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16)) as [number, number, number];
    return { dark: colors.dark, background: rgb };
  }

  /**
   * Настройки текста — атрибутами отрисовщика и CSS страниц книги. Две колонки — только
   * в широком окне (foliate-js включает вторую, как только окно шире одной строки).
   */
  applySettings(s: ReaderSettings, colors: ThemeColors): void {
    const view = this.view;
    const renderer = view?.renderer;
    if (!view || !renderer) return;
    const columns = s.columns === 2 && view.clientWidth >= s.maxWidth * WIDE_FACTOR ? 2 : 1;
    // Те же настройки повторно не применяются: это перевёрстка раздела.
    if (this.#applied?.s === s && this.#applied.colors === colors && this.#applied.columns === columns) return;
    this.#applied = { s, colors, columns };
    if (this.view?.isFixedLayout) {
      renderer.setAttribute('zoom', s.zoom);
      return;
    }
    renderer.setAttribute('flow', s.flow);
    renderer.setAttribute('gap', `${s.margin}%`);
    renderer.setAttribute('margin', `${s.marginY}px`);
    renderer.setAttribute('max-inline-size', `${s.maxWidth}px`);
    renderer.setAttribute('max-column-count', String(columns));
    renderer.setStyles?.(bookStyles(s, colors));
  }

  /** Позиция из базы → CFI; null — позиция от другой версии разметки (открыть по проценту). */
  decode(position: string | null | undefined): string | null {
    if (!position) return null;
    if (!this.#prefix) return position.startsWith('epubcfi(') ? position : null;
    return position.startsWith(this.#prefix) ? position.slice(this.#prefix.length) : null;
  }

  #onRelocate(detail: Location): void {
    this.location = detail;
    const position = detail.cfi ? this.#prefix + detail.cfi : null;
    if (position && position !== this.#saved) {
      this.#pending = { position, percent: detail.fraction ?? 0 };
      clearTimeout(this.#saveTimer);
      this.#saveTimer = setTimeout(() => void this.flush(), SAVE_DELAY_MS);
    }
  }

  /** Сохраняет позицию сразу (если она изменилась). */
  flush(): Promise<void> {
    clearTimeout(this.#saveTimer);
    const progress = this.#pending;
    this.#pending = null;
    if (progress && progress.position !== this.#saved) {
      this.#saving = this.#saving.then(() =>
        readerApi
          .saveProgress(this.ref, progress)
          .then(() => {
            this.#saved = progress.position;
          })
          .catch((err) => console.error('save progress', err)),
      );
    }
    return this.#saving;
  }

  // Навигация.
  next = () => void this.view?.next();
  prev = () => void this.view?.prev();
  goLeft = () => void this.view?.goLeft();
  goRight = () => void this.view?.goRight();
  back = () => this.view?.history.back();
  forward = () => this.view?.history.forward();
  goTo = (target: string) => void this.view?.goTo(target);
  goToBookmark = (bookmark: Bookmark) => {
    const cfi = this.decode(bookmark.position);
    if (cfi) this.goTo(cfi);
    else this.goToFraction(bookmark.percent);
  };
  goToFraction = (fraction: number) => void this.view?.goToFraction(Math.min(1, Math.max(0, fraction)));

  /** Закладка на текущей странице: убрать, если есть, иначе добавить. */
  async toggleBookmark(): Promise<void> {
    const info = this.info;
    const location = this.location;
    if (!info || !location) return;
    const existing = this.pageBookmarks;
    try {
      if (existing.length) {
        for (const bookmark of existing) await readerApi.removeBookmark(info.library, bookmark.id);
        const removed = new Set(existing.map((b) => b.id));
        this.bookmarks = this.bookmarks.filter((b) => !removed.has(b.id));
        return;
      }
      const page = (location.section?.current ?? 0) + 1;
      const label = location.tocItem?.label ?? (this.fixedLayout ? t.reader.page(page) : null);
      let text = location.range?.toString().replace(/\s+/g, ' ').trim() ?? '';
      // Страница часто начинается с заголовка главы — он уже в названии закладки.
      if (label && text.startsWith(label)) text = text.slice(label.length).trim();
      const excerpt = text.slice(0, 300) || null;
      const bookmark = await readerApi.addBookmark(this.ref, {
        position: this.#prefix + location.cfi,
        percent: location.fraction ?? 0,
        label,
        excerpt,
      });
      this.bookmarks = [...this.bookmarks, bookmark].sort((a, b) => a.percent - b.percent || a.id - b.id);
    } catch (err) {
      console.error('bookmark', err);
    }
  }

  async removeBookmark(bookmark: Bookmark): Promise<void> {
    if (!this.info) return;
    try {
      await readerApi.removeBookmark(this.info.library, bookmark.id);
      this.bookmarks = this.bookmarks.filter((b) => b.id !== bookmark.id);
    } catch (err) {
      console.error('bookmark', err);
    }
  }

  async toggleFullscreen(): Promise<void> {
    const next = !this.fullscreen;
    try {
      await getCurrentWindow().setFullscreen(next);
      this.fullscreen = next;
    } catch (err) {
      console.error('fullscreen', err);
    }
  }
}

export const reader = new ReaderState();

// Для замеров (scripts/bench-reader.mjs): положение, переходы и закрытие окна.
(window as unknown as { __burmaReader: unknown }).__burmaReader = {
  timings: () => reader.timings,
  location: () => ({ cfi: reader.location?.cfi ?? null, fraction: reader.location?.fraction ?? null }),
  error: () => reader.error,
  goToFraction: (fraction: number) => reader.view?.goToFraction(fraction),
  next: () => reader.view?.next(),
  view: () => reader.view,
  flush: () => reader.flush(),
  close: () => getCurrentWindow().close(),
};
