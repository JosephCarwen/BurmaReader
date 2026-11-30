import { actions } from './actions';
import { library } from './state/library.svelte';

export interface NavSteps {
  /** На сколько элементов сдвигают стрелки вверх и вниз (в сетке — длина ряда). */
  vertical: number;
  /** Сколько элементов помещается на экран (PageUp/PageDown). */
  page: number;
  /** Работают ли стрелки влево и вправо (только в сетке). */
  horizontal: boolean;
}

/**
 * Общая клавиатурная навигация таблицы и сетки.
 * Возвращает индекс новой текущей книги, чтобы вызывающий прокрутил к ней.
 */
export function handleNavKey(e: KeyboardEvent, steps: NavSteps): number | null {
  const total = library.total;
  if (total === 0) return null;
  const ctrl = e.ctrlKey || e.metaKey;

  if (ctrl && e.key.toLowerCase() === 'a') {
    e.preventDefault();
    void library.selectAll();
    return null;
  }
  if (e.key === 'Enter') {
    e.preventDefault();
    actions.read();
    return null;
  }
  // E — изменить метаданные (по физической клавише: работает и в русской раскладке).
  if (e.code === 'KeyE' && !ctrl && !e.altKey && !e.shiftKey) {
    e.preventDefault();
    void actions.edit();
    return null;
  }
  if (e.key === 'Delete') {
    e.preventDefault();
    void actions.remove();
    return null;
  }

  const current = library.currentIndex;
  let next: number;
  switch (e.key) {
    case 'ArrowDown':
      next = (current ?? -steps.vertical) + steps.vertical;
      break;
    case 'ArrowUp':
      next = (current ?? 0) - steps.vertical;
      break;
    case 'ArrowRight':
      if (!steps.horizontal) return null;
      next = (current ?? -1) + 1;
      break;
    case 'ArrowLeft':
      if (!steps.horizontal) return null;
      next = (current ?? 0) - 1;
      break;
    case 'PageDown':
      next = (current ?? 0) + steps.page;
      break;
    case 'PageUp':
      next = (current ?? 0) - steps.page;
      break;
    case 'Home':
      next = 0;
      break;
    case 'End':
      next = total - 1;
      break;
    default:
      return null;
  }

  e.preventDefault();
  next = Math.min(total - 1, Math.max(0, next));
  if (e.shiftKey) void library.selectRange(next, ctrl);
  else void library.selectOnly(next);
  return next;
}
