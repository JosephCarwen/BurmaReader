/** Команды панели инструментов и горячих клавиш. */
import { ask, open, save } from '@tauri-apps/plugin-dialog';
import { api, type BookRow } from './api';
import { errorText } from './errors';
import { t } from './i18n';
import { devices } from './state/devices.svelte';
import { importer } from './state/importer.svelte';
import { library } from './state/library.svelte';
import { ui, type ExportRequest } from './state/ui.svelte';

const hasSelection = () => library.selected.size > 0;

/** Книги для сохранения на диск: выделенные, а если их нет — весь текущий список. */
async function exportTargets(): Promise<ExportRequest> {
  if (hasSelection()) return { ids: await library.selectedInListOrder(), scope: 'selected' };
  return { ids: await library.listIds(), scope: 'list' };
}

export const actions = {
  add(): void {
    void importer.pickFiles();
  },
  addFolder(): void {
    void importer.pickFolder();
  },
  /** Одна выделенная книга — редактор книги, несколько — групповой редактор. */
  async edit(): Promise<void> {
    if (!hasSelection() || ui.editor) return;
    if (library.selected.size === 1) {
      const [id] = library.selected;
      ui.editor = { kind: 'single', id, index: library.currentId === id ? library.currentIndex : null };
    } else {
      ui.editor = { kind: 'bulk', ids: await library.selectedInListOrder() };
    }
  },
  /** Меню книги по правой кнопке: книга вне выделения становится единственной выделенной. */
  async bookMenu(e: MouseEvent, index: number, row: BookRow | undefined): Promise<void> {
    e.preventDefault();
    if (!row) return;
    const { clientX: x, clientY: y } = e;
    if (!library.selected.has(row.id)) await library.selectOnly(index);
    const ids = [...library.selected];
    if (ids.length === 0) return;
    ui.bookMenu = { x, y, ids, id: row.id, title: ids.length === 1 ? row.title : null };
  },
  /** Читать текущую книгу (или первую выделенную). */
  read(): void {
    const current = library.currentId;
    const id = current !== null && library.selected.has(current) ? current : library.selected.values().next().value;
    if (id !== undefined) actions.readBook(id);
  },
  /** Открыть книгу в читалке; format — конкретный формат книги. */
  readBook(id: number, format?: string): void {
    api.openReader(id, format ?? null).catch((err: unknown) => ui.notify(errorText(err)));
  },
  async remove(): Promise<void> {
    const ids = [...library.selected];
    if (ids.length === 0) return;
    const confirmed = await ask(t.remove.confirm(ids.length), {
      title: t.remove.title,
      kind: 'warning',
      okLabel: t.remove.ok,
      cancelLabel: t.remove.cancel,
    });
    if (!confirmed) return;
    try {
      const result = await api.deleteBooks(ids);
      library.clearSelection();
      ui.notify(result.trashFailed ? t.remove.trashFailed(result.trashFailed) : t.remove.done(result.deleted));
    } catch (err) {
      ui.notify(errorText(err));
    }
  },
  /** Объединяет выделенные книги в текущую (или первую по списку). */
  async merge(): Promise<void> {
    if (library.selected.size < 2) return;
    const ids = await library.selectedInListOrder();
    const current = library.currentId;
    const target = current !== null && library.selected.has(current) ? current : ids[0];
    const others = ids.filter((id) => id !== target);
    try {
      const book = await api.bookDetails(target);
      const confirmed = await ask(t.merge.confirm(others.length, book.title), {
        title: t.merge.title,
        kind: 'warning',
        okLabel: t.merge.ok,
        cancelLabel: t.merge.cancel,
      });
      if (!confirmed) return;
      const result = await api.mergeBooks(target, others);
      library.clearSelection();
      ui.notify(result.trashFailed ? t.remove.trashFailed(result.trashFailed) : t.merge.done(result.merged, result.formats));
    } catch (err) {
      ui.notify(errorText(err));
    }
  },
  /** Показать дубли: те же название и авторы (или только название). */
  findDuplicates(titleOnly = false): void {
    void library.search(titleOnly ? 'duplicate:title' : 'duplicate:true');
  },
  /** «Сохранить на диск»: окно с папкой и шаблоном имён файлов. */
  async exportBooks(): Promise<void> {
    if (ui.exportRequest || library.total === 0) return;
    const request = await exportTargets();
    if (request.ids.length > 0) ui.exportRequest = request;
  },
  /** Таблица CSV по выделенным книгам или по всему списку. */
  async exportCsv(): Promise<void> {
    if (library.total === 0) return;
    const { ids } = await exportTargets();
    if (ids.length === 0) return;
    const path = await save({
      title: t.exportBooks.csvTitle(ids.length),
      defaultPath: t.exportBooks.csvName,
      filters: [{ name: t.exportBooks.csvFilter, extensions: ['csv'] }],
    });
    if (!path) return;
    try {
      await api.exportCsv(ids, path, t.exportBooks.csvLabels);
    } catch (err) {
      ui.notify(errorText(err));
    }
  },
  /**
   * «На устройство»: одно устройство с открытой памятью — отправка сразу, иначе — меню
   * устройств (выбор, подсказка про телефон или «устройств нет»).
   */
  async sendToDevice(): Promise<void> {
    if (!hasSelection()) return;
    const ids = await library.selectedInListOrder();
    if (!devices.loaded) await devices.refresh();
    const device = devices.only;
    if (device) await devices.send(ids, device);
    else devices.openMenu();
  },
  /** Статистика чтения. */
  stats(): void {
    ui.statsOpen = true;
  },
  /** Перенос из резервной копии MoonReader: выбор файла, затем окно с тем, что перенесётся. */
  async moonImport(): Promise<void> {
    const path = await open({
      title: t.moon.pickTitle,
      multiple: false,
      directory: false,
      filters: [{ name: t.moon.filter, extensions: ['mrpro', 'mrstd'] }],
    });
    if (typeof path === 'string') ui.moonBackup = path;
  },
  settings(): void {
    ui.settingsOpen = true;
  },
};
