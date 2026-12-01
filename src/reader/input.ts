/** Клавиши, колесо мыши и щелчки по краям страницы. Обработчики висят и на окне, и на документах книги. */
import { DEFAULTS, LIMITS, settings } from './settings.svelte';
import { reader } from './state.svelte';

/** Сколько пикселей прокрутки колесом перелистывают страницу. */
const WHEEL_STEP = 60;
/** После перелистывания колесо ненадолго не действует: иначе инерция тачпада листает дальше. */
const WHEEL_PAUSE_MS = 250;
/** Шаг стрелок вверх и вниз в режиме прокрутки, px. */
const ARROW_SCROLL = 80;
/** Доля ширины слева и справа, щелчок по которой листает страницы. */
const EDGE = 0.25;

let wheelSum = 0;
let wheelPausedUntil = 0;

const paginated = () => reader.fixedLayout || settings.values.flow === 'paginated';

export function changeFontSize(direction: 1 | -1): void {
  const { min, max } = LIMITS.fontSize;
  settings.set({ fontSize: Math.min(max, Math.max(min, settings.values.fontSize + direction)) });
}

export function togglePanel(panel: 'toc' | 'bookmarks'): void {
  reader.panel = reader.panel === panel ? null : panel;
  reader.settingsOpen = false;
}

/** PDF по ширине: страница прокручивается сама, листаем только у её края. */
function scrollsInside(deltaY: number): boolean {
  if (!reader.fixedLayout || settings.values.zoom !== 'fit-width') return false;
  const el = reader.view?.renderer;
  if (!el) return false;
  return deltaY > 0 ? el.scrollTop + el.clientHeight < el.scrollHeight - 2 : el.scrollTop > 1;
}

async function turn(forward: boolean): Promise<void> {
  await reader.turnPage(forward);
  const view = reader.view;
  if (view && reader.fixedLayout && settings.values.zoom === 'fit-width') {
    view.renderer.scrollTop = forward ? 0 : view.renderer.scrollHeight;
  }
}

export function onWheel(e: WheelEvent): void {
  reader.session.input();
  if (e.ctrlKey) {
    e.preventDefault();
    if (!reader.fixedLayout) changeFontSize(e.deltaY < 0 ? 1 : -1);
    return;
  }
  if (!paginated() || scrollsInside(e.deltaY)) return;
  e.preventDefault();
  const now = performance.now();
  if (now < wheelPausedUntil) return;
  wheelSum += Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
  if (Math.abs(wheelSum) < WHEEL_STEP) return;
  void turn(wheelSum > 0);
  wheelSum = 0;
  wheelPausedUntil = now + WHEEL_PAUSE_MS;
}

export function onKey(e: KeyboardEvent): void {
  reader.session.input();
  const target = e.target as Element | null;
  if (e.key === 'Escape') {
    if (reader.settingsOpen) reader.settingsOpen = false;
    else if (reader.panel) reader.panel = null;
    else if (reader.fullscreen) void reader.toggleFullscreen();
    else return;
    e.preventDefault();
    return;
  }
  if (target?.closest?.('input, select, textarea')) return;
  if (e.key === 'F11') {
    e.preventDefault();
    void reader.toggleFullscreen();
    return;
  }
  const ctrl = e.ctrlKey || e.metaKey;
  if (ctrl && !e.altKey) {
    switch (e.code) {
      case 'KeyD':
        void reader.toggleBookmark();
        break;
      case 'KeyT':
        togglePanel('toc');
        break;
      case 'KeyB':
        togglePanel('bookmarks');
        break;
      case 'Equal':
      case 'NumpadAdd':
        changeFontSize(1);
        break;
      case 'Minus':
      case 'NumpadSubtract':
        changeFontSize(-1);
        break;
      case 'Digit0':
      case 'Numpad0':
        settings.set({ fontSize: DEFAULTS.fontSize });
        break;
      case 'Home':
        reader.goToFraction(0);
        break;
      case 'End':
        reader.goToFraction(1);
        break;
      default:
        return;
    }
    e.preventDefault();
    return;
  }
  if (e.altKey) {
    if (e.key === 'ArrowLeft') reader.back();
    else if (e.key === 'ArrowRight') reader.forward();
    else return;
    e.preventDefault();
    return;
  }
  // Пробел и Enter на кнопке нажимают кнопку.
  if ((e.key === ' ' || e.key === 'Enter') && target?.closest?.('button')) return;
  const scrolled = !paginated();
  switch (e.key) {
    case 'ArrowLeft':
      reader.goLeft();
      break;
    case 'ArrowRight':
      reader.goRight();
      break;
    case 'ArrowUp':
      if (scrolled) void reader.turnPage(false, ARROW_SCROLL);
      else if (!scrollsInside(-1)) void turn(false);
      else return;
      break;
    case 'ArrowDown':
      if (scrolled) void reader.turnPage(true, ARROW_SCROLL);
      else if (!scrollsInside(1)) void turn(true);
      else return;
      break;
    case 'PageUp':
      void turn(false);
      break;
    case 'PageDown':
      void turn(true);
      break;
    case ' ':
      void turn(!e.shiftKey);
      break;
    default:
      return;
  }
  e.preventDefault();
}

/** Боковые кнопки мыши — назад и вперёд по переходам. */
export function onMouseUp(e: MouseEvent): void {
  reader.session.input();
  if (e.button === 3) reader.back();
  else if (e.button === 4) reader.forward();
  else return;
  e.preventDefault();
}

/** Щелчок у левого или правого края страницы листает её (x — в координатах окна). */
function clickEdge(x: number): void {
  if (!paginated()) return;
  const rect = reader.view?.getBoundingClientRect();
  if (!rect || rect.width === 0) return;
  const at = (x - rect.left) / rect.width;
  if (at < EDGE) reader.goLeft();
  else if (at > 1 - EDGE) reader.goRight();
}

/** Щелчок по полям вокруг текста (вне документа книги). */
export function onViewClick(e: MouseEvent): void {
  if (e.button === 0 && e.target === reader.view) clickEdge(e.clientX);
}

/** Обработчики для каждого загруженного документа книги (раздела или страницы PDF). */
export function attachDocument(doc: Document): void {
  doc.addEventListener('keydown', onKey);
  doc.addEventListener('wheel', onWheel, { passive: false });
  doc.addEventListener('mouseup', onMouseUp);
  doc.addEventListener('pointerdown', () => reader.session.input());
  doc.addEventListener('click', (e) => {
    // Ссылки foliate-js обрабатывает сам и отменяет действие по умолчанию.
    if (e.defaultPrevented || e.button !== 0) return;
    if (!doc.getSelection()?.isCollapsed) return;
    if ((e.target as Element | null)?.closest?.('a, button, input, select, textarea, audio, video')) return;
    const frame = doc.defaultView?.frameElement;
    if (frame) clickEdge(frame.getBoundingClientRect().left + e.clientX);
  });
}
