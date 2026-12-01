/** Проверка шаблона пути книги — папки библиотеки и имена при сохранении на диск (как library/paths.rs). */
import { t } from './i18n';

/**
 * Ошибка шаблона или null: части через «/», известные поля в фигурных скобках, {id} — если нужен.
 * Пока поля не загружены (fields пуст), имена полей не проверяются: их проверит ядро.
 */
export function checkTemplate(value: string, fields: readonly string[], requireId: boolean): string | null {
  const normalized = value.trim().replaceAll('\\', '/');
  if (normalized.split('/').some((s) => !s.trim())) return t.settings.templateEmptyPart;
  if (/[{}]/.test(normalized.replace(/\{[^{}]*\}/g, ''))) return t.settings.templateBraces;
  const names = [...normalized.matchAll(/\{([^{}]*)\}/g)].map((m) => m[1].trim());
  const unknown = fields.length > 0 ? names.find((f) => !fields.includes(f)) : undefined;
  if (unknown !== undefined) return t.settings.templateUnknown(unknown);
  if (requireId && !names.includes('id')) return t.settings.templateNeedsId;
  return null;
}
