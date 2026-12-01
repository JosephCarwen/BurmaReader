/** Настройки читалки: общие для всех книг, хранятся в localStorage (видны всем окнам читалки). */

export type ReaderTheme = 'light' | 'sepia' | 'dark';
export type ThemeChoice = ReaderTheme | 'auto';

/** Что показывать в нижней строке. */
export interface StatusItems {
  chapter: boolean;
  slider: boolean;
  position: boolean;
  chapterTime: boolean;
  bookTime: boolean;
  clock: boolean;
}

export const STATUS_ITEMS = ['chapter', 'slider', 'position', 'chapterTime', 'bookTime', 'clock'] as const;

export interface ReaderSettings {
  /** auto — как тема программы (светлая или тёмная). */
  theme: ThemeChoice;
  /** Пустая строка — шрифты книги. */
  font: string;
  /** Базовый размер шрифта, px. */
  fontSize: number;
  lineHeight: number;
  justify: boolean;
  hyphenate: boolean;
  /** Поля по бокам и между колонками, % ширины. */
  margin: number;
  /** Поля сверху и снизу, px. */
  marginY: number;
  /** Наибольшая ширина колонки текста, px. */
  maxWidth: number;
  /** 2 — две колонки, если окно достаточно широкое. */
  columns: 1 | 2;
  flow: 'paginated' | 'scrolled';
  /** Масштаб страниц PDF. */
  zoom: 'fit-page' | 'fit-width';
  status: StatusItems;
}

export const DEFAULTS: ReaderSettings = {
  theme: 'auto',
  font: '',
  fontSize: 19,
  lineHeight: 1.5,
  justify: true,
  hyphenate: true,
  margin: 6,
  marginY: 44,
  maxWidth: 760,
  columns: 2,
  flow: 'paginated',
  zoom: 'fit-page',
  status: { chapter: true, slider: true, position: true, chapterTime: true, bookTime: true, clock: false },
};

export const LIMITS = {
  fontSize: { min: 10, max: 48, step: 1 },
  lineHeight: { min: 1, max: 2.4, step: 0.1 },
  margin: { min: 0, max: 20, step: 1 },
  marginY: { min: 8, max: 120, step: 4 },
  maxWidth: { min: 400, max: 1600, step: 20 },
} as const;

/** Шрифты Windows с кириллицей; первый — шрифты из книги. */
export const FONTS = ['', 'Georgia', 'Cambria', 'Constantia', 'Palatino Linotype', 'Times New Roman', 'Segoe UI', 'Calibri', 'Verdana', 'Arial'];

export interface ThemeColors {
  background: string;
  text: string;
  link: string;
  dark: boolean;
}

export const THEMES: Record<ReaderTheme, ThemeColors> = {
  light: { background: '#ffffff', text: '#1f1f1f', link: '#2f6fd6', dark: false },
  sepia: { background: '#f4ecd8', text: '#4b3a2a', link: '#8a4f1c', dark: false },
  dark: { background: '#1b1c1f', text: '#d6d6d6', link: '#78adff', dark: true },
};

const STORAGE_KEY = 'burma.reader';
const APP_THEME_KEY = 'burma.theme';
const systemDark = window.matchMedia('(prefers-color-scheme: dark)');

const clamp = (value: unknown, { min, max }: { min: number; max: number }, fallback: number) =>
  typeof value === 'number' && Number.isFinite(value) ? Math.min(max, Math.max(min, value)) : fallback;

/** Сохранённые настройки, проверенные по пределам (старые или испорченные значения — по умолчанию). */
function load(): ReaderSettings {
  let saved: Partial<Record<keyof ReaderSettings, unknown>> = {};
  try {
    saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') ?? {};
  } catch {
    // испорченная запись — настройки по умолчанию
  }
  const pick = <T,>(value: unknown, allowed: readonly T[], fallback: T): T =>
    allowed.includes(value as T) ? (value as T) : fallback;
  return {
    theme: pick(saved.theme, ['auto', 'light', 'sepia', 'dark'] as const, DEFAULTS.theme),
    font: typeof saved.font === 'string' && saved.font.length < 100 ? saved.font : DEFAULTS.font,
    fontSize: clamp(saved.fontSize, LIMITS.fontSize, DEFAULTS.fontSize),
    lineHeight: clamp(saved.lineHeight, LIMITS.lineHeight, DEFAULTS.lineHeight),
    justify: typeof saved.justify === 'boolean' ? saved.justify : DEFAULTS.justify,
    hyphenate: typeof saved.hyphenate === 'boolean' ? saved.hyphenate : DEFAULTS.hyphenate,
    margin: clamp(saved.margin, LIMITS.margin, DEFAULTS.margin),
    marginY: clamp(saved.marginY, LIMITS.marginY, DEFAULTS.marginY),
    maxWidth: clamp(saved.maxWidth, LIMITS.maxWidth, DEFAULTS.maxWidth),
    columns: pick(saved.columns, [1, 2] as const, DEFAULTS.columns),
    flow: pick(saved.flow, ['paginated', 'scrolled'] as const, DEFAULTS.flow),
    zoom: pick(saved.zoom, ['fit-page', 'fit-width'] as const, DEFAULTS.zoom),
    status: loadStatus(saved.status),
  };
}

function loadStatus(value: unknown): StatusItems {
  const saved = (value && typeof value === 'object' ? value : {}) as Record<string, unknown>;
  const status = { ...DEFAULTS.status };
  for (const key of STATUS_ITEMS) if (typeof saved[key] === 'boolean') status[key] = saved[key];
  return status;
}

function appIsDark(): boolean {
  const choice = localStorage.getItem(APP_THEME_KEY);
  return choice === 'dark' || ((choice === null || choice === 'system') && systemDark.matches);
}

class SettingsState {
  values = $state<ReaderSettings>(load());
  #appDark = $state(appIsDark());
  /** Тема с учётом «как в программе». */
  theme: ReaderTheme = $derived(this.values.theme === 'auto' ? (this.#appDark ? 'dark' : 'light') : this.values.theme);
  colors: ThemeColors = $derived(THEMES[this.theme]);

  constructor() {
    systemDark.addEventListener('change', () => (this.#appDark = appIsDark()));
    // Настройки и тему программы меняют в других окнах.
    window.addEventListener('storage', (e) => {
      if (e.key === STORAGE_KEY) this.values = load();
      if (e.key === APP_THEME_KEY) this.#appDark = appIsDark();
    });
  }

  set(patch: Partial<ReaderSettings>): void {
    this.values = { ...this.values, ...patch };
    localStorage.setItem(STORAGE_KEY, JSON.stringify(this.values));
  }

  reset(): void {
    this.set({ ...DEFAULTS });
  }
}

export const settings = new SettingsState();

/** Тема окна: светлые или тёмные цвета интерфейса, своя палитра для сепии, фон книги. */
export function applyTheme(): void {
  const root = document.documentElement;
  root.dataset.theme = settings.colors.dark ? 'dark' : 'light';
  root.dataset.readerTheme = settings.theme;
  root.style.setProperty('--book-bg', settings.colors.background);
}

/** Настройки, от которых зависит вёрстка книги (нижняя строка и управление — нет). */
export function layoutKey(s: ReaderSettings): string {
  const { status: _status, ...layout } = s;
  return JSON.stringify(layout);
}

/**
 * CSS для страниц книги: [перед стилями книги, после них].
 * Размер, интервал и шрифт — с !important, иначе многие книги их не отдают.
 */
export function bookStyles(s: ReaderSettings, colors: ThemeColors): [string, string] {
  const before = `
@namespace epub "http://www.idpf.org/2007/ops";
html { color-scheme: ${colors.dark ? 'dark' : 'light'}; }
`;
  const font = s.font ? `"${s.font.replace(/["\\]/g, '')}"` : '';
  const after = `
@namespace epub "http://www.idpf.org/2007/ops";
html {
  color: ${colors.text} !important;
  background: ${colors.background} !important;
  font-size: ${s.fontSize}px !important;
}
body { background: none !important; }
${font ? `body, body *:not(code, pre, kbd, samp, tt, code *, pre *) { font-family: ${font} !important; }` : ''}
body, p, li, blockquote, dd, div { line-height: ${s.lineHeight} !important; }
p, li, blockquote, dd {
  text-align: ${s.justify ? 'justify' : 'start'};
  hyphens: ${s.hyphenate ? 'auto' : 'manual'};
  hanging-punctuation: allow-end last;
  widows: 2;
  orphans: 2;
}
[align="left"] { text-align: left; }
[align="right"] { text-align: right; }
[align="center"] { text-align: center; }
[align="justify"] { text-align: justify; }
pre { white-space: pre-wrap !important; }
a:any-link, a:any-link * { color: ${colors.link} !important; }
aside[epub|type~="endnote"], aside[epub|type~="footnote"], aside[epub|type~="note"], aside[epub|type~="rearnote"] {
  display: none;
}
${colors === THEMES.light ? '' : `body :not(a, a *, img, svg, svg *) { color: inherit !important; background-color: transparent !important; }`}
`;
  return [before, after];
}
