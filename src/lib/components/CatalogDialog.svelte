<script lang="ts">
  import Search from '@lucide/svelte/icons/search';
  import X from '@lucide/svelte/icons/x';
  import { ask } from '@tauri-apps/plugin-dialog';
  import { onMount, tick } from 'svelte';
  import { api, type CatalogCategory, type CatalogItem, type CatalogKey } from '../api';
  import { isCustomKey } from '../columns';
  import { errorText } from '../errors';
  import { fmt, t } from '../i18n';
  import { catalogCategory, customColumns } from '../state/custom.svelte';
  import { jobs, summary } from '../state/jobs.svelte';
  import { ui } from '../state/ui.svelte';
  import { fold } from '../text';

  /** Справочник (авторы, серии, теги, издатели, свой столбец); item — значение, выбранное при открытии. */
  let { category, item: initial }: { category: CatalogKey; item: string | null } = $props();

  const ROW = 26;
  const OVERSCAN = 6;

  let dialog: HTMLDialogElement;
  let list: HTMLDivElement;
  let findInput: HTMLInputElement;
  let nameInput: HTMLInputElement | undefined = $state();
  let items = $state.raw<CatalogItem[]>([]);
  let find = $state('');
  // svelte-ignore state_referenced_locally (начальный выбор — один раз)
  let selected = $state<string | null>(initial);
  // svelte-ignore state_referenced_locally
  let name = $state(initial ?? '');
  let sortKey = $state('');
  let busy = $state(false);
  let message = $state<string | null>(null);
  let error = $state<string | null>(null);
  let scrollTop = $state(0);
  let height = $state(360);

  // svelte-ignore state_referenced_locally
  const authors = category === 'authors';
  // svelte-ignore state_referenced_locally
  const shelves = category === 'shelves';
  const title = $derived(
    isCustomKey(category) ? (customColumns.column(category)?.name ?? category.slice(1)) : t.filters[category],
  );

  /** Справочник для ядра (свой столбец могли удалить). */
  function target(): CatalogCategory {
    const resolved = catalogCategory(category);
    if (!resolved) throw new Error(t.errors.not_found);
    return resolved;
  }
  const needle = $derived(fold(find));
  const shown = $derived(needle ? items.filter((i) => fold(i.name).includes(needle)) : items);
  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW) - OVERSCAN));
  const last = $derived(Math.min(shown.length, Math.ceil((scrollTop + height) / ROW) + OVERSCAN));
  const current = $derived(items.find((i) => i.name === selected) ?? null);

  async function load() {
    items = await api.catalogItems(target());
  }

  onMount(async () => {
    dialog.showModal();
    try {
      await load();
    } catch (err) {
      error = errorText(err);
    }
    if (selected) await select(selected, true);
    else findInput.focus();
  });

  async function select(value: string, scroll = false) {
    selected = value;
    name = value;
    sortKey = items.find((i) => i.name === value)?.sort ?? '';
    error = null;
    if (!scroll) return;
    await tick();
    const index = shown.findIndex((i) => i.name === value);
    if (index >= 0) list.scrollTop = Math.max(0, index * ROW - height / 2);
    nameInput?.focus();
    nameInput?.select();
  }

  /** Совпадает ли имя с существующим: авторы — точно, остальные — без учёта регистра, как в базе. */
  function same(a: string, b: string) {
    return authors ? a === b : fold(a) === fold(b);
  }

  async function run(start: Promise<number>, next: string | null, done: string | null = null) {
    busy = true;
    error = null;
    message = null;
    try {
      const job = await jobs.wait(await start);
      if (job.state === 'failed') {
        error = errorText(job.error);
        return;
      }
      message = done ?? summary(job);
      await load();
      if (next) await select(next, true);
      else {
        selected = null;
        name = '';
      }
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function rename() {
    if (!current || busy) return;
    const to = name.replace(/\s+/g, ' ').trim();
    if (!to || to === current.name) return;
    const existing = items.find((i) => i.name !== current.name && same(i.name, to));
    if (existing) {
      const confirmed = await ask(t.catalog.mergeConfirm(current.name, existing.name), {
        title: t.catalog.mergeTitle,
        kind: 'warning',
      });
      if (!confirmed) return;
    }
    await run(api.renameCatalogItem(target(), current.name, to), existing?.name ?? to);
  }

  async function remove() {
    if (!current || busy || authors) return;
    const name = current.name;
    const confirmed = await ask(shelves ? t.shelves.removeConfirm(name, current.count) : t.catalog.removeConfirm(name, current.count), {
      title: shelves ? t.shelves.removeTitle : t.catalog.removeTitle,
      kind: 'warning',
    });
    if (confirmed) await run(api.removeCatalogItem(target(), name), null, shelves ? t.shelves.removed(name) : null);
  }

  async function saveSort() {
    if (!current || busy) return;
    const value = sortKey.trim();
    if (!value || value === current.sort) return;
    busy = true;
    error = null;
    message = null;
    try {
      await api.setAuthorSort(current.name, value);
      message = t.catalog.sortSaved;
      await load();
      await select(current.name);
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dialog} class="modal" onclose={() => (ui.catalog = null)} aria-labelledby="catalog-title">
  <form
    method="dialog"
    onsubmit={(e) => {
      e.preventDefault();
      void rename();
    }}
  >
    <header>
      <h2 id="catalog-title">{title}</h2>
      <button type="button" class="icon-button" aria-label={t.catalog.close} title={t.catalog.close} onclick={() => dialog.close()}>
        <X size={16} />
      </button>
    </header>

    <div class="body">
      <div class="find">
        <Search size={14} class="find-icon" />
        <input
          type="search"
          bind:this={findInput}
          bind:value={find}
          placeholder={t.catalog.find}
          aria-label={t.catalog.find}
          spellcheck="false"
          oninput={() => {
            list.scrollTop = 0;
            scrollTop = 0;
          }}
        />
      </div>
      <div class="head row-grid" class:authors>
        <span>{t.catalog.name}</span>
        {#if authors}<span>{t.catalog.sort}</span>{/if}
        <span class="count">{t.catalog.books}</span>
      </div>
      <div
        class="list"
        bind:this={list}
        bind:clientHeight={height}
        onscroll={() => (scrollTop = list.scrollTop)}
        role="listbox"
        aria-label={title}
      >
        <div class="canvas" style:height="{shown.length * ROW}px">
          {#each shown.slice(first, last) as item, i (item.name)}
            <button
              type="button"
              class="row row-grid"
              class:authors
              class:selected={item.name === selected}
              style:transform="translateY({(first + i) * ROW}px)"
              role="option"
              aria-selected={item.name === selected}
              onclick={() => void select(item.name)}
            >
              <span class="name">{item.name}</span>
              {#if authors}<span class="sort">{item.sort}</span>{/if}
              <span class="count">{fmt.number(item.count)}</span>
            </button>
          {/each}
        </div>
        {#if items.length > 0 && shown.length === 0}
          <p class="empty">{t.catalog.empty}</p>
        {/if}
      </div>

      <div class="edit">
        {#if current}
          <label for="catalog-name">{t.catalog.name}</label>
          <div class="line">
            <input id="catalog-name" class="field" bind:this={nameInput} bind:value={name} spellcheck="false" />
            <button type="submit" class="button" disabled={busy || !name.trim() || name.trim() === current.name}>
              {t.catalog.apply}
            </button>
          </div>
          {#if authors}
            <label for="catalog-sort">{t.catalog.sort}</label>
            <div class="line">
              <input id="catalog-sort" class="field" bind:value={sortKey} spellcheck="false" />
              <button
                type="button"
                class="button"
                disabled={busy || !sortKey.trim() || sortKey.trim() === current.sort}
                onclick={saveSort}
              >
                {t.catalog.applySort}
              </button>
            </div>
          {/if}
          <p class="hint">{authors ? t.catalog.authorsHint : shelves ? t.shelves.hint : t.catalog.hint}</p>
        {:else}
          <p class="hint">{t.catalog.selectHint}</p>
        {/if}
      </div>
    </div>

    {#if error}
      <p class="status error" role="alert">{error}</p>
    {:else if message}
      <p class="status" role="status">{message}</p>
    {/if}

    <footer>
      <div>
        {#if current && !authors}
          <button type="button" class="button" disabled={busy} onclick={remove}>
            {shelves ? t.shelves.removeTitle : t.catalog.removeButton}
          </button>
        {/if}
      </div>
      <button type="button" class="button" onclick={() => dialog.close()}>{t.catalog.close}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(620px, calc(100vw - 32px));
  }

  .body {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 0;
    padding: 12px 16px;
  }

  .find {
    display: flex;
    align-items: center;
    height: 28px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
  }

  .find:focus-within {
    border-color: var(--accent);
  }

  .find :global(.find-icon) {
    flex: none;
    margin: 0 6px 0 8px;
    color: var(--text-muted);
  }

  .find input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: none;
    outline: none;
    background: transparent;
  }

  .row-grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 64px;
    gap: 10px;
    align-items: center;
  }

  .row-grid.authors {
    grid-template-columns: minmax(0, 1fr) minmax(0, 0.8fr) 64px;
  }

  .head {
    padding: 0 10px;
    font-size: 11px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .list {
    position: relative;
    height: min(360px, calc(100vh - 360px));
    min-height: 120px;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    contain: strict;
  }

  .canvas {
    position: relative;
  }

  .row {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    height: 26px;
    padding: 0 10px;
    border: none;
    background: transparent;
    text-align: left;
  }

  .row:hover {
    background: var(--hover);
  }

  .row.selected {
    background: var(--selected);
    color: var(--selected-text);
  }

  .name,
  .sort {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sort {
    color: var(--text-muted);
  }

  .row.selected .sort {
    color: inherit;
    opacity: 0.8;
  }

  .count {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .empty {
    padding: 12px;
    color: var(--text-muted);
  }

  .edit {
    display: grid;
    grid-template-columns: 124px minmax(0, 1fr);
    gap: 8px 12px;
    align-items: center;
    min-height: 74px;
  }

  .edit > label {
    color: var(--text-muted);
  }

  .line {
    display: flex;
    gap: 8px;
  }

  .line .button {
    flex: none;
    white-space: nowrap;
  }

  .hint {
    grid-column: 1 / -1;
    font-size: 11px;
    color: var(--text-muted);
  }

  .status {
    padding: 0 16px 10px;
    color: var(--text-muted);
  }

  .status.error {
    color: var(--icon-remove);
  }
</style>
