<script lang="ts">
  import { untrack } from 'svelte';
  import { actions } from '../actions';
  import { t } from '../i18n';
  import { handleNavKey } from '../listNav';
  import type { BookRow } from '../api';
  import { library } from '../state/library.svelte';
  import Cover from './Cover.svelte';
  import ListEmpty from './ListEmpty.svelte';

  const CARD_WIDTH = 140;
  const CARD_HEIGHT = 210 + 52; // обложка 2:3 + две строки подписи
  const GAP_X = 18;
  const GAP_Y = 14;
  const PAD = 16;
  const OVERSCAN_ROWS = 2;
  const ROW_STEP = CARD_HEIGHT + GAP_Y;

  let viewport: HTMLDivElement;
  let scrollTop = $state(0);
  let width = $state(Math.max(CARD_WIDTH, window.innerWidth - 560));
  let height = $state(window.innerHeight);

  const perRow = $derived(Math.max(1, Math.floor((width - PAD * 2 + GAP_X) / (CARD_WIDTH + GAP_X))));
  const rowCount = $derived(Math.ceil(library.total / perRow));
  const offsetX = $derived(Math.max(PAD, Math.floor((width - (perRow * CARD_WIDTH + (perRow - 1) * GAP_X)) / 2)));

  const firstRow = $derived(Math.max(0, Math.floor((scrollTop - PAD) / ROW_STEP) - OVERSCAN_ROWS));
  const lastRow = $derived(Math.min(rowCount, Math.ceil((scrollTop + height) / ROW_STEP) + OVERSCAN_ROWS));
  const cards = $derived.by(() => {
    void library.revision;
    const out: { index: number; row: BookRow | undefined }[] = [];
    const end = Math.min(library.total, lastRow * perRow);
    for (let i = firstRow * perRow; i < end; i++) out.push({ index: i, row: library.rowAt(i) });
    return out;
  });

  // Новый список (поиск, сортировка) — с начала; до отрисовки, чтобы не грузить строки старой позиции.
  $effect.pre(() => {
    void library.scrollResets;
    untrack(() => {
      scrollTop = 0;
      if (viewport) viewport.scrollTop = 0;
    });
  });

  function scrollToCard(index: number) {
    const top = PAD + Math.floor(index / perRow) * ROW_STEP;
    if (top < viewport.scrollTop) viewport.scrollTop = top - PAD;
    else if (top + CARD_HEIGHT > viewport.scrollTop + height) viewport.scrollTop = top + CARD_HEIGHT + PAD - height;
  }

  function onkeydown(e: KeyboardEvent) {
    const visibleRows = Math.max(1, Math.floor(height / ROW_STEP));
    const next = handleNavKey(e, { vertical: perRow, page: perRow * visibleRows, horizontal: true });
    if (next !== null) scrollToCard(next);
  }

  function onCardMouseDown(e: MouseEvent, index: number) {
    if (e.button !== 0) return;
    e.preventDefault();
    viewport.focus({ preventScroll: true });
    library.click(index, e);
  }
</script>

<div
  class="viewport"
  bind:this={viewport}
  bind:clientWidth={width}
  bind:clientHeight={height}
  onscroll={() => (scrollTop = viewport.scrollTop)}
  {onkeydown}
  role="listbox"
  tabindex="0"
  aria-label={t.grid.label}
  aria-multiselectable="true"
>
  <div class="canvas" style:height="{PAD * 2 + rowCount * ROW_STEP - GAP_Y}px">
    {#each cards as { index, row } (row ? `${index}:${row.id}` : index)}
      {@const selected = row !== undefined && library.selected.has(row.id)}
      <div
        class="card"
        class:selected
        class:current={library.currentIndex === index}
        role="option"
        tabindex="-1"
        aria-selected={selected}
        title={row ? `${row.title} — ${row.authors}` : undefined}
        style:transform="translate({offsetX + (index % perRow) * (CARD_WIDTH + GAP_X)}px, {PAD +
          Math.floor(index / perRow) * ROW_STEP}px)"
        onmousedown={(e) => onCardMouseDown(e, index)}
        ondblclick={actions.read}
      >
        {#if row}
          <Cover id={row.id} version={row.cover} title={row.title} author={row.authors} />
          <div class="caption">
            <div class="title">{row.title}</div>
            <div class="author">{row.authors}</div>
          </div>
        {:else}
          <div class="pending"></div>
        {/if}
      </div>
    {/each}
  </div>

  <ListEmpty />
</div>

<style>
  .viewport {
    flex: 1;
    overflow: auto;
    outline: none;
    contain: strict;
  }

  .canvas {
    position: relative;
  }

  .card {
    position: absolute;
    top: 0;
    left: 0;
    width: 140px;
    padding: 4px;
    margin: -4px;
    border-radius: var(--radius);
    outline: none;
    box-sizing: content-box;
  }

  .card:hover {
    background: var(--hover);
  }

  .card.selected {
    background: var(--selected);
    color: var(--selected-text);
  }

  .viewport:focus .card.current {
    box-shadow: 0 0 0 2px var(--accent);
  }

  .pending {
    aspect-ratio: 2 / 3;
    border-radius: 3px;
    background: var(--surface-alt);
  }

  .caption {
    padding: 6px 2px 0;
    text-align: center;
  }

  .title,
  .author {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .title {
    font-weight: 600;
  }

  .author {
    font-size: 12px;
    color: var(--text-muted);
  }

  .card.selected .author {
    color: inherit;
    opacity: 0.8;
  }
</style>
