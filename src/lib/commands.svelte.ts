/**
 * Команды главного окна: палитра команд (Ctrl+K) и горячие клавиши. Клавиши — localStorage
 * `burma.keys` (только изменённые относительно умолчаний команды), формат сочетаний — lib/keys.ts.
 */
import { actions } from './actions';
import { api } from './api';
import { errorText } from './errors';
import { assignable, COMBO, comboOf } from './keys';
import { layout } from './state/layout.svelte';
import { library } from './state/library.svelte';
import { theme } from './state/theme.svelte';
import { ui } from './state/ui.svelte';

export const COMMAND_GROUPS = ['books', 'library', 'view'] as const;
export type CommandGroup = (typeof COMMAND_GROUPS)[number];

interface Command {
  group: CommandGroup;
  keys: string[];
  /** Можно ли выполнить сейчас (в палитре недоступные — серые). */
  enabled?: () => boolean;
  run: () => unknown;
}

const selected = () => library.selected.size > 0;
const notEmpty = () => library.total > 0;

function convert(format: 'EPUB' | 'FB2'): void {
  const ids = [...library.selected];
  if (ids.length) api.convertBooks(ids, format).catch((err: unknown) => ui.notify(errorText(err)));
}

const DEFINITIONS = {
  add: { group: 'books', keys: ['KeyA'], run: actions.add },
  addFolder: { group: 'books', keys: [], run: actions.addFolder },
  read: { group: 'books', keys: ['Enter', 'KeyV'], enabled: selected, run: actions.read },
  edit: { group: 'books', keys: ['KeyE'], enabled: selected, run: actions.edit },
  remove: { group: 'books', keys: ['Delete'], enabled: selected, run: actions.remove },
  merge: { group: 'books', keys: ['KeyM'], enabled: () => library.selected.size > 1, run: actions.merge },
  exportBooks: { group: 'books', keys: ['KeyS'], enabled: notEmpty, run: actions.exportBooks },
  exportCsv: { group: 'books', keys: [], enabled: notEmpty, run: actions.exportCsv },
  sendToDevice: { group: 'books', keys: ['KeyD'], enabled: selected, run: actions.sendToDevice },
  convertEpub: { group: 'books', keys: [], enabled: selected, run: () => convert('EPUB') },
  convertFb2: { group: 'books', keys: [], enabled: selected, run: () => convert('FB2') },
  selectAll: { group: 'books', keys: ['Ctrl+KeyA'], enabled: notEmpty, run: () => library.selectAll() },
  findDuplicates: { group: 'books', keys: [], run: () => actions.findDuplicates() },
  findDuplicatesTitle: { group: 'books', keys: [], run: () => actions.findDuplicates(true) },
  search: { group: 'library', keys: ['Ctrl+KeyF'], run: () => focusSearch() },
  clearSearch: { group: 'library', keys: [], enabled: () => library.query.trim() !== '', run: () => library.search('') },
  saveSearch: {
    group: 'library',
    keys: [],
    enabled: () => library.query.trim() !== '',
    run: () => (ui.searchDialog = { kind: 'saved', initial: { name: '', query: library.query.trim() }, previous: null }),
  },
  virtualLibrary: {
    group: 'library',
    keys: [],
    run: () => (ui.searchDialog = { kind: 'virtual', initial: { name: '', query: library.query.trim() }, previous: null }),
  },
  authors: { group: 'library', keys: [], run: () => (ui.catalog = { category: 'authors', item: null }) },
  series: { group: 'library', keys: [], run: () => (ui.catalog = { category: 'series', item: null }) },
  tags: { group: 'library', keys: [], run: () => (ui.catalog = { category: 'tags', item: null }) },
  publishers: { group: 'library', keys: [], run: () => (ui.catalog = { category: 'publishers', item: null }) },
  shelves: { group: 'library', keys: [], run: () => (ui.catalog = { category: 'shelves', item: null }) },
  customColumns: { group: 'library', keys: [], run: () => (ui.customColumnsOpen = true) },
  checkLibrary: { group: 'library', keys: [], run: () => (ui.checkOpen = true) },
  stats: { group: 'library', keys: [], run: actions.stats },
  moonImport: { group: 'library', keys: [], run: actions.moonImport },
  settings: { group: 'library', keys: ['Ctrl+KeyP'], run: actions.settings },
  shortcuts: { group: 'library', keys: [], run: () => (ui.shortcutsOpen = true) },
  palette: { group: 'view', keys: ['Ctrl+KeyK', 'Ctrl+Shift+KeyP'], run: () => (ui.paletteOpen = true) },
  toggleFilters: { group: 'view', keys: ['Alt+Shift+KeyF'], run: () => layout.toggleLeft() },
  toggleDetails: { group: 'view', keys: ['Alt+Shift+KeyD'], run: () => layout.toggleRight() },
  viewTable: { group: 'view', keys: [], enabled: () => layout.viewMode !== 'table', run: () => layout.setViewMode('table') },
  viewGrid: { group: 'view', keys: ['Alt+Shift+KeyG'], enabled: () => layout.viewMode !== 'grid', run: () => layout.setViewMode('grid') },
  toggleTheme: { group: 'view', keys: [], run: () => theme.toggle() },
} satisfies Record<string, Command>;

export type CommandId = keyof typeof DEFINITIONS;
export const COMMAND_IDS = Object.keys(DEFINITIONS) as CommandId[];
const COMMANDS: Record<CommandId, Command> = DEFINITIONS;

export type CommandKeys = Record<CommandId, string[]>;
const STORAGE_KEY = 'burma.keys';

function defaults(): CommandKeys {
  return Object.fromEntries(COMMAND_IDS.map((id) => [id, [...COMMANDS[id].keys]])) as CommandKeys;
}

/** Сохранённые клавиши поверх умолчаний; чужие команды и испорченные сочетания пропускаются. */
function load(): CommandKeys {
  const keys = defaults();
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') as Record<string, unknown>;
    for (const id of COMMAND_IDS) {
      const value = saved[id];
      if (Array.isArray(value)) keys[id] = value.filter((c): c is string => typeof c === 'string' && COMBO.test(c));
    }
  } catch {
    // Испорченная запись — клавиши по умолчанию.
  }
  return keys;
}

function focusSearch(): void {
  const input = document.querySelector<HTMLInputElement>('.searchbar input');
  input?.focus();
  input?.select();
}

class Shortcuts {
  keys = $state<CommandKeys>(load());

  #save(): void {
    const base = defaults();
    const changed = Object.fromEntries(
      COMMAND_IDS.filter((id) => this.keys[id].join(' ') !== base[id].join(' ')).map((id) => [id, this.keys[id]]),
    );
    localStorage.setItem(STORAGE_KEY, JSON.stringify(changed));
  }

  /** Команда сочетания. */
  find(combo: string): CommandId | null {
    return COMMAND_IDS.find((id) => this.keys[id].includes(combo)) ?? null;
  }

  /** Назначает сочетание команде; возвращает команду, у которой оно было (сочетание переходит). */
  assign(id: CommandId, combo: string): CommandId | null {
    if (!assignable(combo)) return null;
    const from = this.find(combo);
    if (from === id) return null;
    const keys = { ...this.keys };
    if (from) keys[from] = keys[from].filter((k) => k !== combo);
    keys[id] = [...keys[id], combo];
    this.keys = keys;
    this.#save();
    return from;
  }

  remove(id: CommandId, combo: string): void {
    this.keys = { ...this.keys, [id]: this.keys[id].filter((k) => k !== combo) };
    this.#save();
  }

  reset(): void {
    this.keys = defaults();
    localStorage.removeItem(STORAGE_KEY);
  }
}

export const shortcuts = new Shortcuts();

export function commandGroup(id: CommandId): CommandGroup {
  return COMMANDS[id].group;
}

export function commandEnabled(id: CommandId): boolean {
  return COMMANDS[id].enabled?.() ?? true;
}

export function runCommand(id: CommandId): void {
  if (!commandEnabled(id)) return;
  try {
    const result = COMMANDS[id].run() as unknown;
    if (result instanceof Promise) result.catch((err: unknown) => ui.notify(errorText(err)));
  } catch (err) {
    ui.notify(errorText(err));
  }
}

/** Клавиши без модификаторов (буквы, Enter, Delete) не перехватываются у полей ввода, кнопок и ссылок. */
const TYPING = 'input, textarea, select, [contenteditable="true"]';
const ACTIVATES = 'button, a[href], summary, [role="menuitem"], [role="option"], [role="tab"]';

/**
 * Горячие клавиши главного окна (обработчик окна). Не действуют, пока открыто модальное окно или
 * меню: их клавиши — их собственные. Ctrl+буква в поле ввода — тоже команда (Ctrl+K, Ctrl+F), кроме
 * правки текста (Ctrl+A, C, V, X, Z, Y).
 */
export function onWindowKey(e: KeyboardEvent): void {
  if (e.defaultPrevented || e.repeat || ui.paletteOpen) return;
  const target = e.target instanceof Element ? e.target : null;
  if (target?.closest('dialog, [role="menu"], [role="dialog"]') || document.querySelector('dialog[open]')) return;
  const combo = comboOf(e);
  if (!combo) return;
  const plain = !combo.includes('Ctrl+') && !combo.includes('Alt+');
  if (target?.closest(TYPING) && (plain || /^Ctrl\+(Shift\+)?Key[ACVXZY]$/.test(combo))) return;
  if (plain && target?.closest(ACTIVATES) && (e.key === 'Enter' || e.key === ' ')) return;
  const id = shortcuts.find(combo);
  if (!id) return;
  e.preventDefault();
  runCommand(id);
}
