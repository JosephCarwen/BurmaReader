<script lang="ts">
  import BookCheck from '@lucide/svelte/icons/book-check';
  import Bookmark from '@lucide/svelte/icons/bookmark';
  import Building2 from '@lucide/svelte/icons/building-2';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import Columns3 from '@lucide/svelte/icons/columns-3';
  import FileType from '@lucide/svelte/icons/file-type';
  import Library from '@lucide/svelte/icons/library';
  import LibraryBig from '@lucide/svelte/icons/library-big';
  import Search from '@lucide/svelte/icons/search';
  import Star from '@lucide/svelte/icons/star';
  import Tag from '@lucide/svelte/icons/tag';
  import Users from '@lucide/svelte/icons/users';
  import X from '@lucide/svelte/icons/x';
  import { ask } from '@tauri-apps/plugin-dialog';
  import { api, type CatalogKey, type FilterKey } from '../api';
  import { isCustomKey } from '../columns';
  import { errorText } from '../errors';
  import { fmt, t } from '../i18n';
  import { catalogCategory, customColumns } from '../state/custom.svelte';
  import { filters, type FilterCategory, type FilterItem } from '../state/filters.svelte';
  import { jobs } from '../state/jobs.svelte';
  import { library } from '../state/library.svelte';
  import { searches } from '../state/searches.svelte';
  import { ui } from '../state/ui.svelte';
  import { exact, fold, splitClauses, toggleClause } from '../text';
  import ContextMenu, { type MenuEntry } from './ContextMenu.svelte';

  const ROW_HEIGHT = 24;
  const OVERSCAN = 8;
  const ICONS: Record<string, typeof Users> = {
    authors: Users,
    series: Library,
    tags: Tag,
    publishers: Building2,
    formats: FileType,
    rating: Star,
    status: BookCheck,
    shelves: LibraryBig,
    saved: Bookmark,
  };
  const CATALOGS: readonly FilterKey[] = ['authors', 'series', 'tags', 'publishers', 'shelves'];
  /** Справочник: встроенный или свой столбец со значениями (в дереве только такие). */
  const isCatalog = (key: FilterKey): key is CatalogKey => CATALOGS.includes(key) || isCustomKey(key);
  const iconFor = (key: FilterKey) => ICONS[key] ?? Columns3;
  const categoryTitle = (key: FilterKey) =>
    isCustomKey(key) ? (customColumns.column(key)?.name ?? key.slice(1)) : t.filters[key];

  /** Дерево разворачивается в плоский список строк: так его можно виртуализировать. */
  type Row =
    | { kind: 'category'; key: FilterKey; count: number; open: boolean }
    | { kind: 'item'; key: FilterKey; item: FilterItem };

  /** Раскрытые категории; свои столбцы по умолчанию свёрнуты. */
  let expanded = $state<Record<string, boolean>>({
    authors: true,
    series: false,
    tags: true,
    publishers: false,
    formats: true,
    rating: false,
    status: true,
    shelves: true,
    saved: true,
  });
  let find = $state('');
  let viewport: HTMLDivElement;
  let scrollTop = $state(0);
  let height = $state(window.innerHeight);

  const needle = $derived(fold(find));

  /** Сохранённые поиски — своей категорией перед данными из ядра (без счётчиков). */
  const categories = $derived.by((): FilterCategory[] => {
    if (searches.saved.length === 0) return filters.categories;
    const items: FilterItem[] = searches.saved.map((s) => ({
      label: s.name,
      folded: fold(s.name),
      count: -1,
      clause: 'search:' + exact(s.name),
      stars: false,
    }));
    return [{ key: 'saved', items }, ...filters.categories];
  });

  const rows = $derived.by(() => {
    const out: Row[] = [];
    for (const cat of categories) {
      const items = needle ? cat.items.filter((i) => i.folded.includes(needle)) : cat.items;
      if (needle && items.length === 0) continue;
      // При поиске по дереву категории с совпадениями раскрыты.
      const open = needle ? true : (expanded[cat.key] ?? false);
      out.push({ kind: 'category', key: cat.key, count: items.length, open });
      if (open) for (const item of items) out.push({ kind: 'item', key: cat.key, item });
    }
    return out;
  });

  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN));
  const last = $derived(Math.min(rows.length, Math.ceil((scrollTop + height) / ROW_HEIGHT) + OVERSCAN));
  const visible = $derived(rows.slice(first, last).map((row, i) => ({ row, index: first + i })));

  /** Условия показанного поиска: пункты дерева, которые в нём участвуют, подсвечены. */
  const applied = $derived(new Set(splitClauses(library.appliedQuery)));

  function choose(e: MouseEvent, item: FilterItem) {
    if (e.ctrlKey || e.metaKey) void library.search(toggleClause(library.query, item.clause));
    else if (e.shiftKey) void library.search(toggleClause(library.query, item.clause, true));
    else void library.search(library.query.trim() === item.clause ? '' : item.clause);
  }

  let menu = $state<{ x: number; y: number; items: MenuEntry[] } | null>(null);

  function openMenu(e: MouseEvent, key: FilterKey, item: FilterItem) {
    const items = menuFor(key, item);
    if (items.length === 0) return;
    e.preventDefault();
    menu = { x: e.clientX, y: e.clientY, items };
  }

  function menuFor(key: FilterKey, item: FilterItem): MenuEntry[] {
    if (key === 'saved') {
      const saved = searches.saved.find((s) => s.name === item.label);
      if (!saved) return [];
      return [
        { kind: 'title', label: saved.name },
        {
          kind: 'action',
          label: t.savedSearch.edit,
          action: () => (ui.searchDialog = { kind: 'saved', initial: { ...saved }, previous: saved.name }),
        },
        { kind: 'action', label: t.savedSearch.remove, action: () => void removeSaved(saved.name) },
      ];
    }
    if (isCatalog(key)) {
      const name = item.label;
      const entries: MenuEntry[] = [
        { kind: 'title', label: name },
        { kind: 'action', label: t.catalog.rename, action: () => (ui.catalog = { category: key, item: name }) },
      ];
      if (key === 'authors') {
        entries.push({ kind: 'action', label: t.catalog.sortKey, action: () => (ui.catalog = { category: key, item: name }) });
      } else {
        const label = key === 'shelves' ? t.shelves.remove : t.catalog.remove;
        entries.push({ kind: 'action', label, action: () => void removeEverywhere(key, name, item.count) });
      }
      entries.push({ kind: 'separator' });
      if (key === 'shelves') entries.push(newShelfEntry());
      entries.push({ kind: 'action', label: t.catalog.manage, action: () => (ui.catalog = { category: key, item: null }) });
      return entries;
    }
    return [];
  }

  const newShelfEntry = (): MenuEntry => ({ kind: 'action', label: t.shelves.create, action: () => (ui.shelfDialog = { books: [] }) });

  /** Убрать значение из всех книг; полка удаляется совсем. */
  async function removeEverywhere(key: CatalogKey, name: string, count: number) {
    const category = catalogCategory(key);
    if (!category) return;
    const shelf = key === 'shelves';
    const confirmed = await ask(shelf ? t.shelves.removeConfirm(name, count) : t.catalog.removeConfirm(name, count), {
      title: shelf ? t.shelves.removeTitle : t.catalog.removeTitle,
      kind: 'warning',
    });
    if (!confirmed) return;
    try {
      const job = await api.removeCatalogItem(category, name);
      if (!shelf) return;
      const done = await jobs.wait(job);
      ui.notify(done.state === 'failed' ? errorText(done.error) : t.shelves.removed(name));
    } catch (err) {
      ui.notify(errorText(err));
    }
  }

  function openCategoryMenu(e: MouseEvent, key: FilterKey) {
    if (!isCatalog(key)) return;
    e.preventDefault();
    const manage: MenuEntry = { kind: 'action', label: t.catalog.manage, action: () => (ui.catalog = { category: key, item: null }) };
    menu = {
      x: e.clientX,
      y: e.clientY,
      items: key === 'shelves' ? [newShelfEntry(), manage] : [manage],
    };
  }

  async function removeSaved(name: string) {
    const confirmed = await ask(t.savedSearch.removeConfirm(name), {
      title: t.savedSearch.removeTitle,
      kind: 'warning',
    });
    if (confirmed) await searches.remove('saved', name).catch((err: unknown) => ui.notify(errorText(err)));
  }

  function onFindInput() {
    viewport.scrollTop = 0;
    scrollTop = 0;
  }

  function onFindKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && find) {
      find = '';
      e.preventDefault();
      e.stopPropagation();
    }
  }
</script>

<nav class="tree" aria-label={t.filters.title}>
  <div class="panel-title">{t.filters.title}</div>
  <div class="find">
    <Search size={14} class="find-icon" />
    <input
      type="search"
      bind:value={find}
      placeholder={t.filters.find}
      aria-label={t.filters.find}
      spellcheck="false"
      autocomplete="off"
      oninput={onFindInput}
      onkeydown={onFindKeydown}
    />
    {#if find}
      <button class="icon-button" title={t.filters.findClear} aria-label={t.filters.findClear} onclick={() => (find = '')}>
        <X size={12} />
      </button>
    {/if}
  </div>

  <div
    class="scroll"
    bind:this={viewport}
    bind:clientHeight={height}
    onscroll={() => (scrollTop = viewport.scrollTop)}
    role="tree"
    aria-label={t.filters.title}
  >
    <div class="canvas" style:height="{rows.length * ROW_HEIGHT}px">
      {#each visible as { row, index } (index)}
        <div
          class="row"
          style:transform="translateY({index * ROW_HEIGHT}px)"
          role="treeitem"
          tabindex="-1"
          aria-level={row.kind === 'category' ? 1 : 2}
          aria-expanded={row.kind === 'category' ? row.open : undefined}
          aria-selected={row.kind === 'item' && applied.has(row.item.clause)}
        >
          {#if row.kind === 'category'}
            {@const Icon = iconFor(row.key)}
            <button
              class="node category"
              disabled={needle !== ''}
              onclick={() => (expanded[row.key] = !expanded[row.key])}
              oncontextmenu={(e) => openCategoryMenu(e, row.key)}
            >
              <ChevronRight size={14} class={row.open ? 'chevron open' : 'chevron'} />
              <Icon size={15} class="cat-icon" />
              <span class="label">{categoryTitle(row.key)}</span>
              <span class="count">{fmt.number(row.count)}</span>
            </button>
          {:else}
            {@const on = applied.has(row.item.clause)}
            {@const off = applied.has(`-${row.item.clause}`)}
            <button
              class="node item"
              class:selected={on}
              class:excluded={off}
              title="{row.item.label}\n{t.filters.clickHint}"
              onclick={(e) => choose(e, row.item)}
              oncontextmenu={(e) => openMenu(e, row.key, row.item)}
            >
              <span class="label" class:stars={row.item.stars}>{row.item.label}</span>
              {#if row.item.count >= 0}
                <span class="count">{fmt.number(row.item.count)}</span>
              {/if}
            </button>
          {/if}
        </div>
      {/each}
    </div>
  </div>
</nav>

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />
{/if}

<style>
  .tree {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .find {
    display: flex;
    align-items: center;
    height: 26px;
    margin: 0 8px 6px;
    padding-right: 2px;
    border: 1px solid var(--border-strong);
    border-radius: 4px;
    background: var(--surface);
  }

  .find:focus-within {
    border-color: var(--accent);
  }

  .find :global(.find-icon) {
    flex: none;
    margin: 0 4px 0 7px;
    color: var(--text-muted);
  }

  .find input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: none;
    outline: none;
    background: transparent;
    font-size: 12px;
  }

  .find input::-webkit-search-cancel-button {
    display: none;
  }

  .find input::placeholder {
    color: var(--text-muted);
  }

  .find .icon-button {
    height: 20px;
    min-width: 20px;
  }

  .scroll {
    flex: 1;
    overflow: auto;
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
    height: 24px;
    padding: 0 4px;
    outline: none;
  }

  .node {
    display: flex;
    align-items: center;
    gap: 5px;
    width: 100%;
    height: 24px;
    padding: 0 6px;
    border: none;
    border-radius: 4px;
    background: transparent;
    text-align: left;
  }

  .node:hover:not(:disabled) {
    background: var(--hover);
  }

  .category {
    font-weight: 600;
  }

  .category:disabled {
    opacity: 1;
  }

  .category :global(.chevron) {
    flex: none;
    color: var(--text-muted);
    transition: transform 0.12s ease;
  }

  .category :global(.chevron.open) {
    transform: rotate(90deg);
  }

  .category :global(.cat-icon) {
    flex: none;
    color: var(--accent);
  }

  .item {
    padding-left: 44px;
  }

  .item.selected {
    background: var(--selected);
    color: var(--selected-text);
  }

  .item.excluded .label {
    text-decoration: line-through;
    color: var(--icon-remove);
  }

  .label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .stars {
    color: var(--star);
    letter-spacing: 1px;
  }

  .count {
    flex: none;
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    color: var(--text-muted);
  }

  .category .count {
    font-weight: 400;
  }

  .item.selected .count,
  .item.selected .stars {
    color: inherit;
  }
</style>
