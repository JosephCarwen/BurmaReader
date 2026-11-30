/** Команды панели инструментов и горячих клавиш. */
import { ask } from '@tauri-apps/plugin-dialog';
import { api } from './api';
import { errorText } from './errors';
import { t } from './i18n';
import { importer } from './state/importer.svelte';
import { library } from './state/library.svelte';
import { ui } from './state/ui.svelte';

const hasSelection = () => library.selected.size > 0;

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
  read(): void {
    if (hasSelection()) ui.notify(t.stub.read);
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
  settings(): void {
    ui.settingsOpen = true;
  },
};
