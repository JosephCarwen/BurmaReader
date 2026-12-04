/**
 * Сочетания клавиш — общие у читалки и главного окна: «Ctrl+Alt+Shift+<KeyboardEvent.code>»
 * (буквы — по месту на клавиатуре, работают в любой раскладке).
 */
import { t } from './i18n';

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
