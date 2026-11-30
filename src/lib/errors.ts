import { isApiError } from './api';
import { t } from './i18n';

/** Текст ошибки ядра для пользователя. */
export function errorText(error: unknown): string {
  if (isApiError(error)) return t.errors[error.code] ?? t.errors.other;
  return t.errors.other;
}
