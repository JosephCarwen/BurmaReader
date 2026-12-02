export type BuiltinColumnKey =
  | 'title'
  | 'authors'
  | 'series'
  | 'rating'
  | 'tags'
  | 'formats'
  | 'size'
  | 'added'
  | 'publisher'
  | 'published'
  | 'language'
  | 'status'
  | 'shelves';

/** Свой столбец: `#` и имя для поиска. */
export type CustomColumnKey = `#${string}`;

export type ColumnKey = BuiltinColumnKey | CustomColumnKey;

export const isCustomKey = (key: string): key is CustomColumnKey => key.startsWith('#');
export const customKey = (label: string): CustomColumnKey => `#${label}`;

export interface ColumnDef {
  key: BuiltinColumnKey;
  /** Ширина по умолчанию, px. */
  width: number;
  align?: 'left' | 'right' | 'center';
  /** Виден ли столбец по умолчанию. */
  visible: boolean;
}

/** Порядок списка книг. */
export interface ListSort {
  column: ColumnKey;
  descending: boolean;
}

export const MIN_COLUMN_WIDTH = 48;
export const MAX_COLUMN_WIDTH = 1200;

export const COLUMNS: readonly ColumnDef[] = [
  { key: 'title', width: 260, visible: true },
  { key: 'authors', width: 170, visible: true },
  { key: 'series', width: 170, visible: true },
  { key: 'rating', width: 92, align: 'center', visible: true },
  { key: 'tags', width: 160, visible: true },
  { key: 'formats', width: 92, visible: true },
  { key: 'size', width: 84, align: 'right', visible: true },
  { key: 'added', width: 104, align: 'right', visible: true },
  { key: 'publisher', width: 180, visible: false },
  { key: 'published', width: 92, align: 'right', visible: false },
  { key: 'language', width: 100, visible: false },
  { key: 'status', width: 104, visible: false },
  { key: 'shelves', width: 160, visible: false },
];

export const COLUMN_DEFS: ReadonlyMap<string, ColumnDef> = new Map(COLUMNS.map((c) => [c.key, c]));
