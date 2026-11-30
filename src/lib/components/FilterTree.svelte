<script lang="ts">
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import FileType from '@lucide/svelte/icons/file-type';
  import Library from '@lucide/svelte/icons/library';
  import Star from '@lucide/svelte/icons/star';
  import Tag from '@lucide/svelte/icons/tag';
  import Users from '@lucide/svelte/icons/users';
  import { fmt, t } from '../i18n';
  import { getFilterCategories, type FilterCategory, type FilterCategoryKey, type FilterItem } from '../mock';
  import { library } from '../state/library.svelte';

  const ICONS = { authors: Users, series: Library, tags: Tag, formats: FileType, rating: Star };

  const categories = getFilterCategories(t.filters.noRating, fmt.stars);

  let expanded = $state<Record<FilterCategoryKey, boolean>>({
    authors: true,
    series: false,
    tags: true,
    formats: true,
    rating: false,
  });

  const queryOf = (cat: FilterCategory, item: FilterItem) => cat.prefix + item.value;

  function apply(cat: FilterCategory, item: FilterItem) {
    const q = queryOf(cat, item);
    library.query = library.query === q ? '' : q;
  }
</script>

<nav class="tree" aria-label={t.filters.title}>
  <div class="panel-title">{t.filters.title}</div>
  <ul class="scroll" role="tree" aria-label={t.filters.title}>
    {#each categories as cat (cat.key)}
      {@const Icon = ICONS[cat.key]}
      <li role="treeitem" aria-expanded={expanded[cat.key]} aria-selected="false">
        <button class="node category" onclick={() => (expanded[cat.key] = !expanded[cat.key])}>
          <ChevronRight size={14} class={expanded[cat.key] ? 'chevron open' : 'chevron'} />
          <Icon size={15} class="cat-icon" />
          <span class="label">{t.filters[cat.key]}</span>
          <span class="count">{cat.items.length}</span>
        </button>
        {#if expanded[cat.key]}
          <ul role="group">
            {#each cat.items as item (item.value)}
              {@const selected = library.query === queryOf(cat, item)}
              <li role="treeitem" aria-selected={selected}>
                <button class="node item" class:selected title={queryOf(cat, item)} onclick={() => apply(cat, item)}>
                  <span class="label" class:stars={cat.key === 'rating' && item.value !== '0'}>{item.label}</span>
                  <span class="count">{fmt.number(item.count)}</span>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </li>
    {/each}
  </ul>
</nav>

<style>
  .tree {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .scroll {
    flex: 1;
    overflow: auto;
    padding: 0 4px 8px;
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

  .node:hover {
    background: var(--hover);
  }

  .category {
    font-weight: 600;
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

  .item.selected .count {
    color: inherit;
  }
</style>
