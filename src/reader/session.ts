/**
 * Сессия чтения: время чтения без пауз и пройденный объём. Сохраняется в базу (reading_sessions) не
 * реже раза в минуту, когда окно прячут и когда его закрывают; по сессиям ядро считает скорость
 * и статистику. Время считается между действиями читателя (листание, клавиши, колесо, щелчки).
 */
import { readerApi, type BookRef, type SessionData, type StatusChange } from './api';
import type { Totals } from './progress';

/** Без действий дольше — читатель отвлёкся: засчитывается не больше «хвоста» (#tail). */
const IDLE_MS = 5 * 60_000;
/** После такой паузы (или скрытого окна) — новая сессия. */
const GAP_MS = 10 * 60_000;
/** Сессия сохраняется не реже этого. */
const SAVE_MS = 60_000;
/** Сессии короче этого и без пролистанных страниц не сохраняются. */
const MIN_SAVE_MS = 20_000;
/** «Хвост» — не меньше этого. */
const TAIL_MIN_MS = 30_000;

/** Пролистано вперёд: единицы размера и знаки. */
export interface Turn {
  units: number;
  chars: number;
}

export class SessionTracker {
  readonly #ref: BookRef;
  #session: SessionData | null = null;
  /** Последнее действие, performance.now(). */
  #last = performance.now();
  #hiddenAt: number | null = document.visibilityState === 'hidden' ? performance.now() : null;
  #percent = 0;
  #bookUnits = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #saving: Promise<void> = Promise.resolve();
  #closed: Totals = { units: 0, chars: 0, pages: 0, activeMs: 0 };

  readonly #onStatus: (change: StatusChange) => void;

  /** onStatus — статус книги сменился сам (сессия дошла до порога «Читаю» или «Прочитано»). */
  constructor(ref: BookRef, onStatus: (change: StatusChange) => void = () => {}) {
    this.#ref = ref;
    this.#onStatus = onStatus;
    document.addEventListener('visibilitychange', () => this.#onVisibility());
  }

  /** Размер книги в единицах размера (для оставшегося времени в главном окне). */
  set bookUnits(units: number) {
    this.#bookUnits = Math.round(units);
  }

  /** Место при открытии книги: с него начнётся первая сессия. */
  set percent(value: number) {
    this.#percent = value;
  }

  /** Прочитано в этом окне. */
  totals(): Totals {
    const s = this.#session;
    return {
      units: this.#closed.units + (s?.bytes ?? 0),
      chars: this.#closed.chars + (s?.chars ?? 0),
      pages: this.#closed.pages + (s?.pages ?? 0),
      activeMs: this.#closed.activeMs + (s?.activeMs ?? 0),
    };
  }

  /** Читатель что-то сделал (клавиша, колесо, щелчок). */
  input(): void {
    this.#touch();
  }

  /** Новое место в книге; turn — пролистано вперёд (засчитывается как прочитанное). */
  moved(percent: number, turn: Turn | null): void {
    this.#touch();
    const s = this.#session;
    this.#percent = percent;
    if (!s) return;
    s.endPercent = percent;
    if (turn) {
      s.bytes += Math.round(turn.units);
      s.chars += Math.round(turn.chars);
      s.pages += 1;
    }
    if (this.#timer === undefined) {
      this.#timer = setTimeout(() => {
        this.#timer = undefined;
        void this.#save();
      }, SAVE_MS);
    }
  }

  /** Окно закрывают: засчитать время с последнего действия и сохранить. */
  flush(): Promise<void> {
    clearTimeout(this.#timer);
    this.#timer = undefined;
    if (this.#hiddenAt === null) this.#credit(performance.now());
    return this.#save();
  }

  /** Время с последнего действия — в текущую сессию; долгая пауза закрывает её. */
  #touch(): void {
    if (this.#hiddenAt !== null) return;
    const now = performance.now();
    if (this.#session && now - this.#last > GAP_MS) {
      this.#credit(now);
      this.#close();
    } else {
      this.#credit(now);
    }
    if (!this.#session) this.#open();
  }

  #credit(now: number): void {
    const idle = now - this.#last;
    this.#last = now;
    if (this.#session) this.#session.activeMs += idle <= IDLE_MS ? idle : this.#tail();
  }

  /** Последняя страница перед паузой: две средние страницы, от 30 с до IDLE_MS. */
  #tail(): number {
    const s = this.#session;
    const average = s && s.pages >= 3 ? s.activeMs / s.pages : 60_000;
    return Math.min(IDLE_MS, Math.max(TAIL_MIN_MS, 2 * average));
  }

  #open(): void {
    const now = Date.now();
    this.#session = {
      id: null,
      startedAt: now,
      endedAt: now,
      activeMs: 0,
      startPercent: this.#percent,
      endPercent: this.#percent,
      bytes: 0,
      chars: 0,
      pages: 0,
      bookBytes: this.#bookUnits,
    };
  }

  #close(): void {
    const s = this.#session;
    if (!s) return;
    void this.#save(s);
    this.#closed = {
      units: this.#closed.units + s.bytes,
      chars: this.#closed.chars + s.chars,
      pages: this.#closed.pages + s.pages,
      activeMs: this.#closed.activeMs + s.activeMs,
    };
    this.#session = null;
  }

  #onVisibility(): void {
    const now = performance.now();
    if (document.visibilityState === 'hidden') {
      if (this.#hiddenAt !== null) return;
      this.#credit(now);
      this.#hiddenAt = now;
      void this.#save();
    } else if (this.#hiddenAt !== null) {
      if (now - this.#hiddenAt > GAP_MS) this.#close();
      this.#hiddenAt = null;
      this.#last = now;
    }
  }

  /** Сохраняет сессию, если она чего-то стоит; сохранения идут по очереди (номер — от первого). */
  #save(session = this.#session): Promise<void> {
    if (!session || (session.activeMs < MIN_SAVE_MS && session.pages === 0)) return this.#saving;
    this.#saving = this.#saving.then(async () => {
      try {
        const saved = await readerApi.saveSession(this.#ref, {
          ...session,
          endedAt: Date.now(),
          activeMs: Math.round(session.activeMs),
          bookBytes: session.bookBytes || this.#bookUnits,
        });
        session.id = saved.id;
        if (saved.status) this.#onStatus(saved.status);
      } catch (err) {
        console.error('save session', err);
      }
    });
    return this.#saving;
  }
}
