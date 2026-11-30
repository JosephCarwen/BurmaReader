import { COLUMN_DEFS, COLUMNS, MAX_COLUMN_WIDTH, MIN_COLUMN_WIDTH, type ColumnKey } from '../columns';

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

/** Сохранённый порядок и видимость; новые столбцы добавляются в конец со своими настройками. */
function initialColumns(saved: Partial<SavedLayout>): ColumnState[] {
  const out: ColumnState[] = [];
  for (const s of saved.columns ?? []) {
    if (COLUMN_DEFS.has(s.key) && !out.some((o) => o.key === s.key)) {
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

  resetColumns(): void {
    this.columns = defaultColumns();
    this.save();
  }
}

export const layout = new LayoutState();
