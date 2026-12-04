/** Обновление программы: найдено фоновой проверкой ядра или «Проверить сейчас» (src-tauri/src/update.rs). */
import { api, events, type UpdateInfo } from '../api';
import { errorText } from '../errors';
import { ui } from './ui.svelte';

class AppUpdate {
  info = $state<UpdateInfo | null>(null);
  /** Идёт загрузка: доля 0–1 (null — размер неизвестен). */
  installing = $state(false);
  progress = $state<number | null>(null);

  constructor() {
    void events.onUpdateAvailable((info) => (this.info = info));
    void events.onUpdateProgress((p) => (this.progress = p.total ? p.received / p.total : null));
    void api
      .updateStatus()
      .then((info) => (this.info ??= info))
      .catch(() => {});
  }

  /** Скачивает и запускает установщик; программа закроется сама. */
  async install(): Promise<void> {
    if (!this.info || this.installing) return;
    this.installing = true;
    this.progress = null;
    try {
      await api.installUpdate();
    } catch (err) {
      ui.notify(errorText(err));
      this.installing = false;
    }
  }
}

export const appUpdate = new AppUpdate();
