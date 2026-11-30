export type ColumnKey = 'title' | 'authors' | 'series' | 'rating' | 'tags' | 'formats' | 'size' | 'added';

export interface ColumnDef {
  key: ColumnKey;
  /** Ширина по умолчанию, px. */
  width: number;
  align?: 'left' | 'right' | 'center';
}

export const MIN_COLUMN_WIDTH = 48;

export const COLUMNS: readonly ColumnDef[] = [
  { key: 'title', width: 260 },
  { key: 'authors', width: 170 },
  { key: 'series', width: 170 },
  { key: 'rating', width: 80, align: 'center' },
  { key: 'tags', width: 160 },
  { key: 'formats', width: 80 },
  { key: 'size', width: 72, align: 'right' },
  { key: 'added', width: 92, align: 'right' },
];
