const TOAST_MS = 2500;

/** Какой редактор метаданных открыт: одна книга (index — её строка в списке) или несколько. */
export type EditorRequest = { kind: 'single'; id: number; index: number | null } | { kind: 'bulk'; ids: number[] };

class UiState {
  settingsOpen = $state(false);
  editor = $state<EditorRequest | null>(null);
  toast = $state<string | null>(null);
  #toastTimer: ReturnType<typeof setTimeout> | undefined;

  notify(message: string, ms = TOAST_MS): void {
    this.toast = message;
    clearTimeout(this.#toastTimer);
    this.#toastTimer = setTimeout(() => (this.toast = null), ms);
  }
}

export const ui = new UiState();
