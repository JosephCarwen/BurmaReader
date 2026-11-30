/** Обёртки над командами ядра на Rust. В обычном браузере (vite dev без Tauri) ничего не делают. */
import { invoke } from '@tauri-apps/api/core';

export type EffectiveTheme = 'light' | 'dark';

export const isTauri = '__TAURI_INTERNALS__' in window;

export interface StartupTimings {
  /** performance.timeOrigin — начало навигации, мс от эпохи Unix. */
  timeOrigin: number;
  /** Начало выполнения main.ts, мс от timeOrigin. */
  scriptStart: number;
  /** Интерфейс смонтирован, мс от timeOrigin. */
  mounted: number;
}

/** Интерфейс смонтирован: ядро применяет тему и показывает окно. */
export async function notifyReady(theme: EffectiveTheme, timings: StartupTimings): Promise<void> {
  if (!isTauri) return;
  try {
    const ms = await invoke<number>('frontend_ready', { theme, timings });
    console.info(`BurmaReader: окно готово через ${ms} мс после старта процесса`);
  } catch (err) {
    console.error('frontend_ready', err);
  }
}

export function syncNativeTheme(theme: EffectiveTheme): void {
  if (!isTauri) return;
  invoke('set_ui_theme', { theme }).catch((err) => console.error('set_ui_theme', err));
}
