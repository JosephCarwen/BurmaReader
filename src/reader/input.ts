/**
 * Клавиши, колесо мыши и щелчки по странице — действия по настройкам (controls.ts), выделение
 * текста мышью. Обработчики висят и на окне, и на документах книги.
 */
import { keyLabel, comboOf, type Action, type ZoneAction } from './controls';
import { framePoint } from './highlights';
import { onContextMenu } from './menu';
import { DEFAULTS, LIMITS, settings } from './settings.svelte';
import { reader } from './state.svelte';

/** Сколько пикселей прокрутки колесом перелистывают страницу. */
const WHEEL_STEP = 60;
/** После перелистывания колесо ненадолго не действует: иначе инерция тачпада листает дальше. */
const WHEEL_PAUSE_MS = 250;
/** Шаг стрелок вверх и вниз в режиме прокрутки, px. */
const ARROW_SCROLL = 80;

let wheelSum = 0;
let wheelPausedUntil = 0;
/** Нажатие закрыло настройки, оглавление или панель выделения: щелчок после него страницу не листает. */
let swallowClick = false;

/** Щелчок закрыл панель — не листать (флаг сбрасывается). */
function swallowed(): boolean {
  const value = swallowClick;
  swallowClick = false;
  return value;
}

const paginated = () => reader.fixedLayout || settings.values.flow === 'paginated';

export function changeFontSize(direction: 1 | -1): void {
  const { min, max } = LIMITS.fontSize;
  settings.set({ fontSize: Math.min(max, Math.max(min, settings.values.fontSize + direction)) });
}

export function togglePanel(panel: 'toc' | 'bookmarks' | 'highlights' | 'search'): void {
  reader.panel = reader.panel === panel ? null : panel;
  reader.settingsOpen = false;
}

/** Подсказка с первой клавишей действия: «Назад (Alt+←)». */
export function withKey(text: string, action: Action): string {
  const combo = settings.values.keys[action][0];
  return combo ? `${text} (${keyLabel(combo)})` : text;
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

/**
 * Выполняет действие. combo — сочетание, которым его вызвали: стрелки вверх и вниз в режиме
 * прокрутки сдвигают текст понемногу. false — действие не выполнено (клавиша остаётся браузеру).
 */
export function runAction(action: ZoneAction, combo?: string): boolean {
  switch (action) {
    case 'none':
      return false;
    case 'next':
    case 'prev': {
      const forward = action === 'next';
      if (combo === 'ArrowDown' || combo === 'ArrowUp') {
        if (!paginated()) {
          void reader.turnPage(forward, ARROW_SCROLL);
          return true;
        }
        if (scrollsInside(forward ? 1 : -1)) return false;
      }
      void turn(forward);
      return true;
    }
    case 'left':
      reader.goLeft();
      return true;
    case 'right':
      reader.goRight();
      return true;
    case 'nextChapter':
      reader.nextChapter();
      return true;
    case 'prevChapter':
      reader.prevChapter();
      return true;
    case 'back':
      reader.back();
      return true;
    case 'forward':
      reader.forward();
      return true;
    case 'toc':
    case 'bookmarks':
    case 'highlights':
      togglePanel(action);
      return true;
    case 'search':
      reader.openSearch();
      return true;
    case 'searchNext':
    case 'searchPrev':
      // Искать ещё нечего — строка поиска.
      if (reader.search.hits.length) reader.search.step(action === 'searchNext' ? 1 : -1);
      else reader.openSearch();
      return true;
    case 'lookup':
      reader.lookup();
      return true;
    case 'autoScroll':
      reader.auto.toggle();
      return true;
    case 'readAloud':
      reader.speech.playPause();
      return true;
    case 'readAloudNext':
    case 'readAloudPrev':
      // Без чтения вслух клавиши свободны.
      if (!reader.speech.active) return false;
      if (action === 'readAloudNext') reader.speech.next();
      else reader.speech.prev();
      return true;
    case 'autoScrollFaster':
    case 'autoScrollSlower':
      // Без автопрокрутки клавиши свободны.
      if (!reader.auto.active) return false;
      reader.auto.change(action === 'autoScrollFaster' ? 1 : -1);
      return true;
    case 'bookmark':
      void reader.toggleBookmark();
      return true;
    case 'bars':
      // Панели видны всегда, если они не прячутся.
      if (!reader.immersive) return false;
      reader.barsShown = !reader.barsShown;
      return true;
    case 'settings':
      reader.panel = null;
      reader.settingsOpen = !reader.settingsOpen;
      return true;
    case 'fullscreen':
      void reader.toggleFullscreen();
      return true;
    case 'fontBigger':
    case 'fontSmaller':
      if (!reader.fixedLayout) changeFontSize(action === 'fontBigger' ? 1 : -1);
      return true;
    case 'fontReset':
      settings.set({ fontSize: DEFAULTS.fontSize });
      return true;
    case 'start':
    case 'end':
      reader.goToFraction(action === 'start' ? 0 : 1);
      return true;
  }
}

export function onWheel(e: WheelEvent): void {
  reader.session.input();
  if (e.ctrlKey) {
    e.preventDefault();
    if (!reader.fixedLayout) changeFontSize(e.deltaY < 0 ? 1 : -1);
    return;
  }
  const renderer = reader.view?.renderer;
  if (!reader.fixedLayout && renderer?.strip) {
    stripWheel(e, renderer);
    return;
  }
  if (!paginated() || scrollsInside(e.deltaY)) return;
  e.preventDefault();
  if (!settings.values.wheel) return;
  const now = performance.now();
  if (now < wheelPausedUntil) return;
  const delta = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
  wheelSum += settings.values.wheelInvert ? -delta : delta;
  if (Math.abs(wheelSum) < WHEEL_STEP) return;
  void turn(wheelSum > 0);
  wheelSum = 0;
  wheelPausedUntil = now + WHEEL_PAUSE_MS;
}

/**
 * Лента страниц (две колонки и прокрутка): колесо сдвигает текст по пикселям; у края раздела —
 * следующий раздел, как у прокрутки. «Листать колесом» здесь не нужно: колесо — та же прокрутка.
 */
function stripWheel(e: WheelEvent, renderer: { stripBy?(dx: number): boolean }): void {
  e.preventDefault();
  const now = performance.now();
  if (now < wheelPausedUntil) return;
  const raw = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
  // deltaMode 1 — строки, 2 — страницы.
  const delta = raw * (e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? innerWidth : 1);
  if (!delta || renderer.stripBy?.(delta)) return;
  void reader.turnPage(delta > 0);
  wheelPausedUntil = now + WHEEL_PAUSE_MS;
}

export function onKey(e: KeyboardEvent): void {
  reader.session.input();
  const target = e.target as Element | null;
  if (e.key === 'Escape') {
    if (reader.dictionary.open) reader.dictionary.close();
    else if (reader.footnote.open) reader.footnote.close();
    else if (reader.popup) reader.closePopup(true);
    else if (reader.settingsOpen) reader.settingsOpen = false;
    else if (reader.panel) reader.panel = null;
    else if (reader.auto.active) reader.auto.stop();
    else if (reader.speech.active || reader.speech.error) reader.speech.close();
    else if (reader.barsShown) reader.barsShown = false;
    else if (reader.fullscreen) void reader.toggleFullscreen();
    else return;
    e.preventDefault();
    return;
  }
  if (target?.closest?.('input, select, textarea')) return;
  const combo = comboOf(e);
  if (!combo) return;
  // Пробел и Enter на кнопке нажимают кнопку.
  if ((combo === 'Space' || combo === 'Enter') && target?.closest?.('button')) return;
  const action = settings.keymap.get(combo);
  if (action && runAction(action, combo)) e.preventDefault();
}

/** Боковые кнопки мыши — назад и вперёд по переходам. */
export function onMouseUp(e: MouseEvent): void {
  reader.session.input();
  if (e.button === 3) reader.back();
  else if (e.button === 4) reader.forward();
  else return;
  e.preventDefault();
}

/**
 * Нажатие мыши вне настроек, оглавления и панели выделения закрывает их. Нажатие по странице,
 * которое их закрыло, страницу не листает.
 */
export function closeOverlays(target: Element | null, onPage: boolean): void {
  reader.session.input();
  let closed = false;
  if (reader.menu && !target?.closest?.('[role="menu"]')) {
    reader.menu = null;
    closed = true;
  }
  if (reader.dictionary.open && !target?.closest?.('.dictionary-card')) {
    reader.dictionary.close();
    closed = true;
  }
  if (reader.footnote.open && !target?.closest?.('.footnote-popup')) {
    reader.footnote.close();
    closed = true;
  }
  if (reader.popup && !target?.closest?.('.highlight-popup')) {
    reader.closePopup();
    closed = true;
  }
  if (reader.settingsOpen && !target?.closest?.('.settings-anchor')) {
    reader.settingsOpen = false;
    closed = true;
  }
  if (reader.panel && !target?.closest?.('.panel, .contents-toggle, .search-toggle')) {
    reader.panel = null;
    closed = true;
  }
  swallowClick = closed && onPage;
}

/** Щелчок по странице: действие зоны 3×3 (x, y — в координатах окна); при автопрокрутке — пауза или продолжение. */
function clickZone(x: number, y: number): void {
  if (reader.auto.active) {
    reader.auto.togglePause();
    return;
  }
  const rect = reader.view?.getBoundingClientRect();
  if (!rect || rect.width === 0 || rect.height === 0) return;
  const column = Math.min(2, Math.max(0, Math.floor(((x - rect.left) / rect.width) * 3)));
  const row = Math.min(2, Math.max(0, Math.floor(((y - rect.top) / rect.height) * 3)));
  runAction(settings.values.zones[row * 3 + column] ?? 'none');
}

/** Щелчок по полям вокруг текста (вне документа книги). */
export function onViewClick(e: MouseEvent): void {
  if (e.button !== 0 || e.target !== reader.view) return;
  if (!swallowed()) clickZone(e.clientX, e.clientY);
}

/** Обработчики для каждого загруженного документа книги (раздела или страницы PDF); index — его номер. */
export function attachDocument(doc: Document, index: number): void {
  doc.addEventListener('keydown', onKey);
  doc.addEventListener('wheel', onWheel, { passive: false });
  doc.addEventListener('mouseup', onMouseUp);
  // Правая кнопка тоже закрывает панели, но щелчка после неё не бывает — следующий щелчок листает.
  doc.addEventListener('pointerdown', (e) => closeOverlays(e.target as Element | null, e.button === 0));
  doc.addEventListener('contextmenu', (e) => onContextMenu(doc, index, e));
  // Выделение мышью закончено — панель действий над ним (выделение меняется до конца mouseup).
  doc.addEventListener('pointerup', (e) => {
    if (e.button === 0) setTimeout(() => reader.showSelection(doc));
  });
  doc.addEventListener('selectionchange', () => {
    if (reader.popup?.selection?.doc === doc && doc.getSelection()?.isCollapsed) reader.closePopup();
  });
  doc.addEventListener('click', (e) => {
    if (e.button !== 0 || swallowed()) return;
    // Ссылки foliate-js обрабатывает сам и отменяет действие по умолчанию.
    if (e.defaultPrevented) return;
    if (!doc.getSelection()?.isCollapsed) return;
    // Щелчок по выделению открывает его панель (событие show-annotation foliate-js).
    if (reader.hitsHighlight(doc, e)) return;
    if ((e.target as Element | null)?.closest?.('a, button, input, select, textarea, audio, video')) return;
    // Страницы PDF масштабируются: координаты документа — в координаты окна.
    const point = framePoint(doc, e.clientX, e.clientY);
    if (point) clickZone(point.x, point.y);
  });
}
