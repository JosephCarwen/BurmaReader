import type { OnlineCandidate } from './api';

/** Поля, которые можно взять из найденной книги (обложка — отдельно). */
export const ONLINE_FIELDS = [
  'title',
  'authors',
  'series',
  'tags',
  'publisher',
  'published',
  'language',
  'isbn',
  'description',
] as const;

export type OnlineField = (typeof ONLINE_FIELDS)[number];

/** Какие поля брать: отметки окна поиска, запоминаются между книгами. */
export type OnlineChoice = Record<OnlineField | 'cover', boolean>;

/** Отмеченные значения найденной книги. */
export interface OnlineValues {
  title?: string;
  authors?: string[];
  series?: string;
  seriesIndex?: number | null;
  tags?: string[];
  publisher?: string;
  published?: string;
  language?: string;
  isbn?: string;
  description?: string;
}

const STORAGE_KEY = 'burma.online.fields';

/** Название и авторы в источнике часто в другой форме или на другом языке — по умолчанию не берутся. */
const DEFAULT_CHOICE: OnlineChoice = {
  title: false,
  authors: false,
  series: true,
  tags: true,
  publisher: true,
  published: true,
  language: true,
  isbn: true,
  description: true,
  cover: true,
};

export function loadChoice(): OnlineChoice {
  const choice = { ...DEFAULT_CHOICE };
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? 'null');
    if (saved && typeof saved === 'object') {
      for (const key of Object.keys(choice) as (keyof OnlineChoice)[]) {
        const value = (saved as Record<string, unknown>)[key];
        if (typeof value === 'boolean') choice[key] = value;
      }
    }
  } catch {
    // Испорченная запись — отметки по умолчанию.
  }
  return choice;
}

export function saveChoice(choice: OnlineChoice) {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(choice));
}

/** Есть ли у найденной книги значение поля. */
export function hasValue(c: OnlineCandidate, field: OnlineField): boolean {
  const value = c[field];
  return Array.isArray(value) ? value.length > 0 : value !== null && value !== '';
}

/** Отмеченные поля найденной книги, у которых есть значения. */
export function pickValues(c: OnlineCandidate, choice: OnlineChoice): OnlineValues {
  const values: OnlineValues = {};
  const take = (field: OnlineField) => choice[field] && hasValue(c, field);
  if (take('title')) values.title = c.title;
  if (take('authors')) values.authors = c.authors;
  if (take('series') && c.series) {
    values.series = c.series;
    values.seriesIndex = c.seriesIndex;
  }
  if (take('tags')) values.tags = c.tags;
  for (const field of ['publisher', 'published', 'language', 'isbn', 'description'] as const) {
    const value = c[field];
    if (take(field) && value) values[field] = value;
  }
  return values;
}

/** Теги книги и найденные: свои остаются, новые добавляются в конец без повторов. */
export function mergeTags(own: string, found: string[]): string {
  const tags = own
    .split(',')
    .map((tag) => tag.replace(/\s+/g, ' ').trim())
    .filter(Boolean);
  const seen = new Set(tags.map((tag) => tag.toLocaleLowerCase()));
  for (const tag of found) {
    const key = tag.toLocaleLowerCase();
    if (!seen.has(key)) {
      seen.add(key);
      tags.push(tag);
    }
  }
  return tags.join(', ');
}
