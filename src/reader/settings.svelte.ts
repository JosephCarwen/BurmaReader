/** Настройки читалки: общие для всех книг, хранятся в localStorage (видны всем окнам читалки). */
import { ACTIONS, assignable, DEFAULT_KEYS, DEFAULT_ZONES, ZONE_ACTIONS, type Action, type KeyMap, type ZoneAction } from './controls';
import { HIGHLIGHT_COLORS, HIGHLIGHT_STYLES, type HighlightColor, type HighlightStyle } from './highlights';

export type ReaderTheme = 'light' | 'sepia' | 'green' | 'dark' | 'black' | 'custom';
export type ThemeChoice = ReaderTheme | 'auto';
export const THEME_CHOICES: readonly ThemeChoice[] = ['auto', 'light', 'sepia', 'green', 'dark', 'black', 'custom'];

/** Цвета темы «Своя», #rrggbb. */
export interface CustomColors {
  background: string;
  text: string;
  link: string;
}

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

/** Анимация листания: нет, сдвиг, наплыв новой страницы поверх старой, растворение. */
export const TURN_ANIMATIONS = ['none', 'slide', 'cover', 'fade'] as const;
export type TurnAnimation = (typeof TURN_ANIMATIONS)[number];

export interface ReaderSettings {
  /** auto — как тема программы (светлая или тёмная). */
  theme: ThemeChoice;
  custom: CustomColors;
  /** Яркость страницы, %: меньше 100 — страница затемняется. */
  brightness: number;
  /** Пустая строка — шрифты книги. */
  font: string;
  /** Базовый размер шрифта, px. */
  fontSize: number;
  lineHeight: number;
  /** Толщина букв: 0 — как в шрифте, каждый шаг — обводка букв в WEIGHT_STEP em. */
  weight: number;
  /** Отступ первой строки абзаца, em; null — как в книге. */
  indent: number | null;
  /** Расстояние между абзацами, em; null — как в книге. */
  spacing: number | null;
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
  /** Анимация листания (клавиши, щелчок, колесо, автолистание). */
  animation: TurnAnimation;
  /** Длительность анимации листания, мс. */
  animationMs: number;
  /** linear — равномерно, ease — с замедлением к концу. */
  animationEase: 'linear' | 'ease';
  /** Ссылка на сноску: текст во всплывающем окне или переход к сноске. */
  footnotes: 'popup' | 'jump';
  /** Панели прячутся, пока читаешь, и появляются у края окна. */
  autoHideBars: boolean;
  /** Масштаб страниц PDF. */
  zoom: 'fit-page' | 'fit-width';
  status: StatusItems;
  /** Действия щелчка по зонам страницы 3×3, по строкам. */
  zones: ZoneAction[];
  keys: KeyMap;
  /** Колесо мыши листает страницы (в режиме страниц и у PDF). */
  wheel: boolean;
  wheelInvert: boolean;
  /** Автопрокрутка в режиме прокрутки, строк в минуту. */
  autoScrollLines: number;
  /** Автолистание (режим страниц, PDF, комиксы): секунд на страницу. */
  autoTurnSeconds: number;
  /** Чтение вслух: голос для языка книги (первичный тег языка → voiceURI голоса Windows). */
  ttsVoices: Record<string, string>;
  /** Скорость голоса, 1 — обычная. */
  ttsRate: number;
  /** Громкость голоса, %. */
  ttsVolume: number;
  /** Цвет и вид нового выделения: последние выбранные. */
  highlightColor: HighlightColor;
  highlightStyle: HighlightStyle;
}

export const DEFAULTS: ReaderSettings = {
  theme: 'auto',
  custom: { background: '#f6f1e7', text: '#262626', link: '#2f6fd6' },
  brightness: 100,
  font: '',
  fontSize: 19,
  lineHeight: 1.5,
  weight: 0,
  indent: null,
  spacing: null,
  justify: true,
  hyphenate: true,
  margin: 6,
  marginY: 44,
  maxWidth: 760,
  columns: 2,
  flow: 'paginated',
  animation: 'none',
  animationMs: 250,
  animationEase: 'ease',
  footnotes: 'popup',
  autoHideBars: false,
  zoom: 'fit-page',
  status: { chapter: true, slider: true, position: true, chapterTime: true, bookTime: true, clock: false },
  zones: [...DEFAULT_ZONES],
  keys: DEFAULT_KEYS,
  wheel: true,
  wheelInvert: false,
  autoScrollLines: 15,
  autoTurnSeconds: 30,
  ttsVoices: {},
  ttsRate: 1,
  ttsVolume: 100,
  highlightColor: 'yellow',
  highlightStyle: 'highlight',
};

export const LIMITS = {
  fontSize: { min: 10, max: 48, step: 1 },
  lineHeight: { min: 1, max: 2.4, step: 0.1 },
  weight: { min: 0, max: 4, step: 1 },
  margin: { min: 0, max: 20, step: 1 },
  marginY: { min: 8, max: 120, step: 4 },
  maxWidth: { min: 400, max: 1600, step: 20 },
  brightness: { min: 30, max: 100, step: 5 },
  animationMs: { min: 100, max: 600, step: 25 },
  autoScrollLines: { min: 2, max: 120, step: 1 },
  autoTurnSeconds: { min: 3, max: 300, step: 1 },
  ttsRate: { min: 0.5, max: 3, step: 0.1 },
  ttsVolume: { min: 10, max: 100, step: 5 },
} as const;

/** Отступы абзацев и расстояния между абзацами на выбор, em. */
export const INDENTS = [0, 0.5, 1, 1.5, 2, 3];
export const SPACINGS = [0, 0.25, 0.5, 0.75, 1, 1.5];
/** Обводка букв на шаг толщины, em (0,23 px при шрифте 19 px). */
const WEIGHT_STEP = 0.012;

/** Шрифты Windows с кириллицей — в начале списка; остальные шрифты системы — после них. */
export const FONTS = ['Georgia', 'Cambria', 'Constantia', 'Palatino Linotype', 'Times New Roman', 'Segoe UI', 'Calibri', 'Verdana', 'Arial'];

/** Вкладки настроек и их поля (кнопка «Сбросить» сбрасывает вкладку). */
export type SettingsTab = 'text' | 'page' | 'colors' | 'speech' | 'controls';
export const TAB_FIELDS: Record<SettingsTab, readonly (keyof ReaderSettings)[]> = {
  text: ['font', 'fontSize', 'lineHeight', 'weight', 'indent', 'spacing', 'justify', 'hyphenate'],
  page: ['margin', 'marginY', 'maxWidth', 'columns', 'flow', 'animation', 'animationMs', 'animationEase', 'autoHideBars', 'zoom', 'status'],
  colors: ['theme', 'custom', 'brightness'],
  speech: ['ttsVoices', 'ttsRate', 'ttsVolume'],
  controls: ['zones', 'keys', 'wheel', 'wheelInvert', 'footnotes'],
};

export interface ThemeColors {
  background: string;
  text: string;
  link: string;
  dark: boolean;
  /** Цвета книги остаются (светлая тема); в остальных темах текст — цвета темы. */
  bookColors: boolean;
}

export const THEMES: Record<Exclude<ReaderTheme, 'custom'>, ThemeColors> = {
  light: { background: '#ffffff', text: '#1f1f1f', link: '#2f6fd6', dark: false, bookColors: true },
  sepia: { background: '#f4ecd8', text: '#4b3a2a', link: '#8a4f1c', dark: false, bookColors: false },
  green: { background: '#d7e9d3', text: '#1e2d21', link: '#1f6b3a', dark: false, bookColors: false },
  dark: { background: '#1b1c1f', text: '#d6d6d6', link: '#78adff', dark: true, bookColors: false },
  black: { background: '#000000', text: '#b5b5b5', link: '#6fa4f5', dark: true, bookColors: false },
};

/** Относительная яркость цвета #rrggbb (WCAG 2). */
function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** Контраст двух цветов по WCAG 2: от 1 до 21. */
export function contrast(a: string, b: string): number {
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (light + 0.05) / (dark + 0.05);
}

/** Тема «Своя»: тёмная, если фон тёмный (интерфейс окна — в тёмных цветах). */
export function customTheme(colors: CustomColors): ThemeColors {
  return { ...colors, dark: luminance(colors.background) < 0.18, bookColors: false };
}

const STORAGE_KEY = 'burma.reader';
const APP_THEME_KEY = 'burma.theme';
const HEX = /^#[0-9a-f]{6}$/i;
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
  const bool = (value: unknown, fallback: boolean) => (typeof value === 'boolean' ? value : fallback);
  const optional = (value: unknown, allowed: readonly number[], fallback: number | null) =>
    value === null ? null : pick<number | null>(value, allowed, fallback);
  return {
    theme: pick(saved.theme, THEME_CHOICES, DEFAULTS.theme),
    custom: loadCustom(saved.custom),
    brightness: clamp(saved.brightness, LIMITS.brightness, DEFAULTS.brightness),
    font: typeof saved.font === 'string' && saved.font.length < 100 ? saved.font : DEFAULTS.font,
    fontSize: clamp(saved.fontSize, LIMITS.fontSize, DEFAULTS.fontSize),
    lineHeight: clamp(saved.lineHeight, LIMITS.lineHeight, DEFAULTS.lineHeight),
    weight: Math.round(clamp(saved.weight, LIMITS.weight, DEFAULTS.weight)),
    indent: optional(saved.indent, INDENTS, DEFAULTS.indent),
    spacing: optional(saved.spacing, SPACINGS, DEFAULTS.spacing),
    justify: bool(saved.justify, DEFAULTS.justify),
    hyphenate: bool(saved.hyphenate, DEFAULTS.hyphenate),
    margin: clamp(saved.margin, LIMITS.margin, DEFAULTS.margin),
    marginY: clamp(saved.marginY, LIMITS.marginY, DEFAULTS.marginY),
    maxWidth: clamp(saved.maxWidth, LIMITS.maxWidth, DEFAULTS.maxWidth),
    columns: pick(saved.columns, [1, 2] as const, DEFAULTS.columns),
    flow: pick(saved.flow, ['paginated', 'scrolled'] as const, DEFAULTS.flow),
    // Раньше анимация была галочкой (сдвиг страницы).
    animation: saved.animation === true ? 'slide' : pick(saved.animation, TURN_ANIMATIONS, DEFAULTS.animation),
    animationMs: Math.round(clamp(saved.animationMs, LIMITS.animationMs, DEFAULTS.animationMs)),
    animationEase: pick(saved.animationEase, ['linear', 'ease'] as const, DEFAULTS.animationEase),
    footnotes: pick(saved.footnotes, ['popup', 'jump'] as const, DEFAULTS.footnotes),
    autoHideBars: bool(saved.autoHideBars, DEFAULTS.autoHideBars),
    zoom: pick(saved.zoom, ['fit-page', 'fit-width'] as const, DEFAULTS.zoom),
    status: loadStatus(saved.status),
    zones: loadZones(saved.zones),
    keys: loadKeys(saved.keys),
    wheel: bool(saved.wheel, DEFAULTS.wheel),
    wheelInvert: bool(saved.wheelInvert, DEFAULTS.wheelInvert),
    autoScrollLines: Math.round(clamp(saved.autoScrollLines, LIMITS.autoScrollLines, DEFAULTS.autoScrollLines)),
    autoTurnSeconds: Math.round(clamp(saved.autoTurnSeconds, LIMITS.autoTurnSeconds, DEFAULTS.autoTurnSeconds)),
    ttsVoices: loadVoiceMap(saved.ttsVoices),
    ttsRate: Math.round(clamp(saved.ttsRate, LIMITS.ttsRate, DEFAULTS.ttsRate) * 10) / 10,
    ttsVolume: Math.round(clamp(saved.ttsVolume, LIMITS.ttsVolume, DEFAULTS.ttsVolume)),
    highlightColor: pick(saved.highlightColor, HIGHLIGHT_COLORS, DEFAULTS.highlightColor),
    highlightStyle: pick(saved.highlightStyle, HIGHLIGHT_STYLES, DEFAULTS.highlightStyle),
  };
}

function loadZones(value: unknown): ZoneAction[] {
  return Array.isArray(value) && value.length === 9 && value.every((v) => ZONE_ACTIONS.includes(v))
    ? (value as ZoneAction[])
    : [...DEFAULT_ZONES];
}

/**
 * Клавиши: сохранённые списки действий как есть (без повторов), у действий без сохранённого
 * списка (появившихся позже) — клавиши по умолчанию, если они не заняты.
 */
/** Голоса по языкам: первичный тег языка → voiceURI. */
function loadVoiceMap(value: unknown): Record<string, string> {
  const voices: Record<string, string> = {};
  if (value && typeof value === 'object') {
    for (const [lang, uri] of Object.entries(value)) {
      if (/^[a-z]{2,8}$/.test(lang) && typeof uri === 'string' && uri.length <= 300) voices[lang] = uri;
    }
  }
  return voices;
}

function loadKeys(value: unknown): KeyMap {
  const saved = (value && typeof value === 'object' ? value : {}) as Record<string, unknown>;
  const keys = {} as KeyMap;
  const used = new Set<string>();
  const take = (action: Action, list: readonly unknown[]) => {
    keys[action] = list.filter((k): k is string => typeof k === 'string' && assignable(k) && !used.has(k)).slice(0, 8);
    for (const k of keys[action]) used.add(k);
  };
  for (const action of ACTIONS) if (Array.isArray(saved[action])) take(action, saved[action] as unknown[]);
  for (const action of ACTIONS) if (!Array.isArray(saved[action])) take(action, DEFAULT_KEYS[action]);
  return keys;
}

function loadCustom(value: unknown): CustomColors {
  const saved = (value && typeof value === 'object' ? value : {}) as Record<string, unknown>;
  const color = (key: keyof CustomColors) => {
    const v = saved[key];
    return typeof v === 'string' && HEX.test(v) ? v.toLowerCase() : DEFAULTS.custom[key];
  };
  return { background: color('background'), text: color('text'), link: color('link') };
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
  colors: ThemeColors = $derived(this.theme === 'custom' ? customTheme(this.values.custom) : THEMES[this.theme]);
  /** Сочетание клавиш → действие. */
  keymap: Map<string, Action> = $derived(
    new Map(ACTIONS.flatMap((action) => this.values.keys[action].map((combo) => [combo, action] as const))),
  );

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

  /** Назначает сочетание действию; у другого действия оно снимается. Возвращает это действие. */
  assignKey(action: Action, combo: string): Action | null {
    const previous = ACTIONS.find((a) => a !== action && this.values.keys[a].includes(combo)) ?? null;
    const keys = {} as KeyMap;
    for (const a of ACTIONS) keys[a] = this.values.keys[a].filter((k) => k !== combo);
    keys[action].push(combo);
    this.set({ keys });
    return previous;
  }

  removeKey(action: Action, combo: string): void {
    this.set({ keys: { ...this.values.keys, [action]: this.values.keys[action].filter((k) => k !== combo) } });
  }

  /** Сбрасывает поля (по умолчанию — все). */
  reset(fields: readonly (keyof ReaderSettings)[] = Object.keys(DEFAULTS) as (keyof ReaderSettings)[]): void {
    const patch: Record<string, unknown> = {};
    for (const field of fields) patch[field] = structuredClone(DEFAULTS[field]);
    this.set(patch as Partial<ReaderSettings>);
  }
}

export const settings = new SettingsState();

/** Тема окна: светлые или тёмные цвета интерфейса, своя палитра у сепии и других тем, фон книги. */
export function applyTheme(): void {
  const root = document.documentElement;
  root.dataset.theme = settings.colors.dark ? 'dark' : 'light';
  root.dataset.readerTheme = settings.theme;
  root.style.setProperty('--book-bg', settings.colors.background);
}

/** Поля, от которых зависят стили и вёрстка книги (остальные меняются без перевёрстки). */
const STYLE_FIELDS = [
  'font',
  'fontSize',
  'lineHeight',
  'weight',
  'indent',
  'spacing',
  'justify',
  'hyphenate',
  'margin',
  'marginY',
  'maxWidth',
  'columns',
  'flow',
  'zoom',
] as const satisfies readonly (keyof ReaderSettings)[];

export function styleKey(s: ReaderSettings, colors: ThemeColors): string {
  return JSON.stringify([STYLE_FIELDS.map((field) => s[field]), colors]);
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
${s.weight > 0 ? `body { -webkit-text-stroke: ${(s.weight * WEIGHT_STEP).toFixed(3)}em currentColor; }` : ''}
body, p, li, blockquote, dd, div { line-height: ${s.lineHeight} !important; }
p, li, blockquote, dd {
  text-align: ${s.justify ? 'justify' : 'start'};
  hyphens: ${s.hyphenate ? 'auto' : 'manual'};
  hanging-punctuation: allow-end last;
  widows: 2;
  orphans: 2;
}
${s.indent !== null ? `p { text-indent: ${s.indent}em !important; }` : ''}
${s.spacing !== null ? `p { margin-block: 0 ${s.spacing}em !important; }` : ''}
[align="left"] { text-align: left; }
[align="right"] { text-align: right; }
[align="center"] { text-align: center; }
[align="justify"] { text-align: justify; }
pre { white-space: pre-wrap !important; }
::highlight(burma-search) { background-color: rgb(255 150 50 / 0.4); }
::highlight(burma-search-current) { background-color: rgb(255 150 50 / 0.9); color: #000; }
::highlight(burma-tts) { background-color: rgb(90 150 255 / 0.3); }
a:any-link, a:any-link * { color: ${colors.link} !important; }
aside[epub|type~="endnote"], aside[epub|type~="footnote"], aside[epub|type~="note"], aside[epub|type~="rearnote"] {
  display: none;
}
${colors.bookColors ? '' : `body :not(a, a *, img, svg, svg *) { color: inherit !important; background-color: transparent !important; }`}
`;
  return [before, after];
}
