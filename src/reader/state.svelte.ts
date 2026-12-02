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
import type { Book } from '../../vendor/foliate-js/types';
import { BookMap, unitsPerMinute } from './progress';
import { SessionTracker, type Turn } from './session';
import { preloadPdf } from './pdf';
import { bookStyles, settings, styleKey, type ReaderSettings, type SettingsTab, type ThemeColors } from './settings.svelte';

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
/** Сдвиг вперёд больше стольких страниц (и больше MIN_JUMP единиц размера) — переход, а не чтение. */
const MAX_TURN_PAGES = 3;
const MIN_JUMP = 12_000;

/** Отметки времени открытия (performance.now(), мс) — для замеров. */
export interface Timings {
  script: number;
  info?: number;
  parsed?: number;
  rendered?: number;
  shown?: number;
  painted?: number;
}

const FORMATS: readonly BookFormat[] = ['EPUB', 'FB2', 'FBZ', 'PDF', 'MOBI', 'AZW3', 'AZW', 'PRC', 'CBZ'];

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

/** Пункты оглавления подряд, с вложенными. */
const flattenToc = (items: TocItem[]): TocItem[] =>
  items.flatMap((item) => [item, ...(item.subitems ? flattenToc(item.subitems) : [])]);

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
  /** Открытая вкладка настроек (помнится, пока окно открыто). */
  settingsTab = $state<SettingsTab>('text');
  fullscreen = $state(false);
  /** Панели показаны, хотя должны прятаться (полный экран или «прятать панели»); листание прячет их. */
  barsShown = $state(false);
  /** Панели прячутся: в полноэкранном режиме или по настройке. */
  get immersive(): boolean {
    return this.fullscreen || settings.values.autoHideBars;
  }
  /** Шрифты Windows для настроек; null — ещё не загружены. */
  systemFonts = $state.raw<string[] | null>(null);
  /** Закладки на текущей странице. */
  pageBookmarks: Bookmark[] = $derived.by(() => {
    const location = this.location;
    if (!location) return [];
    return this.bookmarks.filter((b) => {
      const cfi = this.decode(b.position);
      return cfi !== null && onPage(cfi, location);
    });
  });

  /** Объём книги и границы глав (оставшееся время). */
  map = $state.raw<BookMap | null>(null);
  /** Растёт, когда уточняются границы глав. */
  mapVersion = $state(0);
  /** Знаков в единице размера на видимой странице. */
  pageRatio = $state<number | null>(null);
  readonly session = new SessionTracker(this.ref);

  view: View | null = null;
  /** Вызывается для каждого загруженного документа книги (обработчики клавиш и мыши). */
  onDocument: ((doc: Document) => void) | null = null;
  timings: Timings = { script: 0 };
  /** Применённые стили и вёрстка книги (styleKey и число колонок). */
  #applied: string | null = null;
  #info: Promise<ReaderBook> | null = null;
  /** Приставка позиций: у FB2 позиция привязана к версии разметки (см. fb2_html.rs). */
  #prefix = '';
  #saveTimer: ReturnType<typeof setTimeout> | undefined;
  #pending: ReadingProgress | null = null;
  #saved: string | null = null;
  #saving: Promise<void> = Promise.resolve();
  #book: Book | null = null;
  /** Что сейчас делает читатель: листает (засчитывается) или переходит (нет). */
  #intent: 'turn' | 'jump' | null = null;
  /** Видимая страница: начало и размер в единицах размера, знаков на ней. */
  #page: { start: number; units: number; chars: number } | null = null;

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
      if (book.positionPrefix) this.#prefix = book.positionPrefix;
      this.#book = book;
      this.map = new BookMap(book);
      this.session.bookUnits = this.map.total;
      this.session.percent = info.progress?.percent ?? 0;
      this.timings.parsed = performance.now();
      performance.mark('parsed');

      const view = document.createElement('foliate-view');
      this.view = view;
      view.addEventListener('relocate', (e) => this.#onRelocate(e.detail));
      view.addEventListener('load', (e) => {
        this.onDocument?.(e.detail.doc);
        this.#refine(e.detail.doc, e.detail.index);
      });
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
    void this.#initMap();
  }

  /** Границы глав — после показа окна. Уже загруженные разделы уточняются сразу. */
  async #initMap(): Promise<void> {
    const map = this.map;
    const book = this.#book;
    if (!map || !book) return;
    await map.init(book);
    for (const { doc, index } of this.view?.renderer.getContents() ?? []) {
      if (index !== undefined) map.refine(book, doc, index);
    }
    this.mapVersion++;
  }

  /** Раздел загружен: места глав в нём — когда окно свободно. */
  #refine(doc: Document, index: number): void {
    const map = this.map;
    const book = this.#book;
    if (!map?.ready || !book) return;
    requestIdleCallback(
      () => {
        if (map.refine(book, doc, index)) this.mapVersion++;
      },
      { timeout: 1000 },
    );
  }

  /** Оставшееся время до конца главы и книги, минуты (глава — null, пока не известны её границы). */
  get remaining(): { chapter: number | null; book: number } | null {
    void this.mapVersion;
    const map = this.map;
    const location = this.location;
    const info = this.info;
    if (!map || !location || !info || map.total <= 0) return null;
    const perMinute = unitsPerMinute(info.speed, this.session.totals(), this.fixedLayout, this.pageRatio);
    const start = map.pageStart(location);
    return {
      chapter: map.ready ? (map.chapterEnd(start) - start) / perMinute : null,
      book: (map.total - start) / perMinute,
    };
  }

  /**
   * Новое место — в сессию чтения. Пролистанное вперёд листанием (или прокруткой) засчитывается:
   * пройденные единицы размера и знаки страницы, которую дочитали; переходы — нет.
   */
  #track(detail: Location): void {
    const map = this.map;
    if (!map || map.total <= 0) return;
    const start = map.pageStart(detail);
    const units = map.pageEnd(detail) - start;
    const chars = detail.range ? detail.range.toString().replace(/\s+/g, ' ').trim().length : 0;
    if (chars > 0 && units > 0) this.pageRatio = chars / units;
    let turn: Turn | null = null;
    const last = this.#page;
    if (last) {
      const delta = start - last.start;
      const scrolled = !this.fixedLayout && settings.values.flow === 'scrolled';
      const intended = this.#intent === 'turn' || (scrolled && this.#intent === null);
      if (intended && delta > 0 && delta <= Math.max(MAX_TURN_PAGES * last.units, MIN_JUMP)) {
        turn = { units: delta, chars: scrolled || !last.chars ? delta * (this.pageRatio ?? 0) : last.chars };
      }
    }
    this.#page = { start, units, chars };
    this.session.moved(detail.fraction ?? 0, turn);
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
    // Анимация листания — атрибут, который читается при каждом листании: без перевёрстки.
    renderer.toggleAttribute('animated', s.animation && !view.isFixedLayout);
    // Те же настройки повторно не применяются: это перевёрстка раздела.
    const key = `${styleKey(s, colors)}|${columns}`;
    if (this.#applied === key) return;
    this.#applied = key;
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
    this.#track(detail);
    const position = detail.cfi ? this.#prefix + detail.cfi : null;
    if (position && position !== this.#saved) {
      this.#pending = { position, percent: detail.fraction ?? 0 };
      clearTimeout(this.#saveTimer);
      this.#saveTimer = setTimeout(() => void this.#flushProgress(), SAVE_DELAY_MS);
    }
  }

  /** Сохраняет позицию и сессию чтения сразу. */
  flush(): Promise<void> {
    return Promise.all([this.#flushProgress(), this.session.flush()]).then(() => {});
  }

  #flushProgress(): Promise<void> {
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

  // Навигация: листание засчитывается как чтение, переходы — нет.
  async #go(intent: 'turn' | 'jump', go: () => Promise<unknown> | void | undefined): Promise<void> {
    this.#intent = intent;
    try {
      await go();
    } finally {
      if (this.#intent === intent) this.#intent = null;
    }
  }
  turnPage = (forward: boolean, distance?: number) => {
    this.barsShown = false;
    return this.#go('turn', () => (forward ? this.view?.next(distance) : this.view?.prev(distance)));
  };
  next = () => void this.turnPage(true);
  prev = () => void this.turnPage(false);
  goLeft = () => {
    this.barsShown = false;
    void this.#go('turn', () => this.view?.goLeft());
  };
  goRight = () => {
    this.barsShown = false;
    void this.#go('turn', () => this.view?.goRight());
  };
  back = () => void this.#go('jump', () => this.view?.history.back());
  forward = () => void this.#go('jump', () => this.view?.history.forward());
  goTo = (target: string) => void this.#go('jump', () => this.view?.goTo(target));
  /** Следующая и предыдущая глава — по оглавлению; без оглавления — соседний раздел книги. */
  nextChapter = () => this.#chapter(1);
  prevChapter = () => this.#chapter(-1);

  #chapter(direction: 1 | -1): void {
    const items = flattenToc(this.toc).filter((item) => item.href);
    const current = this.location?.tocItem?.id;
    const index = items.findIndex((item) => item.id === current);
    const target = index === -1 ? (direction > 0 && this.location ? items[0] : undefined) : items[index + direction];
    this.barsShown = false;
    if (target) this.goTo(target.href);
    else {
      const renderer = this.view?.renderer;
      void this.#go('jump', () => (direction > 0 ? renderer?.nextSection?.() : renderer?.prevSection?.()));
    }
  }
  goToBookmark = (bookmark: Bookmark) => {
    const cfi = this.decode(bookmark.position);
    if (cfi) this.goTo(cfi);
    else this.goToFraction(bookmark.percent);
  };
  goToFraction = (fraction: number) =>
    void this.#go('jump', () => this.view?.goToFraction(Math.min(1, Math.max(0, fraction))));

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

  /** Шрифты Windows — один раз, при первом открытии настроек текста. */
  loadSystemFonts(): void {
    if (this.systemFonts) return;
    this.systemFonts = [];
    readerApi
      .systemFonts()
      .then((fonts) => (this.systemFonts = fonts))
      .catch((err) => console.error('system fonts', err));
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
  turn: (forward = true) => reader.turnPage(forward),
  view: () => reader.view,
  flush: () => reader.flush(),
  session: () => reader.session.totals(),
  remaining: () => reader.remaining,
  close: () => getCurrentWindow().close(),
};
