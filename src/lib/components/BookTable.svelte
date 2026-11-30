<script lang="ts">
  import ArrowDown from '@lucide/svelte/icons/arrow-down';
  import ArrowUp from '@lucide/svelte/icons/arrow-up';
  import { actions } from '../actions';
  import { COLUMNS, MIN_COLUMN_WIDTH, type ColumnKey } from '../columns';
  import { fmt, t } from '../i18n';
  import { handleNavKey } from '../listNav';
  import type { BookRow } from '../api';
  import { layout } from '../state/layout.svelte';
  import { library } from '../state/library.svelte';
  import { ui } from '../state/ui.svelte';

  const ROW_HEIGHT = 26;
  const HEADER_HEIGHT = 28;
  const OVERSCAN = 6;

  let viewport: HTMLDivElement;
  let scrollTop = $state(0);
  // До первого замера считаем, что таблица занимает всё окно: первые строки рисуются сразу.
  let viewportHeight = $state(window.innerHeight);

  const columns = $derived(COLUMNS.map((c) => ({ ...c, width: layout.columnWidths[c.key] ?? c.width })));
  const template = $derived(columns.map((c) => `${c.width}px`).join(' '));
  const totalWidth = $derived(columns.reduce((sum, c) => sum + c.width, 0));

  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN));
  const last = $derived(Math.min(library.total, Math.ceil((scrollTop + viewportHeight) / ROW_HEIGHT) + OVERSCAN));
  /** Видимые строки; row === undefined, пока порция загружается. */
  const rows = $derived.by(() => {
    void library.revision;
    const out: { index: number; row: BookRow | undefined }[] = [];
    for (let i = first; i < last; i++) out.push({ index: i, row: library.rowAt(i) });
    return out;
  });

  const bodyHeight = $derived(viewportHeight - HEADER_HEIGHT);

  function cell(book: BookRow, key: ColumnKey): string {
    switch (key) {
      case 'title':
        return book.title;
      case 'authors':
        return book.authors;
      case 'series':
        return book.series ? `${book.series} [${book.seriesIndex ?? '?'}]` : '';
      case 'rating':
        return book.rating ? fmt.stars(book.rating) : '';
      case 'tags':
        return book.tags;
      case 'formats':
        return fmt.formats(book.formats);
      case 'size':
        return fmt.size(book.size);
      case 'added':
        return fmt.unixDate(book.addedAt);
    }
  }

  function sortBy(column: ColumnKey) {
    if (!library.toggleSort(column)) ui.notify(t.table.sortLater);
    else viewport.scrollTop = 0;
  }

  function scrollToRow(index: number) {
    const top = index * ROW_HEIGHT;
    const visible = bodyHeight;
    if (top < viewport.scrollTop) viewport.scrollTop = top;
    else if (top + ROW_HEIGHT > viewport.scrollTop + visible) viewport.scrollTop = top + ROW_HEIGHT - visible;
  }

  function onkeydown(e: KeyboardEvent) {
    const page = Math.max(1, Math.floor(bodyHeight / ROW_HEIGHT) - 1);
    const next = handleNavKey(e, { vertical: 1, page, horizontal: false });
    if (next !== null) scrollToRow(next);
  }

  function onRowMouseDown(e: MouseEvent, index: number) {
    if (e.button !== 0) return;
    // Фокус держит сама таблица: строки при прокрутке пересоздаются.
    e.preventDefault();
    viewport.focus({ preventScroll: true });
    library.click(index, e);
  }

  function startResize(e: PointerEvent, key: ColumnKey, startWidth: number) {
    e.preventDefault();
    e.stopPropagation();
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    const startX = e.clientX;
    const move = (ev: PointerEvent) => {
      layout.columnWidths[key] = Math.max(MIN_COLUMN_WIDTH, Math.round(startWidth + ev.clientX - startX));
    };
    const up = () => {
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', up);
      handle.removeEventListener('pointercancel', up);
      layout.save();
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', up);
    handle.addEventListener('pointercancel', up);
  }
</script>

<div
  class="viewport"
  bind:this={viewport}
  bind:clientHeight={viewportHeight}
  onscroll={() => (scrollTop = viewport.scrollTop)}
  {onkeydown}
  role="grid"
  tabindex="0"
  aria-label={t.table.label}
  aria-rowcount={library.total + 1}
  aria-colcount={columns.length}
  aria-multiselectable="true"
  style:--cols={template}
  style:--table-width="{totalWidth}px"
>
  <div class="header" role="row" aria-rowindex="1">
    {#each columns as col (col.key)}
      {@const sorted = library.sortColumn === col.key}
      <div
        class="hcell"
        role="columnheader"
        aria-sort={sorted ? (library.sortDirection === 'asc' ? 'ascending' : 'descending') : 'none'}
      >
        <button class="sort" class:end={col.align === 'right'} tabindex="-1" onclick={() => sortBy(col.key)}>
          <span class="hlabel">{t.columns[col.key]}</span>
          {#if sorted}
            {#if library.sortDirection === 'asc'}<ArrowUp size={12} />{:else}<ArrowDown size={12} />{/if}
          {/if}
        </button>
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="resizer" onpointerdown={(e) => startResize(e, col.key, col.width)}></div>
      </div>
    {/each}
  </div>

  <div class="body" role="rowgroup" style:height="{library.total * ROW_HEIGHT}px">
    {#each rows as { index, row } (index)}
      {@const selected = row !== undefined && library.selected.has(row.id)}
      <div
        class="row"
        class:odd={index % 2 === 1}
        class:selected
        class:current={library.currentIndex === index}
        role="row"
        tabindex="-1"
        aria-rowindex={index + 2}
        aria-selected={selected}
        style:transform="translateY({index * ROW_HEIGHT}px)"
        onmousedown={(e) => onRowMouseDown(e, index)}
        ondblclick={actions.read}
      >
        {#if row}
          {#each columns as col (col.key)}
            <div class="cell {col.align ?? 'left'}" class:stars={col.key === 'rating'} role="gridcell">
              {cell(row, col.key)}
            </div>
          {/each}
        {/if}
      </div>
    {/each}
  </div>

  {#if library.loaded && library.total === 0 && !library.error}
    <div class="empty">{t.table.empty}</div>
  {/if}
</div>

<style>
  .viewport {
    position: relative;
    flex: 1;
    overflow: auto;
    outline: none;
    contain: strict;
  }

  .header,
  .row {
    display: grid;
    grid-template-columns: var(--cols);
    width: max(100%, var(--table-width));
  }

  .header {
    position: sticky;
    top: 0;
    z-index: 2;
    height: 28px;
    border-bottom: 1px solid var(--border);
    background: var(--header-bg);
  }

  .hcell {
    position: relative;
    min-width: 0;
    border-right: 1px solid var(--border);
  }

  .sort {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
    height: 100%;
    padding: 0 8px;
    border: none;
    background: transparent;
    font-weight: 600;
    text-align: left;
  }

  .sort.end {
    flex-direction: row-reverse;
  }

  .sort:hover {
    background: var(--hover);
  }

  .hlabel {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .resizer {
    position: absolute;
    top: 0;
    right: -4px;
    z-index: 1;
    width: 8px;
    height: 100%;
    cursor: col-resize;
  }

  .body {
    position: relative;
    width: max(100%, var(--table-width));
  }

  .row {
    position: absolute;
    top: 0;
    left: 0;
    height: var(--row-height);
    align-items: center;
    outline: none;
  }

  .row.odd {
    background: var(--surface-alt);
  }

  .row:hover {
    background: var(--hover);
  }

  .row.selected {
    background: var(--selected);
    color: var(--selected-text);
  }

  .viewport:focus .row.current {
    box-shadow: inset 0 0 0 1px var(--accent);
  }

  .cell {
    min-width: 0;
    padding: 0 8px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .cell.right {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .cell.center {
    text-align: center;
  }

  .cell.stars {
    color: var(--star);
    letter-spacing: 1px;
  }

  .row.selected .cell.stars {
    color: inherit;
  }

  .empty {
    position: absolute;
    inset: 28px 0 0;
    display: grid;
    place-items: center;
    padding: 24px;
    color: var(--text-muted);
    text-align: center;
  }
</style>
