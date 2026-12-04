import { en } from './en';
import { formatNumber } from './format';
import { ru, type Strings } from './ru';

export type UiLanguage = 'ru' | 'en';
/** Языки интерфейса — названия на самих языках. */
export const UI_LANGUAGES: { code: UiLanguage; name: string }[] = [
  { code: 'ru', name: 'Русский' },
  { code: 'en', name: 'English' },
];
/** Язык — в localStorage: он общий у главного окна и окон читалки и читается синхронно до первых строк. */
const LANGUAGE_KEY = 'burma.lang';

function savedLanguage(): UiLanguage {
  try {
    return localStorage.getItem(LANGUAGE_KEY) === 'en' ? 'en' : 'ru';
  } catch {
    return 'ru';
  }
}

/** Язык интерфейса; по умолчанию русский. Меняется перезагрузкой окон (setUiLanguage). */
export const uiLanguage: UiLanguage = savedLanguage();

/** Строки текущего языка. */
export const t: Strings = uiLanguage === 'en' ? en : ru;
document.documentElement.lang = t.locale;

export function setUiLanguage(code: UiLanguage): void {
  localStorage.setItem(LANGUAGE_KEY, code);
}

// Форматтеры Intl дорого создавать, поэтому создаём их один раз (в таблице они вызываются на каждую ячейку).
const dateFormat = new Intl.DateTimeFormat(t.locale, { day: '2-digit', month: '2-digit', year: 'numeric' });
const sizeFormats = [0, 1].map((digits) => new Intl.NumberFormat(t.locale, { maximumFractionDigits: digits }));
const decimalFormat = new Intl.NumberFormat(t.locale, { maximumFractionDigits: 2 });
const languageNames = new Intl.DisplayNames([t.locale], { type: 'language' });
const languageCache = new Map<string, string>();

export const fmt = {
  number: (n: number) => formatNumber(t.locale, n),
  /** Дробное число: не больше двух знаков после запятой. */
  decimal: (n: number) => decimalFormat.format(n),
  date: (d: Date) => dateFormat.format(d),
  size(bytes: number): string {
    const units = t.units.bytes;
    let value = bytes;
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024;
      unit++;
    }
    const digits = unit === 0 || value >= 100 ? 0 : 1;
    return `${sizeFormats[digits].format(value)} ${units[unit]}`;
  },
  stars: (rating: number) => '★'.repeat(rating) + '☆'.repeat(5 - rating),
  /** Дата из секунд Unix. */
  unixDate: (seconds: number) => dateFormat.format(new Date(seconds * 1000)),
  /** «EPUB, FBZ» → «EPUB, FB2.ZIP». */
  formats: (codes: string) =>
    codes
      .split(', ')
      .filter(Boolean)
      .map((c) => t.formatLabels[c] ?? c)
      .join(', '),
  formatLabel: (code: string) => t.formatLabels[code] ?? code,
  /** Время чтения из мс: «< 1 мин», «12 мин», «1 ч 5 мин», «12 ч». */
  duration: (ms: number) => t.reader.duration(ms / 60_000),
  /** Код языка → название на языке интерфейса: «en» → «Английский». */
  language(code: string | null): string {
    if (!code) return '';
    let name = languageCache.get(code);
    if (name === undefined) {
      try {
        name = languageNames.of(code) ?? code;
      } catch {
        name = code;
      }
      name = name.charAt(0).toUpperCase() + name.slice(1);
      languageCache.set(code, name);
    }
    return name;
  },
  /** Дата издания как в книге: «2003», «05.2003» или полная дата. */
  published(value: string | null): string {
    if (!value) return '';
    const m = /^(\d{4})(?:-(\d{2})(?:-(\d{2}))?)?/.exec(value);
    if (!m) return value;
    if (m[3]) return dateFormat.format(new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3])));
    return m[2] ? `${m[2]}.${m[1]}` : m[1];
  },
};
