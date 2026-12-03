/**
 * Устройства для отправки книг (src-tauri/src/device). Список берётся по первой надобности (меню
 * «На устройство»), не при запуске; дальше обновляется сам при подключении и отключении и при
 * каждом открытии меню (телефон открывает память только после разблокировки, а об этом Windows
 * не сообщает).
 */
import { api, events, type Device } from '../api';
import { errorText } from '../errors';
import { t } from '../i18n';
import { ui } from './ui.svelte';

/** Название устройства для меню и сообщений. */
export function deviceLabel(device: Device): string {
  const name = device.name || t.devices.drive;
  return device.drive ? `${name} (${device.drive})` : name;
}

class DevicesState {
  list = $state.raw<Device[]>([]);
  /** Список уже приходил. */
  loaded = $state(false);
  loading = $state(false);
  /** Просьба открыть меню устройств на панели (растёт с каждой просьбой). */
  menuRequest = $state(0);
  #listening: Promise<unknown> | null = null;
  #seq = 0;

  async refresh(): Promise<void> {
    this.#listening ??= events.onDevicesChanged(() => void this.refresh());
    const seq = ++this.#seq;
    this.loading = true;
    try {
      const list = await api.devices();
      if (seq === this.#seq) {
        this.list = list;
        this.loaded = true;
      }
    } catch (err) {
      if (seq === this.#seq) ui.notify(errorText(err));
    } finally {
      if (seq === this.#seq) this.loading = false;
    }
  }

  /** Устройство, куда отправлять без вопросов: единственное, и память открыта. */
  get only(): Device | null {
    const [device] = this.list;
    return this.list.length === 1 && device.storages.length > 0 ? device : null;
  }

  openMenu(): void {
    this.menuRequest++;
  }

  /** Запоминает хранилище и папку устройства (так их покажет меню до следующего обновления). */
  remember(device: Device, storage: string, folder: string): void {
    this.list = this.list.map((d) => (d.id === device.id ? { ...d, storage, folder } : d));
  }

  async send(ids: number[], device: Device, storage = device.storage, folder = device.folder): Promise<void> {
    if (ids.length === 0) return;
    try {
      // Дальше — фоновое задание: ход в строке состояния, итог — сообщением.
      await api.sendToDevice(ids, device.id, storage, folder);
      this.remember(device, storage, folder);
    } catch (err) {
      ui.notify(errorText(err));
    }
  }
}

export const devices = new DevicesState();
