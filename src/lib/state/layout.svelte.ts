import type { ColumnKey } from '../columns';

export type ViewMode = 'table' | 'grid';

interface SavedLayout {
  leftVisible: boolean;
  rightVisible: boolean;
  leftWidth: number;
  rightWidth: number;
  viewMode: ViewMode;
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

const saved = load();

/** Состояние компоновки окна; сохраняется в localStorage. */
class LayoutState {
  leftVisible = $state(saved.leftVisible ?? true);
  rightVisible = $state(saved.rightVisible ?? true);
  leftWidth = $state(saved.leftWidth ?? 220);
  rightWidth = $state(saved.rightWidth ?? 280);
  viewMode = $state<ViewMode>(saved.viewMode ?? 'table');
  columnWidths = $state<Partial<Record<ColumnKey, number>>>(saved.columnWidths ?? {});

  save(): void {
    const data: SavedLayout = {
      leftVisible: this.leftVisible,
      rightVisible: this.rightVisible,
      leftWidth: this.leftWidth,
      rightWidth: this.rightWidth,
      viewMode: this.viewMode,
      columnWidths: $state.snapshot(this.columnWidths),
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
}

export const layout = new LayoutState();
