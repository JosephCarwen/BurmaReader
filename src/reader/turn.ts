/**
 * Анимация листания — View Transitions: снимок страницы до листания и после, анимируется только
 * область книги (`view-transition-name: book-page` у .book). Снимок захватывает и содержимое
 * фреймов разделов, поэтому один механизм — у EPUB, FB2, MOBI, PDF и CBZ. Новое листание во время
 * анимации завершает её сразу (skipTransition), открытие книги и переходы не анимируются.
 */
import type { ReaderSettings } from './settings.svelte';

const EASE = { linear: 'linear', ease: 'cubic-bezier(0.2, 0.7, 0.3, 1)' } as const;

let current: ViewTransition | null = null;

/** Листание с анимацией по настройкам; `fromRight` — новая страница приходит справа. */
export async function animatedTurn(s: ReaderSettings, fromRight: boolean, turn: () => Promise<unknown> | void | undefined): Promise<void> {
  current?.skipTransition();
  current = null;
  if (s.animation === 'none' || document.hidden || typeof document.startViewTransition !== 'function') {
    await turn();
    return;
  }
  const root = document.documentElement;
  root.dataset.turn = s.animation;
  root.dataset.turnFrom = fromRight ? 'right' : 'left';
  root.style.setProperty('--turn-ms', `${s.animationMs}ms`);
  root.style.setProperty('--turn-ease', EASE[s.animationEase]);
  let done: Promise<unknown> = Promise.resolve();
  const transition = document.startViewTransition(() => {
    done = Promise.resolve(turn());
    return done.then(() => undefined, () => undefined);
  });
  current = transition;
  transition.finished.finally(() => {
    if (current !== transition) return;
    current = null;
    delete root.dataset.turn;
  });
  // Ошибка снимка (окно свернули) — не ошибка листания.
  transition.ready.catch(() => {});
  await transition.updateCallbackDone.catch(() => {});
  await done;
}
