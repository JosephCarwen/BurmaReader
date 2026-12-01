import { COLUMN_DEFS, COLUMNS, MAX_COLUMN_WIDTH, MIN_COLUMN_WIDTH, isCustomKey, type ColumnKey } from '../columns';

export type ViewMode = 'table' | 'grid';

/** Столбец таблицы: порядок в массиве — порядок на экране. */
export interface ColumnState {
  key: ColumnKey;
  width: number;
  visible: boolean;
}

interface SavedLayout {
  leftVisible: boolean;
  rightVisible: boolean;
  leftWidth: number;
  rightWidth: number;
  viewMode: ViewMode;
  columns: ColumnState[];
  /** Формат этапа 2: только ширины. */
  columnWidths: Partial<Record<ColumnKey, number>>;
}

const STORAGE_KEY = 'burma.layout';

export const PANEL_LIMITS = {
  left: { min: 160, max: 480 },
  right: { min: 220, max: 560 },
} as const;

function load(): Partial<SavedLayout> {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    return raw ? (JSON.parse(raw) as Partial<SavedLayout>) : {};
  } catch {
    return {};
  }
}

const clampWidth = (w: number) => Math.min(MAX_COLUMN_WIDTH, Math.max(MIN_COLUMN_WIDTH, Math.round(w) || MIN_COLUMN_WIDTH));

function defaultColumns(): ColumnState[] {
  return COLUMNS.map((c) => ({ key: c.key, width: c.width, visible: c.visible }));
}

/**
 * Сохранённый порядок и видимость; новые столбцы добавляются в конец со своими настройками.
 * Свои столбцы (`#имя`) остаются как есть: какие из них есть в библиотеке, станет известно позже (syncCustom).
 */
function initialColumns(saved: Partial<SavedLayout>): ColumnState[] {
  const out: ColumnState[] = [];
  for (const s of saved.columns ?? []) {
    if ((COLUMN_DEFS.has(s.key) || isCustomKey(s.key)) && !out.some((o) => o.key === s.key)) {
      out.push({ key: s.key, width: clampWidth(s.width), visible: Boolean(s.visible) });
    }
  }
  for (const def of COLUMNS) {
    if (!out.some((o) => o.key === def.key)) {
      out.push({ key: def.key, width: clampWidth(saved.columnWidths?.[def.key] ?? def.width), visible: def.visible });
    }
  }
  if (!out.some((c) => c.visible)) out[0].visible = true;
  return out;
}

const saved = load();

/** Состояние компоновки окна; сохраняется в localStorage. */
class LayoutState {
  leftVisible = $state(saved.leftVisible ?? true);
  rightVisible = $state(saved.rightVisible ?? true);
  leftWidth = $state(saved.leftWidth ?? 220);
  rightWidth = $state(saved.rightWidth ?? 280);
  viewMode = $state<ViewMode>(saved.viewMode ?? 'table');
  columns = $state<ColumnState[]>(initialColumns(saved));

  save(): void {
    const data: Omit<SavedLayout, 'columnWidths'> = {
      leftVisible: this.leftVisible,
      rightVisible: this.rightVisible,
      leftWidth: this.leftWidth,
      rightWidth: this.rightWidth,
      viewMode: this.viewMode,
      columns: $state.snapshot(this.columns),
    };
    localStorage.setItem(STORAGE_KEY, JSON.stringify(data));
  }

  toggleLeft(): void {
    this.leftVisible = !this.leftVisible;
    this.save();
  }

  toggleRight(): void {
    this.rightVisible = !this.rightVisible;
    this.save();
  }

  setViewMode(mode: ViewMode): void {
    this.viewMode = mode;
    this.save();
  }

  setColumnWidth(key: ColumnKey, width: number): void {
    const column = this.columns.find((c) => c.key === key);
    if (column) column.width = clampWidth(width);
  }

  /** Показать или скрыть столбец (последний видимый скрыть нельзя). */
  toggleColumn(key: ColumnKey): void {
    const column = this.columns.find((c) => c.key === key);
    if (!column) return;
    if (column.visible && this.columns.filter((c) => c.visible).length === 1) return;
    column.visible = !column.visible;
    this.save();
  }

  /** Переносит столбец с места from (индекс среди видимых) перед видимым столбцом to (to = число видимых — в конец). */
  moveVisibleColumn(from: number, to: number): void {
    const visible = this.columns.filter((c) => c.visible);
    const moving = visible[from];
    if (!moving || to === from || to === from + 1) return;
    const target = visible[to] ?? null;
    const rest = this.columns.filter((c) => c !== moving);
    const at = target ? rest.indexOf(target) : rest.length;
    rest.splice(at, 0, moving);
    this.columns = rest;
    this.save();
  }

  /** Свои столбцы библиотеки: удалённые убираются, новые добавляются в конец скрытыми. */
  syncCustom(columns: { key: ColumnKey; width: number }[]): void {
    const keys = new Set(columns.map((c) => c.key));
    const next = this.columns.filter((c) => !isCustomKey(c.key) || keys.has(c.key));
    for (const c of columns) {
      if (!next.some((o) => o.key === c.key)) next.push({ key: c.key, width: clampWidth(c.width), visible: false });
    }
    if (next.length === this.columns.length && next.every((c, i) => c.key === this.columns[i].key)) return;
    if (!next.some((c) => c.visible)) next[0].visible = true;
    this.columns = next;
    this.save();
  }

  showColumn(key: ColumnKey): void {
    const column = this.columns.find((c) => c.key === key);
    if (!column || column.visible) return;
    column.visible = true;
    this.save();
  }

  /** Встроенные столбцы — как по умолчанию, свои — скрыты (в конце). */
  resetColumns(): void {
    const custom = this.columns.filter((c) => isCustomKey(c.key)).map((c) => ({ ...c, visible: false }));
    this.columns = [...defaultColumns(), ...custom];
    this.save();
  }
}

export const layout = new LayoutState();
