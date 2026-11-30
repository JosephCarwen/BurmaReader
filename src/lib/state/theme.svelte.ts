import { syncNativeTheme, type EffectiveTheme } from '../native';

export type ThemeChoice = 'light' | 'dark' | 'system';

const STORAGE_KEY = 'burma.theme';
const media = window.matchMedia('(prefers-color-scheme: dark)');

function readChoice(): ThemeChoice {
  const value = localStorage.getItem(STORAGE_KEY);
  return value === 'light' || value === 'dark' || value === 'system' ? value : 'system';
}

class ThemeState {
  choice = $state<ThemeChoice>(readChoice());
  #systemDark = $state(media.matches);
  effective: EffectiveTheme = $derived(this.choice === 'system' ? (this.#systemDark ? 'dark' : 'light') : this.choice);

  constructor() {
    media.addEventListener('change', (e) => {
      this.#systemDark = e.matches;
      this.#apply(true);
    });
  }

  /** Ставит тему на <html> до первой отрисовки. Окно ядро покрасит само в frontend_ready. */
  init(): void {
    this.#apply(false);
  }

  set(choice: ThemeChoice): void {
    this.choice = choice;
    localStorage.setItem(STORAGE_KEY, choice);
    this.#apply(true);
  }

  toggle(): void {
    this.set(this.effective === 'dark' ? 'light' : 'dark');
  }

  #apply(native: boolean): void {
    document.documentElement.dataset.theme = this.effective;
    if (native) syncNativeTheme(this.effective);
  }
}

export const theme = new ThemeState();
