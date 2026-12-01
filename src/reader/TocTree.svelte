<script lang="ts">
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import type { TocItem } from '../../vendor/foliate-js/view.js';
  import TocTree from './TocTree.svelte';

  interface Props {
    items: TocItem[];
    /** id текущего пункта и его предков (раскрыты и подсвечены). */
    current: number | null;
    path: Set<number>;
    onselect: (item: TocItem) => void;
    depth?: number;
  }

  let { items, current, path, onselect, depth = 0 }: Props = $props();
  let expanded = $state<Record<number, boolean>>({});

  const isOpen = (item: TocItem) => expanded[item.id] ?? path.has(item.id);
</script>

<ul class="tree" role={depth === 0 ? 'tree' : 'group'}>
  {#each items as item (item.id)}
    {@const children = item.subitems ?? []}
    <li role="treeitem" aria-selected={item.id === current} aria-expanded={children.length ? isOpen(item) : undefined}>
      <div class="row" class:current={item.id === current} style:padding-left="{6 + depth * 14}px">
        {#if children.length}
          <button
            class="twisty"
            class:open={isOpen(item)}
            tabindex="-1"
            aria-hidden="true"
            onclick={() => (expanded[item.id] = !isOpen(item))}
          >
            <ChevronRight size={14} />
          </button>
        {:else}
          <span class="twisty"></span>
        {/if}
        <button class="label" title={item.label} onclick={() => onselect(item)} data-toc-id={item.id}>{item.label}</button>
      </div>
      {#if children.length && isOpen(item)}
        <TocTree items={children} {current} {path} {onselect} depth={depth + 1} />
      {/if}
    </li>
  {/each}
</ul>

<style>
  .row {
    display: flex;
    align-items: center;
    min-height: 28px;
    padding-right: 8px;
    border-radius: 4px;
  }

  .row:hover {
    background: var(--hover);
  }

  .row.current {
    background: var(--selected);
    color: var(--selected-text);
  }

  .twisty {
    display: inline-flex;
    flex: none;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: none;
    background: none;
    color: var(--text-muted);
  }

  .twisty :global(svg) {
    transition: transform 0.12s;
  }

  .twisty.open :global(svg) {
    transform: rotate(90deg);
  }

  .label {
    flex: 1;
    min-width: 0;
    padding: 4px 2px;
    border: none;
    background: none;
    text-align: left;
    line-height: 1.3;
    overflow-wrap: anywhere;
  }
</style>
