/** Карточка словаря: перевод выделенного слова, переходы по ссылкам статей и «Назад». */
import { listen } from '@tauri-apps/api/event';
import { errorText } from '../lib/errors';
import { readerApi, type Lookup } from './api';
import type { Rect } from './highlights';

/** Шагов «Назад» не больше. */
const MAX_HISTORY = 50;

/** Короткий текст (слово, выражение) можно перевести в словаре. */
export function lookupable(text: string): boolean {
  const trimmed = text.trim();
  return trimmed.length > 0 && trimmed.length <= 80 && trimmed.split(/\s+/).length <= 5;
}

export class Dictionary {
  /** Где слово, в координатах окна; null — карточка закрыта. */
  anchor = $state<Rect | null>(null);
  query = $state('');
  result = $state<Lookup | null>(null);
  error = $state<string | null>(null);
  loading = $state(false);
  history = $state<string[]>([]);
  #generation = 0;

  constructor() {
    // Индексация закончилась, словарь включили или выключили — ответ мог измениться.
    void listen<unknown>('dictionaries-changed', (e) => {
      if (e.payload === null) this.refresh();
    }).catch(() => {});
  }

  get open(): boolean {
    return this.anchor !== null;
  }

  /** Открывает карточку у слова; пустой текст — слово вводят в поле карточки. */
  show(text: string, anchor: Rect): void {
    this.anchor = anchor;
    this.history = [];
    this.result = null;
    this.error = null;
    this.query = '';
    void this.lookup(text, false);
  }

  /** Ищет слово; remember — прежнее слово попадает в «Назад». */
  async lookup(text: string, remember = true): Promise<void> {
    const query = text.replace(/\s+/g, ' ').trim();
    if (remember && this.query && query !== this.query) {
      this.history = [...this.history.slice(-(MAX_HISTORY - 1)), this.query];
    }
    this.query = query;
    const generation = ++this.#generation;
    if (!query) {
      this.result = null;
      this.error = null;
      this.loading = false;
      return;
    }
    this.loading = true;
    try {
      const result = await readerApi.lookupWord(query);
      if (generation !== this.#generation) return;
      this.result = result;
      this.error = null;
    } catch (err) {
      if (generation !== this.#generation) return;
      console.error('lookup', err);
      this.result = null;
      this.error = errorText(err);
    } finally {
      if (generation === this.#generation) this.loading = false;
    }
  }

  back(): void {
    const previous = this.history.at(-1);
    if (previous === undefined) return;
    this.history = this.history.slice(0, -1);
    void this.lookup(previous, false);
  }

  close(): void {
    this.#generation++;
    this.anchor = null;
    this.result = null;
    this.error = null;
    this.loading = false;
    this.history = [];
    this.query = '';
  }

  refresh(): void {
    if (this.open && this.query) void this.lookup(this.query, false);
  }
}
