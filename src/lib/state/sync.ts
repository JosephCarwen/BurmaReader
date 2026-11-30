import { events } from '../api';
import { library } from './library.svelte';

/** Во время импорта ядро сообщает об изменениях часто; перечитываем не чаще раза в этот срок. */
const REFRESH_INTERVAL_MS = 300;

let timer: ReturnType<typeof setTimeout> | undefined;
let lastRefresh = 0;

function scheduleRefresh(): void {
  if (timer) return;
  const wait = Math.max(0, lastRefresh + REFRESH_INTERVAL_MS - performance.now());
  timer = setTimeout(() => {
    timer = undefined;
    lastRefresh = performance.now();
    void library.refresh({ keepRows: true });
  }, wait);
}

/** Подписка на изменения библиотеки в ядре. */
export async function initSync(): Promise<void> {
  await events.onLibraryChanged(scheduleRefresh);
}
