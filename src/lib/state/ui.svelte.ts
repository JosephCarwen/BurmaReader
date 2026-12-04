import type { CatalogKey, Device } from '../api';

const TOAST_MS = 2500;

/** Какой редактор метаданных открыт: одна книга (index — её строка в списке) или несколько. */
export type EditorRequest = { kind: 'single'; id: number; index: number | null } | { kind: 'bulk'; ids: number[] };

/** Окно сохранённого поиска или виртуальной библиотеки: initial.name пустое — новый. */
export interface SearchDialogRequest {
  kind: 'saved' | 'virtual';
  initial: { name: string; query: string };
  /** Прежнее имя (изменение существующего). */
  previous: string | null;
}

/** Окно «Новая полка»: книги, которые сразу положить на неё. */
export interface ShelfDialogRequest {
  books: number[];
}

/** Меню книги (правая кнопка в списке и в сетке). */
export interface BookMenuRequest {
  x: number;
  y: number;
  /** Выделенные книги. */
  ids: number[];
  /** Книга, по которой щёлкнули. */
  id: number;
  /** Её название, если выделена одна книга. */
  title: string | null;
}

/** Окно «Папка на устройстве»: устройство и хранилище. */
export interface DeviceFolderRequest {
  device: Device;
  storage: string;
}

/** Окно «Сохранить на диск»: выделенные книги или весь текущий список. */
export interface ExportRequest {
  ids: number[];
  scope: 'selected' | 'list';
}

class UiState {
  settingsOpen = $state(false);
  editor = $state<EditorRequest | null>(null);
  searchDialog = $state<SearchDialogRequest | null>(null);
  /** Окно справочника: категория и значение, выбранное при открытии. */
  catalog = $state<{ category: CatalogKey; item: string | null } | null>(null);
  /** Окно «Свои столбцы». */
  customColumnsOpen = $state(false);
  exportRequest = $state<ExportRequest | null>(null);
  /** Окно «Проверка библиотеки». */
  checkOpen = $state(false);
  /** Окно «Статистика чтения». */
  statsOpen = $state(false);
  /** Окно «Перенос из MoonReader»: путь резервной копии. */
  moonBackup = $state<string | null>(null);
  shelfDialog = $state<ShelfDialogRequest | null>(null);
  deviceFolder = $state<DeviceFolderRequest | null>(null);
  bookMenu = $state<BookMenuRequest | null>(null);
  /** Палитра команд (Ctrl+K). */
  paletteOpen = $state(false);
  /** Окно «Горячие клавиши». */
  shortcutsOpen = $state(false);
  toast = $state<string | null>(null);
  #toastTimer: ReturnType<typeof setTimeout> | undefined;

  notify(message: string, ms = TOAST_MS): void {
    this.toast = message;
    clearTimeout(this.#toastTimer);
    this.#toastTimer = setTimeout(() => (this.toast = null), ms);
  }
}

export const ui = new UiState();
