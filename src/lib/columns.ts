export type ColumnKey =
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
  | 'language';

export interface ColumnDef {
  key: ColumnKey;
  /** Ширина по умолчанию, px. */
  width: number;
  align?: 'left' | 'right' | 'center';
  /** Виден ли столбец по умолчанию. */
  visible: boolean;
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
];

export const COLUMN_DEFS: ReadonlyMap<ColumnKey, ColumnDef> = new Map(COLUMNS.map((c) => [c.key, c]));
