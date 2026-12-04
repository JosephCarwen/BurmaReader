/** Действия читалки: клавиши по умолчанию, зоны щелчка по странице, запись и названия сочетаний клавиш. */

export const ACTIONS = [
  'next',
  'prev',
  'left',
  'right',
  'nextChapter',
  'prevChapter',
  'back',
  'forward',
  'toc',
  'bookmarks',
  'bookmark',
  'highlights',
  'search',
  'searchNext',
  'searchPrev',
  'lookup',
  'autoScroll',
  'autoScrollFaster',
  'autoScrollSlower',
  'readAloud',
  'readAloudNext',
  'readAloudPrev',
  'bars',
  'settings',
  'fullscreen',
  'fontBigger',
  'fontSmaller',
  'fontReset',
  'start',
  'end',
] as const;
export type Action = (typeof ACTIONS)[number];
/** Действие зоны щелчка; none — щелчок ничего не делает. */
export type ZoneAction = Action | 'none';
export const ZONE_ACTIONS: readonly ZoneAction[] = ['none', ...ACTIONS];

/** Сочетания клавиш действий: «Ctrl+Alt+Shift+<KeyboardEvent.code>» (буквы — по месту на клавиатуре, в любой раскладке). */
export type KeyMap = Record<Action, string[]>;

export const DEFAULT_KEYS: KeyMap = {
  next: ['PageDown', 'Space', 'ArrowDown'],
  prev: ['PageUp', 'Shift+Space', 'ArrowUp'],
  left: ['ArrowLeft'],
  right: ['ArrowRight'],
  nextChapter: ['Ctrl+ArrowDown'],
  prevChapter: ['Ctrl+ArrowUp'],
  back: ['Alt+ArrowLeft'],
  forward: ['Alt+ArrowRight'],
  toc: ['Ctrl+KeyT'],
  bookmarks: ['Ctrl+KeyB'],
  bookmark: ['Ctrl+KeyD'],
  highlights: ['Ctrl+KeyH'],
  search: ['Ctrl+KeyF'],
  searchNext: ['F3'],
  searchPrev: ['Shift+F3'],
  lookup: ['Ctrl+KeyL'],
  autoScroll: ['Ctrl+Space'],
  autoScrollFaster: ['Equal', 'Shift+Equal', 'NumpadAdd'],
  autoScrollSlower: ['Minus', 'NumpadSubtract'],
  readAloud: ['Ctrl+Shift+KeyU', 'MediaPlayPause'],
  readAloudNext: ['MediaTrackNext'],
  readAloudPrev: ['MediaTrackPrevious'],
  bars: ['KeyM'],
  settings: [],
  fullscreen: ['F11'],
  fontBigger: ['Ctrl+Equal', 'Ctrl+Shift+Equal', 'Ctrl+NumpadAdd'],
  fontSmaller: ['Ctrl+Minus', 'Ctrl+NumpadSubtract'],
  fontReset: ['Ctrl+Digit0', 'Ctrl+Numpad0'],
  start: ['Ctrl+Home'],
  end: ['Ctrl+End'],
};

/** Зоны 3×3 по строкам: левая треть листает влево, правая — вправо, центр показывает панели. */
export const DEFAULT_ZONES: readonly ZoneAction[] = ['left', 'none', 'right', 'left', 'bars', 'right', 'left', 'none', 'right'];

export { COMBO, assignable, comboOf, keyLabel } from '../lib/keys';
