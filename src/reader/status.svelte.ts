/** Статус книги сменился сам (сессия чтения дошла до конца книги): сообщение с отменой. */
import { readerApi, type BookRef, type StatusChange } from './api';

/** Столько сообщение остаётся на экране. */
const NOTICE_MS = 10_000;

export class StatusNotice {
  /** Показанная смена статуса; null — сообщения нет. */
  change = $state<StatusChange | null>(null);
  readonly #ref: BookRef;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(ref: BookRef) {
    this.#ref = ref;
  }

  /** «Прочитано» — сообщение с отменой; «Читаю» ставится молча. */
  show(change: StatusChange): void {
    if (change.to !== 'read') return;
    this.change = change;
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => (this.change = null), NOTICE_MS);
  }

  /** Вернуть прежний статус. */
  undo(): void {
    const change = this.change;
    this.close();
    if (change) readerApi.setStatus(this.#ref, change.from).catch((err: unknown) => console.error('set status', err));
  }

  close(): void {
    clearTimeout(this.#timer);
    this.change = null;
  }
}
