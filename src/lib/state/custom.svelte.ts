/** Свои столбцы библиотеки (src-tauri/src/library/custom.rs): список, подписи, показ значений. */
import {
  api,
  type CatalogCategory,
  type CatalogKey,
  type ColumnKind,
  type CustomColumn,
  type CustomColumnDef,
  type CustomValue,
  type SortSpec,
} from '../api';
import { COLUMN_DEFS, customKey, isCustomKey, type ColumnKey, type CustomColumnKey, type ListSort } from '../columns';
import { fmt, t } from '../i18n';
import { layout } from './layout.svelte';

/** Ширина нового столбца по типу, px. */
const WIDTHS: Record<ColumnKind, number> = {
  text: 150,
  tags: 170,
  enum: 130,
  comments: 240,
  int: 90,
  float: 90,
  rating: 92,
  date: 104,
  bool: 70,
};

const ALIGN: Partial<Record<ColumnKind, 'right' | 'center'>> = {
  int: 'right',
  float: 'right',
  date: 'right',
  rating: 'center',
  bool: 'center',
};

/** Значение своего столбца как текст (таблица, подробности). */
export function formatCustom(kind: ColumnKind, value: unknown): string {
  if (value === undefined || value === null || value === '') return '';
  switch (kind) {
    case 'int':
      return fmt.number(Number(value));
    case 'float':
      return fmt.decimal(Number(value));
    case 'rating':
      return fmt.stars(Number(value));
    case 'date':
      return fmt.published(String(value));
    case 'bool':
      return Number(value) ? t.customColumns.yes : t.customColumns.no;
    case 'tags':
      return Array.isArray(value) ? value.join(', ') : String(value);
    case 'comments':
      return String(value).replace(/\s+/g, ' ');
    default:
      return String(value);
  }
}

const cleanText = (s: string) => s.replace(/\s+/g, ' ').trim();

/** Текст поля редактора для значения книги (у оценки — число звёзд, у «да/нет» — yes/no). */
export function customFieldText(column: CustomColumn, value: unknown): string {
  if (value === undefined || value === null) return column.kind === 'rating' ? '0' : '';
  if (column.kind === 'tags') return Array.isArray(value) ? value.join(', ') : String(value);
  if (column.kind === 'bool') return Number(value) ? 'yes' : 'no';
  return String(value);
}

/** Значение из поля редактора или текст ошибки. */
export function parseCustomField(column: CustomColumn, text: string): { value: CustomValue } | string {
  const v = text.trim();
  const invalid = t.editor.invalid.custom(column.name);
  switch (column.kind) {
    case 'tags':
      return { value: text.split(',').map(cleanText).filter(Boolean) };
    case 'int': {
      const n = Number(v);
      return !v ? { value: null } : Number.isSafeInteger(n) ? { value: n } : invalid;
    }
    case 'float': {
      const n = Number(v.replace(',', '.'));
      return !v ? { value: null } : Number.isFinite(n) ? { value: n } : invalid;
    }
    case 'rating':
      return { value: Number(v) || 0 };
    case 'bool':
      return { value: v === 'yes' ? true : v === 'no' ? false : null };
    case 'date':
      return !v ? { value: null } : /^\d{4}-\d{2}-\d{2}$/.test(v) ? { value: v } : invalid;
    case 'comments':
      return { value: v || null };
    default:
      return { value: cleanText(v) || null };
  }
}

class CustomColumnsState {
  list = $state.raw<CustomColumn[]>([]);
  #byLabel = $derived(new Map(this.list.map((c) => [c.label, c])));

  /** Свой столбец по ключу `#имя` (для встроенных — undefined). */
  column(key: string): CustomColumn | undefined {
    return isCustomKey(key) ? this.#byLabel.get(key.slice(1)) : undefined;
  }

  /** Заголовок столбца таблицы. */
  title(key: ColumnKey): string {
    if (!isCustomKey(key)) return t.columns[key];
    return this.column(key)?.name ?? key.slice(1);
  }

  align(key: ColumnKey): 'left' | 'right' | 'center' | undefined {
    if (!isCustomKey(key)) return COLUMN_DEFS.get(key)?.align;
    const kind = this.column(key)?.kind;
    return kind ? ALIGN[kind] : undefined;
  }

  /** Текст ячейки таблицы. */
  cell(values: Record<string, unknown> | undefined, key: CustomColumnKey): string {
    const value = values?.[key.slice(1)];
    const column = this.column(key);
    if (column) return formatCustom(column.kind, value);
    return value === undefined || value === null ? '' : String(value);
  }

  async load(): Promise<void> {
    try {
      this.list = await api.customColumns();
      layout.syncCustom(this.list.map((c) => ({ key: customKey(c.label), width: WIDTHS[c.kind] })));
    } catch (err) {
      console.error('custom columns', err);
    }
  }

  /** Новый столбец сразу виден в таблице. */
  async create(def: CustomColumnDef): Promise<CustomColumn> {
    const column = await api.createCustomColumn(def);
    await this.load();
    layout.showColumn(customKey(column.label));
    return column;
  }

  async update(id: number, name: string, values: string[]): Promise<void> {
    await api.updateCustomColumn(id, name, values);
    await this.load();
  }

  async remove(id: number): Promise<void> {
    await api.removeCustomColumn(id);
    await this.load();
  }
}

export const customColumns = new CustomColumnsState();

/** Сортировка для ядра: свой столбец — по id (удалённый — по названию). */
export function wireSort(sort: ListSort): SortSpec {
  if (!isCustomKey(sort.column)) return { column: sort.column, descending: sort.descending };
  const column = customColumns.column(sort.column);
  return { column: column ? { custom: column.id } : 'title', descending: sort.descending };
}

/** Справочник для ядра; null — своего столбца уже нет. */
export function catalogCategory(key: CatalogKey): CatalogCategory | null {
  if (!isCustomKey(key)) return key;
  const column = customColumns.column(key);
  return column ? { custom: column.id } : null;
}

/** Пример для подсказки строки поиска. */
export function searchExample(column: CustomColumn): string {
  const value = column.kind === 'enum' && column.values[0] ? `"=${column.values[0]}"` : t.customColumns.examples[column.kind];
  return `#${column.label}:${value}`;
}
