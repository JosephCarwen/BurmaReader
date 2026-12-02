import { getCurrentWebview } from '@tauri-apps/api/webview';
import { open } from '@tauri-apps/plugin-dialog';
import { api, events, type ImportFinished, type ImportProgress } from '../api';
import { errorText } from '../errors';
import { t } from '../i18n';
import { startUiMonitor } from '../perf';
import { ui } from './ui.svelte';

const BOOK_EXTENSIONS = ['epub', 'fb2', 'zip', 'fbz', 'pdf', 'mobi', 'azw3', 'azw', 'prc', 'cbz'];

class ImporterState {
  running = $state(false);
  progress = $state<ImportProgress | null>(null);
  /** Итог последнего импорта (для отчёта об ошибках). */
  last = $state<ImportFinished | null>(null);
  reportOpen = $state(false);
  /** Над окном перетаскивают файлы. */
  dragging = $state(false);
  #stopMonitor: (() => ReturnType<ReturnType<typeof startUiMonitor>>) | null = null;

  async init(): Promise<void> {
    await events.onImportProgress((p) => {
      this.#begin();
      this.progress = p;
    });
    await events.onImportFinished((f) => this.#finish(f));
    await getCurrentWebview().onDragDropEvent((event) => {
      const payload = event.payload;
      if (payload.type === 'enter' || payload.type === 'over') this.dragging = true;
      else if (payload.type === 'leave') this.dragging = false;
      else if (payload.type === 'drop') {
        this.dragging = false;
        void this.start(payload.paths);
      }
    });
  }

  async start(paths: string[]): Promise<void> {
    if (paths.length === 0) return;
    try {
      await api.importBooks(paths);
      this.#begin();
    } catch (err) {
      ui.notify(errorText(err));
    }
  }

  async pickFiles(): Promise<void> {
    const selected = await open({
      multiple: true,
      directory: false,
      filters: [{ name: t.import.filterName, extensions: BOOK_EXTENSIONS }],
    });
    if (selected) await this.start(Array.isArray(selected) ? selected : [selected]);
  }

  async pickFolder(): Promise<void> {
    const selected = await open({ multiple: true, directory: true });
    if (selected) await this.start(Array.isArray(selected) ? selected : [selected]);
  }

  cancel(): void {
    void api.cancelImport();
  }

  #begin(): void {
    if (this.running) return;
    this.running = true;
    this.last = null;
    this.#stopMonitor = startUiMonitor();
  }

  #finish(result: ImportFinished): void {
    this.running = false;
    this.progress = null;
    this.last = result;
    const stats = this.#stopMonitor?.();
    this.#stopMonitor = null;
    if (stats) {
      console.info('Отзывчивость интерфейса во время импорта', stats);
      void api.reportUiStats(stats);
    }
    ui.notify(result.watched && !result.cancelled ? t.import.watched(summary(result)) : summary(result));
  }
}

function summary(result: ImportFinished): string {
  const p = result.progress;
  if (result.cancelled) return t.import.cancelled;
  if (p.total === 0) return t.import.nothing;
  const parts = [t.import.added(p.added)];
  if (p.merged) parts.push(t.import.merged(p.merged));
  if (p.duplicates) parts.push(t.import.duplicates(p.duplicates));
  if (p.failed) parts.push(t.import.failed(p.failed));
  return parts.join(', ');
}

export const importer = new ImporterState();
