/** Действия читалки: клавиши по умолчанию, зоны щелчка по странице, запись и названия сочетаний клавиш. */
import { t } from '../lib/i18n';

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

/** Записанное сочетание: модификаторы в постоянном порядке и код клавиши. */
export const COMBO = /^(Ctrl\+)?(Alt\+)?(Shift\+)?[A-Z][A-Za-z0-9]*$/;
const MODIFIERS = /^(Control|Shift|Alt|Meta|OS)(Left|Right)?$/;
/** Клавиши, которые нельзя назначить: Esc закрывает и отменяет, Tab переводит фокус. */
const RESERVED = new Set(['Escape', 'Tab']);

/** Сочетание нажатой клавиши; null — нажат только модификатор (или клавиша без кода). */
export function comboOf(e: KeyboardEvent): string | null {
  if (!e.code || MODIFIERS.test(e.code)) return null;
  const parts: string[] = [];
  if (e.ctrlKey || e.metaKey) parts.push('Ctrl');
  if (e.altKey) parts.push('Alt');
  if (e.shiftKey) parts.push('Shift');
  parts.push(e.code);
  return parts.join('+');
}

/** Можно ли назначить сочетание действию. */
export function assignable(combo: string): boolean {
  return COMBO.test(combo) && !RESERVED.has(combo.split('+').pop() ?? '');
}

/** Название сочетания для людей: «Ctrl+T», «Alt+←», «Пробел». */
export function keyLabel(combo: string): string {
  const parts = combo.split('+');
  const code = parts.pop() ?? '';
  const name =
    t.reader.keyNames[code] ??
    code
      .replace(/^Key|^Digit/, '')
      .replace(/^Numpad(.+)$/, 'Num $1')
      .replace(/^Arrow/, '');
  return [...parts, name].join('+');
}
