<script lang="ts">
  import { ask } from '@tauri-apps/plugin-dialog';
  import BookmarkPlus from '@lucide/svelte/icons/bookmark-plus';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import LibraryBig from '@lucide/svelte/icons/library-big';
  import Search from '@lucide/svelte/icons/search';
  import X from '@lucide/svelte/icons/x';
  import { tick } from 'svelte';
  import { errorText } from '../errors';
  import { t } from '../i18n';
  import { library } from '../state/library.svelte';
  import { customColumns, searchExample } from '../state/custom.svelte';
  import { searches } from '../state/searches.svelte';
  import { ui } from '../state/ui.svelte';
  import ContextMenu, { type MenuEntry } from './ContextMenu.svelte';

  /** Поиск по мере ввода запускается, когда набор замер на этот срок; Enter — сразу. */
  const SEARCH_DELAY_MS = 120;

  let input: HTMLInputElement;
  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  let focused = $state(false);
  let dismissed = $state(false);
  let caret = $state(0);
  let active = $state(0);
  /** Пользователь листал подсказки стрелками: Enter вставляет подсказку, а не запускает поиск. */
  let navigated = $state(false);

  /** Слово под курсором. */
  const token = $derived(/(\S*)$/.exec(library.query.slice(0, caret))?.[1] ?? '');

  const hints = $derived.by(() => {
    const word = token.toLowerCase();
    if (word.includes(':')) return [];
    const custom = customColumns.list.map((c) => ({
      prefix: `#${c.label}:`,
      description: c.name,
      example: searchExample(c),
    }));
    return [...t.search.hints, ...custom].filter((h) => h.prefix.startsWith(word));
  });

  const open = $derived(focused && !dismissed && hints.length > 0);

  function searchNow() {
    clearTimeout(searchTimer);
    searchTimer = undefined;
    void library.applyQuery(library.query);
  }

  function searchSoon() {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(searchNow, SEARCH_DELAY_MS);
  }

  function syncCaret() {
    caret = input.selectionStart ?? library.query.length;
  }

  function oninput() {
    syncCaret();
    dismissed = false;
    navigated = false;
    active = 0;
    searchSoon();
  }

  async function insert(prefix: string) {
    const start = caret - token.length;
    library.query = library.query.slice(0, start) + prefix + library.query.slice(caret);
    const pos = start + prefix.length;
    caret = pos;
    active = 0;
    navigated = false;
    await tick();
    input.focus();
    input.setSelectionRange(pos, pos);
  }

  function onkeydown(e: KeyboardEvent) {
    if (open) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        const step = e.key === 'ArrowDown' ? 1 : -1;
        active = (active + step + hints.length) % hints.length;
        navigated = true;
        e.preventDefault();
        return;
      }
      if (e.key === 'Tab' || (e.key === 'Enter' && (navigated || token.length > 0))) {
        void insert(hints[active].prefix);
        e.preventDefault();
        return;
      }
    }
    if (e.key === 'Escape') {
      if (open) dismissed = true;
      else {
        library.query = '';
        searchNow();
      }
      e.preventDefault();
    } else if (e.key === 'Enter') {
      dismissed = true;
      searchNow();
    }
  }

  function clear() {
    library.query = '';
    searchNow();
    caret = 0;
    input.focus();
  }

  // --- Виртуальная библиотека ---

  let vlMenu = $state<{ x: number; y: number } | null>(null);

  function use(name: string | null) {
    searches.useVirtual(name).catch((err: unknown) => ui.notify(errorText(err)));
  }

  async function removeVirtual(name: string) {
    const confirmed = await ask(t.virtualLibrary.removeConfirm(name), { title: t.virtualLibrary.title, kind: 'warning' });
    if (confirmed) await searches.remove('virtual', name).catch((err: unknown) => ui.notify(errorText(err)));
  }

  const vlItems = $derived.by((): MenuEntry[] => {
    const current = searches.virtualLibraries.find((v) => v.name === library.virtualLibrary) ?? null;
    const query = library.query.trim();
    const items: MenuEntry[] = [
      { kind: 'title', label: t.virtualLibrary.title },
      { kind: 'radio', label: t.virtualLibrary.all, checked: current === null, action: () => use(null) },
      ...searches.virtualLibraries.map(
        (v): MenuEntry => ({ kind: 'radio', label: v.name, checked: v === current, action: () => use(v.name) }),
      ),
      { kind: 'separator' },
      {
        kind: 'action',
        label: t.virtualLibrary.createFromSearch,
        disabled: !query,
        action: () => (ui.searchDialog = { kind: 'virtual', initial: { name: '', query }, previous: null }),
      },
      {
        kind: 'action',
        label: t.virtualLibrary.create,
        action: () => (ui.searchDialog = { kind: 'virtual', initial: { name: '', query: '' }, previous: null }),
      },
    ];
    if (current) {
      items.push(
        {
          kind: 'action',
          label: t.virtualLibrary.edit(current.name),
          action: () => (ui.searchDialog = { kind: 'virtual', initial: { ...current }, previous: current.name }),
        },
        { kind: 'action', label: t.virtualLibrary.remove(current.name), action: () => void removeVirtual(current.name) },
      );
    }
    return items;
  });

  function openVlMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    vlMenu = { x: r.left, y: r.bottom + 4 };
  }

  function saveSearch() {
    const query = library.query.trim();
    if (query) ui.searchDialog = { kind: 'saved', initial: { name: '', query }, previous: null };
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
      e.preventDefault();
      input.focus();
      input.select();
    }
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

<div class="searchbar">
  <button
    class="vl"
    class:active={library.virtualLibrary !== null}
    title={t.virtualLibrary.hint}
    aria-haspopup="menu"
    aria-expanded={vlMenu !== null}
    onclick={openVlMenu}
  >
    <LibraryBig size={16} />
    <span class="vl-name">{library.virtualLibrary ?? t.virtualLibrary.all}</span>
    <ChevronDown size={14} />
  </button>
  <div class="field" class:open>
    <Search size={16} class="search-icon" />
    <input
      bind:this={input}
      bind:value={library.query}
      type="search"
      spellcheck="false"
      autocomplete="off"
      aria-label={t.search.label}
      aria-expanded={open}
      aria-controls="search-hints"
      aria-autocomplete="list"
      role="combobox"
      placeholder={t.search.placeholder}
      {oninput}
      {onkeydown}
      onclick={syncCaret}
      onkeyup={syncCaret}
      onfocus={() => {
        focused = true;
        dismissed = false;
        syncCaret();
      }}
      onblur={() => (focused = false)}
    />
    {#if library.query}
      <button class="icon-button" title={t.search.save} aria-label={t.search.save} onclick={saveSearch}>
        <BookmarkPlus size={15} />
      </button>
      <button class="icon-button clear" title={t.search.clear} aria-label={t.search.clear} onclick={clear}>
        <X size={14} />
      </button>
    {/if}

    {#if open}
      <div class="hints" id="search-hints" role="listbox" aria-label={t.search.hintsTitle}>
        <div class="hints-title">{t.search.hintsTitle}</div>
        {#each hints as hint, i (hint.prefix)}
          <div
            class="hint"
            class:active={i === active}
            role="option"
            aria-selected={i === active}
            tabindex="-1"
            onmousedown={(e) => {
              e.preventDefault();
              void insert(hint.prefix);
            }}
            onmousemove={() => (active = i)}
          >
            <code>{hint.prefix}</code>
            <span class="desc">{hint.description}</span>
            <span class="example">{hint.example}</span>
          </div>
        {/each}
        <div class="hints-footer">
          <div>{t.search.quotesHint}</div>
          <div>{t.search.keysHint}</div>
        </div>
      </div>
    {/if}
  </div>
</div>

{#if vlMenu}
  <ContextMenu x={vlMenu.x} y={vlMenu.y} items={vlItems} onclose={() => (vlMenu = null)} />
{/if}

<style>
  .searchbar {
    display: flex;
    gap: 6px;
    padding: 6px 8px 8px;
    background: var(--panel);
  }

  .vl {
    display: flex;
    flex: none;
    align-items: center;
    gap: 6px;
    max-width: 240px;
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--text-muted);
  }

  .vl:hover {
    background: var(--hover);
  }

  .vl.active {
    border-color: var(--accent);
    color: var(--text);
  }

  .vl-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .field {
    position: relative;
    flex: 1;
    display: flex;
    align-items: center;
    height: 30px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface);
  }

  .field:focus-within {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent);
  }

  .field :global(.search-icon) {
    flex: none;
    margin: 0 6px 0 9px;
    color: var(--text-muted);
  }

  input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: none;
    outline: none;
    background: transparent;
  }

  input::-webkit-search-cancel-button {
    display: none;
  }

  input::placeholder {
    color: var(--text-muted);
  }

  .clear {
    margin-right: 4px;
  }

  .hints {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    z-index: 20;
    width: min(560px, 100%);
    padding: 4px 0;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .hints-title {
    padding: 4px 12px 6px;
    font-size: 11px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .hint {
    display: grid;
    grid-template-columns: 72px 1fr auto;
    gap: 10px;
    align-items: baseline;
    padding: 5px 12px;
  }

  .hint.active {
    background: var(--selected);
    color: var(--selected-text);
  }

  code {
    font-family: Consolas, 'Cascadia Mono', monospace;
    font-weight: 600;
    color: var(--accent);
  }

  .hint.active code {
    color: inherit;
  }

  .example {
    font-family: Consolas, 'Cascadia Mono', monospace;
    font-size: 12px;
    color: var(--text-muted);
  }

  .hint.active .example {
    color: inherit;
    opacity: 0.8;
  }

  .hints-footer {
    margin-top: 4px;
    padding: 6px 12px 2px;
    border-top: 1px solid var(--border);
    font-size: 12px;
    color: var(--text-muted);
  }
</style>
