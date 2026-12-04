/**
 * Автопрокрутка и автолистание. В режиме прокрутки текст плавно едет вверх (строк в минуту), в режиме
 * страниц, у PDF и комиксов страница листается через заданное время. Щелчок по странице — пауза,
 * Esc — стоп; пока открыты панель, настройки или панель выделения, текст стоит. Засчитывается как
 * чтение: relocate при прокрутке и листание через turnPage.
 */
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { Location, View } from '../../vendor/foliate-js/view.js';
import { settings } from './settings.svelte';

/** Панель скорости после запуска и изменения скорости видна столько, мс. */
const HINT_MS = 2500;
/** Шаг таймера автолистания, мс. */
const TICK_MS = 250;
/** Кадр дольше этого (окно тормозило) засчитывается как этот: без рывка. */
const MAX_FRAME_MS = 100;
/**
 * Физический пиксель проходится дольше — следующий кадр по таймеру, а не каждый кадр: 60 кадров
 * в секунду стоят ~5 % ядра даже без движения, а на медленной скорости текст сдвигается на пиксель
 * несколько раз в секунду.
 */
const EVERY_FRAME_MS = 30;
/** Таймер будит чуть раньше: следующий кадр после него — уже в срок. */
const WAKE_EARLY_MS = 8;
/** Листание не сдвинуло книгу: столько ждать relocate (отрисовщик мог быть занят листанием читателя). */
const SETTLE_MS = 500;
/** Скорости на выбор: строк в минуту и секунд на страницу. */
const LINES = [2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 15, 16, 18, 20, 22, 25, 28, 30, 35, 40, 45, 50, 60, 70, 80, 90, 100, 120];
const SECONDS = [3, 4, 5, 6, 8, 10, 12, 15, 20, 25, 30, 40, 45, 60, 75, 90, 120, 150, 180, 240, 300];

interface Host {
  readonly view: View | null;
  readonly fixedLayout: boolean;
  readonly location: Location | null;
  /** Открыты панель, настройки или панель выделения: текст стоит. */
  readonly busy: boolean;
  barsShown: boolean;
  /** Чтение вслух: с автопрокруткой не идёт. */
  readonly speech: { stop(): void };
  turnPage(forward: boolean): Promise<unknown>;
}

/** Соседнее значение списка: больше (dir = 1) или меньше value. */
function nextValue(list: readonly number[], value: number, dir: 1 | -1): number {
  if (dir > 0) return list.find((v) => v > value) ?? list[list.length - 1];
  return list.findLast((v) => v < value) ?? list[0];
}

export class AutoScroll {
  /** Включена (идёт или на паузе). */
  active = $state(false);
  paused = $state(false);
  /** Плавная прокрутка; иначе — листание через время. */
  smooth = $state(false);
  /** Панель скорости видна: после запуска и изменения скорости, пока над ней мышь. */
  hint = $state(false);

  readonly #host: Host;
  #raf = 0;
  #timer: ReturnType<typeof setInterval> | undefined;
  /** Таймер до следующего кадра прокрутки (медленная прокрутка). */
  #wake: ReturnType<typeof setTimeout> | undefined;
  #hintTimer: ReturnType<typeof setTimeout> | undefined;
  #lastFrame = 0;
  /** Сколько прошло с последнего листания, мс. */
  #elapsed = 0;
  /** Идёт переход к следующей странице или разделу. */
  #turning = false;
  /** Раздел кончился, а последний экран ещё читают: прокрутка «вхолостую», px. */
  #overrun = 0;
  #hovered = false;

  constructor(host: Host) {
    this.#host = host;
    // Окно спрятали или свернули — пауза: продолжит сам читатель. Свёрнутое окно WebView2 скрытым
    // не считает (visibilityState остаётся 'visible', кадры идут), поэтому о сворачивании спрашиваем окно.
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'hidden') this.pause();
    });
    const win = getCurrentWindow();
    win
      .onResized(async () => {
        if (this.active && !this.paused && (await win.isMinimized())) this.pause();
      })
      .catch(() => {});
  }

  toggle(): void {
    if (this.active) this.stop();
    else this.start();
  }

  start(): void {
    if (!this.#host.view) return;
    this.#host.speech.stop();
    this.#host.barsShown = false;
    this.active = true;
    this.paused = false;
    this.#overrun = 0;
    this.#run();
    this.#showHint();
  }

  stop(): void {
    this.#halt();
    clearTimeout(this.#hintTimer);
    this.active = false;
    this.paused = false;
    this.hint = false;
  }

  pause(): void {
    if (!this.active || this.paused) return;
    this.#halt();
    this.paused = true;
  }

  resume(): void {
    if (!this.active || !this.paused) return;
    this.paused = false;
    this.#run();
    this.#showHint();
  }

  togglePause(): void {
    if (this.paused) this.resume();
    else this.pause();
  }

  /** Быстрее (dir = 1) или медленнее. */
  change(dir: 1 | -1): void {
    const values = settings.values;
    if (this.smooth) {
      settings.set({ autoScrollLines: nextValue(LINES, values.autoScrollLines, dir) });
      // Новая скорость — сразу, а не после пикселя на прежней (на медленной — до секунды).
      if (this.active && !this.paused) {
        this.#halt();
        this.#raf = requestAnimationFrame(this.#frame);
      }
    } else settings.set({ autoTurnSeconds: nextValue(SECONDS, values.autoTurnSeconds, dir > 0 ? -1 : 1) });
    this.#showHint();
  }

  /** Мышь над панелью скорости: панель не прячется. */
  hover(on: boolean): void {
    this.#hovered = on;
    if (on) clearTimeout(this.#hintTimer);
    else this.#showHint();
  }

  /** Новое место в книге: если перелистнул сам читатель, отсчёт до следующего листания — заново. */
  relocated(): void {
    if (!this.#turning) this.#elapsed = 0;
  }

  /** Плавная прокрутка: режим прокрутки и текст (не PDF и не комикс). */
  #canScroll(): boolean {
    return !this.#host.fixedLayout && settings.values.flow === 'scrolled' && !!this.#host.view?.renderer.canAutoScroll;
  }

  #run(): void {
    this.#halt();
    this.smooth = this.#canScroll();
    this.#lastFrame = 0;
    this.#elapsed = 0;
    if (this.smooth) this.#raf = requestAnimationFrame(this.#frame);
    else this.#timer = setInterval(this.#tick, TICK_MS);
  }

  #halt(): void {
    cancelAnimationFrame(this.#raf);
    this.#raf = 0;
    clearTimeout(this.#wake);
    this.#wake = undefined;
    clearInterval(this.#timer);
    this.#timer = undefined;
  }

  #frame = (time: number): void => {
    this.#raf = 0;
    // Режим сменили в настройках — листание через время.
    if (!this.#canScroll()) return this.#run();
    const { autoScrollLines, fontSize, lineHeight } = settings.values;
    // Скорость, px в мс, и время на физический пиксель.
    // В ленте страниц (две колонки) текст идёт по горизонтали: строка — доля ширины колонки.
    const scale = this.#host.view?.renderer.autoScrollScale ?? 1;
    const speed = (autoScrollLines * fontSize * lineHeight * scale) / 60_000;
    const step = 1 / (devicePixelRatio || 1) / speed;
    const dt = this.#lastFrame ? Math.min(Math.max(MAX_FRAME_MS, 2 * step), time - this.#lastFrame) : 0;
    this.#lastFrame = time;
    const renderer = this.#host.view?.renderer;
    if (renderer?.autoScroll && !this.#turning && !this.#host.busy && dt > 0) {
      const dy = speed * dt;
      if (renderer.autoScroll(dy)) this.#overrun = 0;
      // Конец раздела дошёл до низа окна, но последний экран ещё не прочитан: следующий раздел —
      // через время прокрутки на высоту экрана (у короткого раздела — на его высоту).
      else if ((this.#overrun += dy) >= Math.min(renderer.size ?? 0, renderer.viewSize ?? 0)) {
        this.#overrun = 0;
        void this.#advance();
      }
    }
    if (step < EVERY_FRAME_MS) this.#raf = requestAnimationFrame(this.#frame);
    else
      this.#wake = setTimeout(() => {
        this.#wake = undefined;
        this.#raf = requestAnimationFrame(this.#frame);
      }, step - WAKE_EARLY_MS);
  };

  #tick = (): void => {
    if (this.#canScroll()) return this.#run();
    if (this.#turning || this.#host.busy) return;
    this.#elapsed += TICK_MS;
    if (this.#elapsed >= settings.values.autoTurnSeconds * 1000) void this.#advance();
  };

  /** Следующая страница (при прокрутке — следующий раздел); место не сменилось — конец книги, стоп. */
  async #advance(): Promise<void> {
    const before = this.#host.location?.cfi;
    this.#turning = true;
    try {
      await this.#host.turnPage(true);
      // Отрисовщик был занят (читатель листал сам в тот же миг) — его relocate придёт чуть позже.
      if (this.#host.location?.cfi === before) await new Promise((resolve) => setTimeout(resolve, SETTLE_MS));
    } finally {
      this.#turning = false;
      this.#elapsed = 0;
    }
    if (this.active && this.#host.location?.cfi === before) this.stop();
  }

  #showHint(): void {
    this.hint = true;
    clearTimeout(this.#hintTimer);
    this.#hintTimer = setTimeout(() => {
      if (!this.#hovered) this.hint = false;
    }, HINT_MS);
  }
}
