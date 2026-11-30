import { formatNumber } from './format';
import { ru, type Strings } from './ru';

/** Строки текущего языка. Пока язык один — русский. */
export const t: Strings = ru;

// Форматтеры Intl дорого создавать, поэтому создаём их один раз (в таблице они вызываются на каждую ячейку).
const dateFormat = new Intl.DateTimeFormat(t.locale, { day: '2-digit', month: '2-digit', year: 'numeric' });
const sizeFormats = [0, 1].map((digits) => new Intl.NumberFormat(t.locale, { maximumFractionDigits: digits }));

export const fmt = {
  number: (n: number) => formatNumber(t.locale, n),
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
};
