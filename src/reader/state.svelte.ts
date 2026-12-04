/** Состояние окна читалки: открытие книги, положение, закладки и выделения, сохранение позиции. */
import { getCurrentWindow } from '@tauri-apps/api/window';
import { tick } from 'svelte';
import * as CFI from '../../vendor/foliate-js/epubcfi.js';
import '../../vendor/foliate-js/view.js';
import type { Location, TocItem, View } from '../../vendor/foliate-js/view.js';
import { errorText } from '../lib/errors';
import { Dictionary } from './dictionary.svelte';
import { Footnote } from './footnote.svelte';
import { t } from '../lib/i18n';
import { isApiError } from '../lib/api';
import {
  EXTERNAL_LIBRARY,
  readerApi,
  type Bookmark,
  type BookFormat,
  type BookRef,
  type Highlight,
  type HighlightChanges,
  type ReaderBook,
  type ReadingProgress,
} from './api';
import { BookLoadError, openBook } from './book';
import type { Book } from '../../vendor/foliate-js/types';
import type { MenuEntry } from '../lib/components/ContextMenu.svelte';
import { colorValue, drawHighlight, highlightsMarkdown, rangeFraction, rangeRect, sectionLookup, type HighlightColor, type HighlightStyle, type Rect } from './highlights';
import { findImported, importedPage, isImported, isPending, LOST, PENDING, type FoundPlace } from './imported';
import { moonPlace, resolveMoon } from './moon';
import { BookMap, unitsPerMinute } from './progress';
import { AutoScroll } from './autoscroll.svelte';
import { SearchState } from './search.svelte';
import { ReadAloud } from './speech.svelte';
import { SessionTracker, type Turn } from './session';
import { StatusNotice } from './status.svelte';
import { preloadPdf } from './pdf';
import { animatedTurn } from './turn';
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
/** Столько держится короткое сообщение вверху окна. */
const TOAST_MS = 5000;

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

/** Панель действий над текстом: только что выделенный мышью или сохранённое выделение. */
export interface Popup {
  /** Где текст, в координатах окна. */
  anchor: Rect;
  /** Выделенный мышью текст; index — раздел книги (null у PDF: там выделения не сохраняются). */
  selection: { doc: Document; index: number | null; range: Range; text: string } | null;
  /** id сохранённого выделения. */
  highlight: number | null;
  /** Открыт редактор заметки. */
  editing: boolean;
}

/** Выделения по порядку в книге. */
/** Порядок чтения; перенесённые из MoonReader без места (ищутся или не нашлись) — в конце, как у ядра. */
type Mark = { id: number; position: string; percent: number };
const byPosition = (a: Mark, b: Mark) =>
  Number(isImported(a.position)) - Number(isImported(b.position)) || a.percent - b.percent || a.id - b.id;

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
  highlights = $state.raw<Highlight[]>([]);
  popup = $state.raw<Popup | null>(null);
  /** Меню правой кнопки на странице (menu.ts); x, y — в координатах окна. */
  menu = $state.raw<{ x: number; y: number; items: MenuEntry[] } | null>(null);
  /** Короткое сообщение вверху окна (картинка скопирована, файл сохранён, ошибка); исчезает само. */
  toast = $state<string | null>(null);
  /** Книгу без импорта добавляют в библиотеку; читатель закрыл предложение добавить. */
  adding = $state(false);
  externalClosed = $state(false);
  #toastTimer: ReturnType<typeof setTimeout> | undefined;
  fixedLayout = $state(false);
  canGoBack = $state(false);
  canGoForward = $state(false);
  panel = $state<'toc' | 'bookmarks' | 'highlights' | 'search' | null>(null);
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
  /** «Книга отмечена как прочитанная» с отменой. */
  readonly statusNotice = new StatusNotice(this.ref);
  readonly session = new SessionTracker(this.ref, (change) => this.statusNotice.show(change));
  /** Поиск по тексту книги. */
  readonly search: SearchState = new SearchState(this);
  /** Растёт по Ctrl+F: строка поиска получает фокус (и когда вкладка поиска уже открыта). */
  searchFocus = $state(0);
  /** Автопрокрутка и автолистание. */
  readonly auto: AutoScroll = new AutoScroll(this);
  /** Чтение вслух. */
  readonly speech: ReadAloud = new ReadAloud(this);
  readonly dictionary = new Dictionary();
  readonly footnote = new Footnote();
  /** Открыты панель, настройки, панель выделения или словарь: автопрокрутка ждёт. */
  get busy(): boolean {
    return this.panel !== null || this.settingsOpen || this.popup !== null || this.dictionary.open || this.footnote.open;
  }

  view: View | null = null;
  /** Вызывается для каждого загруженного документа книги (обработчики клавиш и мыши); index — номер раздела или страницы. */
  onDocument: ((doc: Document, index: number) => void) | null = null;
  timings: Timings = { script: 0 };
  /** Применённые стили и вёрстка книги (styleKey и число колонок). */
  #applied: string | null = null;
  #info: Promise<ReaderBook> | null = null;
  /** Приставка позиций: у FB2 позиция привязана к версии разметки (см. fb2_html.rs). */
  #prefix = '';
  #saveTimer: ReturnType<typeof setTimeout> | undefined;
  /** Позиция, ждущая сохранения: раздел и диапазон начала страницы — для координат MoonReader. */
  #pending: (ReadingProgress & { index: number | null; range: Range | null }) | null = null;
  #saved: string | null = null;
  /** Последняя позиция, отданная на сохранение (переносится в библиотеку у книги без импорта). */
  #current: ReadingProgress | null = null;
  /**
   * Книга открыта на позиции из MoonReader (синхронизация через WebDAV): её координаты и позиция
   * показанной страницы. Пока читатель не ушёл с неё, сохраняются те же координаты — пересчёт от
   * начала страницы сдвинул бы позицию на телефоне.
   */
  #moonOrigin: { place: string; first: string | null } | null = null;
  #saving: Promise<void> = Promise.resolve();
  #book: Book | null = null;
  /** Что сейчас делает читатель: листает (засчитывается) или переходит (нет). */
  #intent: 'turn' | 'jump' | null = null;
  /** Видимая страница: начало и размер в единицах размера, знаков на ней. */
  #page: { start: number; units: number; chars: number } | null = null;
  /** Раздел книги каждого выделения (id → номер; null — позиция не разбирается). */
  #sections = new Map<number, number | null>();
  /** Раздел по CFI без его разбора (см. sectionLookup); null — спросить foliate-js. */
  #quickSection: (cfi: string) => number | null = () => null;
  /** Выделения по CFI (без приставки), для списка this.highlights. */
  #cfiIndex: { list: Highlight[]; map: Map<string, Highlight> } | null = null;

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
      this.highlights = info.highlights;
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
        this.onDocument?.(e.detail.doc, e.detail.index);
        this.#refine(e.detail.doc, e.detail.index);
        this.search.attach(e.detail.doc, e.detail.index);
        this.speech.attach(e.detail.doc, e.detail.index);
      });
      view.addEventListener('create-overlay', (e) => this.#drawSection(e.detail.index));
      view.addEventListener('link', (e) => {
        const { a, href } = e.detail;
        const mode = settings.values.footnotes;
        if (!this.footnote.wants(a, mode)) return;
        e.preventDefault();
        void this.footnote.fromLink(view, a, href, mode, (target) => this.goTo(target));
      });
      view.addEventListener('draw-annotation', (e) => {
        const highlight = this.#byCfi(e.detail.annotation.value);
        if (highlight) {
          e.detail.draw(drawHighlight, { color: colorValue(highlight.color), style: highlight.style, note: !!highlight.note });
        }
      });
      view.addEventListener('show-annotation', (e) => this.#showHighlight(e.detail.value, e.detail.range));
      view.history.addEventListener('index-change', () => {
        this.canGoBack = view.history.canGoBack;
        this.canGoForward = view.history.canGoForward;
      });
      host.append(view);
      await view.open(book);
      performance.mark('view-opened');
      this.#quickSection = sectionLookup(book.sections);
      this.fixedLayout = view.isFixedLayout;
      this.speech.opened(book);
      this.toc = book.toc ?? [];
      this.applySettings(settings.values, settings.colors);
      const saved = this.decode(info.progress?.position) ?? (await this.#fromMoon(info));
      if (saved) await view.init({ lastLocation: saved });
      // Позиции нет или она не подошла (другая версия разметки, позиция из MoonReader): у страниц из
      // MoonReader — по номеру страницы, иначе по проценту. view.init без позиции сам открывает начало
      // книги (после него lastLocation уже есть), поэтому он — только когда нет и процента.
      if (!view.lastLocation) {
        const page = view.isFixedLayout ? importedPage(info.progress?.position) : null;
        if (page !== null && page < book.sections.length) await view.goTo(page);
        else if (info.progress) await view.goToFraction(info.progress.percent);
        else await view.init({});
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
    void this.#resolveImported();
  }

  /** Места выделений и закладок, перенесённых из MoonReader: по тексту, в фоне, один раз. */
  async #resolveImported(): Promise<void> {
    const view = this.view;
    if (!view || this.error) return;
    if (!this.highlights.some((h) => isPending(h.position)) && !this.bookmarks.some((b) => isPending(b.position))) return;
    // Сначала — первая страница и ввод читателя.
    await new Promise((resolve) => requestIdleCallback(resolve, { timeout: 2000 }));
    try {
      const places = await findImported(view, this.#prefix, this.highlights, this.bookmarks, () => this.view !== view);
      if (places.length === 0 || this.view !== view) return;
      await readerApi.resolveImported(this.ref, places);
      this.#placeImported(places);
    } catch (err) {
      console.error('imported places', err);
    }
  }

  /** Найденные места — в списки и на страницу. */
  #placeImported(places: FoundPlace[]): void {
    const found = new Map(places.map((p) => [`${p.kind}:${p.id}`, p]));
    const position = (p: FoundPlace, old: string) => p.position ?? LOST + old.slice(PENDING.length);
    const placed: Highlight[] = [];
    this.highlights = this.highlights
      .map((h) => {
        const p = found.get(`highlight:${h.id}`);
        if (!p || !isPending(h.position)) return h;
        this.#sections.delete(h.id);
        const next = { ...h, position: position(p, h.position), percent: p.percent, chapter: h.chapter ?? p.chapter };
        if (p.position) placed.push(next);
        return next;
      })
      .sort(byPosition);
    this.bookmarks = this.bookmarks
      .map((b) => {
        const p = found.get(`bookmark:${b.id}`);
        if (!p || !isPending(b.position)) return b;
        return { ...b, position: position(p, b.position), percent: p.percent, label: b.label ?? p.chapter };
      })
      .sort(byPosition);
    for (const highlight of placed) this.#paint(highlight);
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
    // Страница меньше единицы размера — ошибка округления, а не страница (знаков на единицу было бы 10¹⁵).
    if (chars > 0 && units >= 1) this.pageRatio = chars / units;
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
    // Анимация листания — turn.ts (View Transitions); своя анимация прокрутки foliate-js не нужна.
    renderer.removeAttribute('animated');
    // Те же настройки повторно не применяются: это перевёрстка раздела.
    const key = `${styleKey(s, colors)}|${columns}`;
    if (this.#applied === key) return;
    this.#applied = key;
    if (this.view?.isFixedLayout) {
      renderer.setAttribute('zoom', s.zoom);
      return;
    }
    // Две колонки и прокрутка — лента страниц: вёрстка колонками, текст сдвигается по пикселям.
    const strip = s.flow === 'scrolled' && columns === 2;
    renderer.setAttribute('flow', strip ? 'paginated' : s.flow);
    renderer.toggleAttribute('strip', strip);
    renderer.setAttribute('gap', `${s.margin}%`);
    renderer.setAttribute('margin', `${s.marginY}px`);
    renderer.setAttribute('max-inline-size', `${s.maxWidth}px`);
    renderer.setAttribute('max-column-count', String(columns));
    renderer.setStyles?.(bookStyles(s, colors));
  }

  /** Позиция из MoonReader («moon:глава@часть#смещение») в EPUB → CFI; null — открыть по проценту. */
  async #fromMoon(info: ReaderBook): Promise<string | null> {
    const position = info.progress?.position;
    if (info.format !== 'EPUB' || !position?.startsWith(PENDING) || !this.view || !this.#book) return null;
    const place = position.slice(PENDING.length);
    try {
      const cfi = await resolveMoon(this.view, this.#book, place, info.progress?.percent ?? null);
      if (cfi) this.#moonOrigin = { place, first: null };
      return cfi;
    } catch (err) {
      console.error('moon position', err);
      return null;
    }
  }

  /** Координаты MoonReader сохраняемой позиции (src/reader/moon.ts). */
  #moon(progress: { position: string; index: number | null; range: Range | null }): string | null {
    const origin = this.#moonOrigin;
    if (origin && progress.position === origin.first) return origin.place;
    if (!this.#book || progress.index === null) return null;
    try {
      return moonPlace(this.ref.format, this.#book, progress.index, progress.range);
    } catch (err) {
      console.error('moon place', err);
      return null;
    }
  }

  /** Позиция из базы → CFI; null — позиция от другой версии разметки (открыть по проценту). */
  decode(position: string | null | undefined): string | null {
    if (!position) return null;
    if (!this.#prefix) return position.startsWith('epubcfi(') ? position : null;
    return position.startsWith(this.#prefix) ? position.slice(this.#prefix.length) : null;
  }

  #onRelocate(detail: Location): void {
    this.location = detail;
    // Текст под панелью уехал (листание, прокрутка, новый размер окна); заметку не теряем.
    if (this.popup && !this.popup.editing) this.popup = null;
    if (this.dictionary.open) this.dictionary.close();
    if (this.footnote.open) this.footnote.close();
    this.auto.relocated();
    this.speech.relocated(detail);
    this.#track(detail);
    const position = detail.cfi ? this.#prefix + detail.cfi : null;
    const origin = this.#moonOrigin;
    if (origin) {
      // Первое место после открытия и перевёрстка (reason 'anchor') — то же место из MoonReader;
      // другое место — читатель ушёл с него.
      if (origin.first === null || detail.reason === 'anchor') origin.first = position;
      else if (position !== origin.first) this.#moonOrigin = null;
    }
    if (position && position !== this.#saved) {
      this.#pending = { position, percent: detail.fraction ?? 0, index: detail.section?.current ?? null, range: detail.range };
      clearTimeout(this.#saveTimer);
      this.#saveTimer = setTimeout(() => void this.#flushProgress(), SAVE_DELAY_MS);
    }
  }

  /** Файл открыт без импорта (src-tauri/src/open_with.rs): позиция, закладки и выделения — только в окне. */
  get external(): boolean {
    return this.ref.library === EXTERNAL_LIBRARY;
  }

  /**
   * Добавляет книгу без импорта в библиотеку: обычный импорт, затем позиция, закладки и выделения
   * переходят к книге библиотеки, и вместо этого окна открывается её окно.
   */
  async addToLibrary(): Promise<void> {
    if (!this.external || this.adding) return;
    this.adding = true;
    try {
      const added = await readerApi.addExternal(this.ref.id);
      const ref: BookRef = { library: added.library, id: added.id, format: this.ref.format };
      await this.#flushProgress();
      if (this.#current) await readerApi.saveProgress(ref, this.#current);
      for (const { position, percent, label, excerpt } of this.bookmarks) {
        await readerApi.addBookmark(ref, { position, percent, label, excerpt });
      }
      for (const { position, percent, color, style, text, note, chapter } of this.highlights) {
        await readerApi.addHighlight(ref, { position, percent, color: color as HighlightColor, style: style as HighlightStyle, text, note, chapter });
      }
      await readerApi.replaceReader(added.id, this.ref.format);
    } catch (err) {
      this.showToast(errorText(err));
      this.adding = false;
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
      const saved: ReadingProgress = { position: progress.position, percent: progress.percent, moon: this.#moon(progress) };
      this.#current = saved;
      this.#saving = this.#saving.then(() =>
        readerApi
          .saveProgress(this.ref, saved)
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
    const rtl = this.view?.book?.dir === 'rtl';
    return this.#go('turn', () => this.#animate(forward !== rtl, () => (forward ? this.view?.next(distance) : this.view?.prev(distance))));
  };
  /** Листание страницами — с анимацией из настроек; прокрутка и лента — без неё. */
  #animate(fromRight: boolean, turn: () => Promise<unknown> | void | undefined): Promise<unknown> | void | undefined {
    const s = settings.values;
    const paged = this.fixedLayout || (s.flow === 'paginated' && !this.view?.renderer?.hasAttribute('strip'));
    return paged && s.animation !== 'none' ? animatedTurn(s, fromRight, turn) : turn();
  }
  next = () => void this.turnPage(true);
  prev = () => void this.turnPage(false);
  goLeft = () => {
    this.barsShown = false;
    void this.#go('turn', () => this.#animate(false, () => this.view?.goLeft()));
  };
  goRight = () => {
    this.barsShown = false;
    void this.#go('turn', () => this.#animate(true, () => this.view?.goRight()));
  };
  back = () => void this.#go('jump', () => this.view?.history.back());
  forward = () => void this.#go('jump', () => this.view?.history.forward());
  goTo = (target: string) => void this.#go('jump', () => this.view?.goTo(target));

  /** Ссылка внутри окна сноски. */
  footnoteLink(raw: string): void {
    const view = this.view;
    if (!view || !raw) return;
    void this.footnote.fromInner(view, raw, (target) => this.goTo(target), (href) => void globalThis.open(href, '_blank'));
  }

  /** «Перейти к сноске в тексте»: обычный переход, «Назад» вернёт к месту чтения. */
  footnoteGo(): void {
    const href = this.footnote.href;
    this.footnote.close();
    if (href) this.goTo(href);
  }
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
    // Место из MoonReader ещё ищется или не нашлось: процента у него нет.
    else if (!isImported(bookmark.position)) this.goToFraction(bookmark.percent);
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
      this.bookmarks = [...this.bookmarks, bookmark].sort(byPosition);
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

  // Выделения: рисуются на слое раздела foliate-js, когда раздел загружен (create-overlay).

  /** Раздел книги, в котором выделение (null — позиция от другой версии разметки или не разбирается). */
  #sectionOf(highlight: Highlight): number | null {
    let index = this.#sections.get(highlight.id);
    if (index === undefined) {
      const cfi = this.decode(highlight.position);
      index = cfi ? (this.#quickSection(cfi) ?? this.#resolveSection(cfi)) : null;
      this.#sections.set(highlight.id, index);
    }
    return index;
  }

  #resolveSection(cfi: string): number | null {
    try {
      return this.view?.resolveCFI(cfi).index ?? null;
    } catch {
      return null;
    }
  }

  /** Выделение по CFI: словарь строится заново, только когда список изменился. */
  #byCfi(cfi: string): Highlight | undefined {
    if (this.#cfiIndex?.list !== this.highlights) {
      const map = new Map<string, Highlight>();
      for (const highlight of this.highlights) {
        const key = this.decode(highlight.position);
        if (key) map.set(key, highlight);
      }
      this.#cfiIndex = { list: this.highlights, map };
    }
    return this.#cfiIndex.map.get(cfi);
  }

  /** Рисует выделение (или стирает), если его раздел загружен. */
  #paint(highlight: Highlight, remove = false): void {
    const cfi = this.decode(highlight.position);
    if (!cfi || !this.view) return;
    this.view.addAnnotation({ value: cfi }, remove).catch((err) => console.error('highlight', err));
  }

  #drawSection(index: number): void {
    for (const highlight of this.highlights) {
      if (this.#sectionOf(highlight) === index) this.#paint(highlight);
    }
  }

  #rect(range: Range): Rect | null {
    const visible = this.view?.getBoundingClientRect();
    return visible ? rangeRect(range, visible) : null;
  }

  /** Щелчок по выделению: его панель (если в это время не выделяют текст). */
  #showHighlight(cfi: string, range: Range): void {
    const highlight = this.#byCfi(cfi);
    if (!highlight || range.startContainer.ownerDocument?.getSelection()?.isCollapsed === false) return;
    const anchor = this.#rect(range);
    if (anchor) this.popup = { anchor, selection: null, highlight: highlight.id, editing: false };
  }

  /** Мышью выделили текст: панель действий над ним. */
  showSelection(doc: Document): void {
    const selection = doc.getSelection();
    if (!selection || selection.isCollapsed || selection.rangeCount === 0) return;
    const text = selection.toString().trim();
    if (!text) return;
    const range = selection.getRangeAt(0).cloneRange();
    const anchor = this.#rect(range);
    if (!anchor) return;
    const content = this.view?.renderer.getContents().find((c) => c.doc === doc);
    const index = !this.fixedLayout && content?.index !== undefined ? content.index : null;
    this.popup = { anchor, selection: { doc, index, range, text }, highlight: null, editing: false };
  }

  /** Щелчок пришёлся на выделение (его панель откроет событие show-annotation). */
  hitsHighlight(doc: Document, point: { x: number; y: number }): boolean {
    const overlayer = this.view?.renderer.getContents().find((c) => c.doc === doc)?.overlayer;
    const [key] = overlayer?.hitTest(point) ?? [];
    return key !== undefined && !key.startsWith('foliate-search:');
  }

  /**
   * Карточка словаря у выделенного текста (или у сохранённого выделения под панелью);
   * без выделения — пустая карточка вверху окна, слово вводят сами.
   */
  lookup(): void {
    const popup = this.popup;
    const highlight = popup?.highlight != null ? this.highlights.find((h) => h.id === popup.highlight) : undefined;
    const text = popup?.selection?.text ?? highlight?.text ?? '';
    const middle = innerWidth / 2;
    const anchor = popup?.anchor ?? { left: middle, right: middle, top: 48, bottom: 48 };
    this.closePopup();
    this.dictionary.show(text, anchor);
  }

  /** Закрывает панель над текстом; clearSelection — и снимает выделение мышью. */
  closePopup(clearSelection = false): void {
    const selection = this.popup?.selection;
    this.popup = null;
    if (clearSelection) selection?.doc.getSelection()?.removeAllRanges();
  }

  /** Сохраняет выделенный мышью текст; editNote — и открывает редактор заметки. */
  async addHighlight(color: HighlightColor, editNote = false): Promise<void> {
    const popup = this.popup;
    const selection = popup?.selection;
    const view = this.view;
    const info = this.info;
    if (!popup || !selection || selection.index === null || !view || !info) return;
    const cfi = view.getCFI(selection.index, selection.range);
    const style = settings.values.highlightStyle;
    // Тот же текст выделили ещё раз — меняется цвет прежнего выделения.
    const same = this.#byCfi(cfi);
    try {
      const highlight = same
        ? await readerApi.updateHighlight(info.library, same.id, { color, style })
        : await readerApi.addHighlight(this.ref, {
            position: this.#prefix + cfi,
            percent: rangeFraction(view, selection.index, selection.range),
            color,
            style,
            text: selection.text,
            note: null,
            chapter: view.getProgressOf(selection.index, selection.range).tocItem?.label ?? null,
          });
      this.#sections.set(highlight.id, selection.index);
      this.#put(highlight);
      selection.doc.getSelection()?.removeAllRanges();
      if (color !== settings.values.highlightColor) settings.set({ highlightColor: color });
      this.popup = editNote ? { anchor: popup.anchor, selection: null, highlight: highlight.id, editing: true } : null;
    } catch (err) {
      console.error('highlight', err);
    }
  }

  /** Меняет цвет, вид или заметку; false — не удалось. */
  async updateHighlight(id: number, changes: HighlightChanges): Promise<boolean> {
    const info = this.info;
    if (!info) return false;
    try {
      this.#put(await readerApi.updateHighlight(info.library, id, changes));
      // Последний выбранный цвет и вид — у следующих выделений.
      if (changes.color && changes.color !== settings.values.highlightColor) settings.set({ highlightColor: changes.color });
      if (changes.style && changes.style !== settings.values.highlightStyle) settings.set({ highlightStyle: changes.style });
      return true;
    } catch (err) {
      console.error('highlight', err);
      return false;
    }
  }

  /** Новое или изменённое выделение — в список и на страницу. */
  #put(highlight: Highlight): void {
    this.highlights = [...this.highlights.filter((h) => h.id !== highlight.id), highlight].sort(byPosition);
    this.#paint(highlight);
  }

  async removeHighlight(id: number): Promise<void> {
    const info = this.info;
    const highlight = this.highlights.find((h) => h.id === id);
    if (!info || !highlight) return;
    try {
      await readerApi.removeHighlight(info.library, id);
      this.highlights = this.highlights.filter((h) => h.id !== id);
      this.#paint(highlight, true);
      this.#sections.delete(id);
      if (this.popup?.highlight === id) this.popup = null;
    } catch (err) {
      console.error('highlight', err);
    }
  }

  showToast(text: string): void {
    this.toast = text;
    clearTimeout(this.#toastTimer);
    this.#toastTimer = setTimeout(() => (this.toast = null), TOAST_MS);
  }

  hideToast(): void {
    clearTimeout(this.#toastTimer);
    this.toast = null;
  }

  /** Вкладка поиска и фокус в строке поиска. */
  openSearch(): void {
    this.panel = 'search';
    this.settingsOpen = false;
    this.searchFocus++;
  }

  goToHighlight = (highlight: Highlight) => {
    const cfi = this.decode(highlight.position);
    if (cfi) this.goTo(cfi);
    else if (!isImported(highlight.position)) this.goToFraction(highlight.percent);
  };

  /** Сохраняет выделения в Markdown; путь файла или null (сохранение отменили). */
  async exportHighlights(): Promise<string | null> {
    const info = this.info;
    if (!info || this.highlights.length === 0) return null;
    return readerApi.exportHighlights(t.reader.highlights.fileName(info.title), highlightsMarkdown(info, this.highlights));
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
  search: () => reader.search,
  auto: () => reader.auto,
  speech: () => reader.speech,
  dictionary: () => reader.dictionary,
  footnote: () => reader.footnote,
  settings: () => settings,
  panel: () => reader.panel,
  flush: () => reader.flush(),
  session: () => reader.session.totals(),
  remaining: () => reader.remaining,
  close: () => getCurrentWindow().close(),
};
