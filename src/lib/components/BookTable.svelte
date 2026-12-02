<script lang="ts">
  import ArrowDown from '@lucide/svelte/icons/arrow-down';
  import ArrowUp from '@lucide/svelte/icons/arrow-up';
  import { untrack } from 'svelte';
  import { actions } from '../actions';
  import type { BookRow } from '../api';
  import { isCustomKey, type ColumnKey } from '../columns';
  import { fmt, t } from '../i18n';
  import { handleNavKey } from '../listNav';
  import { layout } from '../state/layout.svelte';
  import { customColumns } from '../state/custom.svelte';
  import { library } from '../state/library.svelte';
  import { ui } from '../state/ui.svelte';
  import ContextMenu, { type MenuEntry } from './ContextMenu.svelte';
  import ListEmpty from './ListEmpty.svelte';

  const ROW_HEIGHT = 26;
  const HEADER_HEIGHT = 28;
  const OVERSCAN = 6;
  /** На сколько пикселей сдвинуть мышь с нажатой кнопкой, чтобы начать перетаскивать столбец. */
  const DRAG_THRESHOLD = 5;

  let viewport: HTMLDivElement;
  let header: HTMLDivElement;
  let scrollTop = $state(0);
  // До первого замера считаем, что таблица занимает всё окно: первые строки рисуются сразу.
  let viewportHeight = $state(window.innerHeight);

  const columns = $derived(
    layout.columns
      .filter((c) => c.visible)
      .map((c) => ({
        ...c,
        align: customColumns.align(c.key),
        title: customColumns.title(c.key),
        stars: c.key === 'rating' || customColumns.column(c.key)?.kind === 'rating',
      })),
  );
  const template = $derived(columns.map((c) => `${c.width}px`).join(' '));
  const totalWidth = $derived(columns.reduce((sum, c) => sum + c.width, 0));

  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN));
  const last = $derived(Math.min(library.total, Math.ceil((scrollTop + viewportHeight) / ROW_HEIGHT) + OVERSCAN));
  /** Видимые строки; row === undefined, пока порция загружается. */
  const rows = $derived.by(() => {
    void library.revision;
    return library.rows(first, last).map((row, i) => ({ index: first + i, row }));
  });

  const bodyHeight = $derived(viewportHeight - HEADER_HEIGHT);

  // Новый список (поиск, сортировка) показывается с начала. До отрисовки: иначе запросились бы
  // строки старой позиции прокрутки.
  $effect.pre(() => {
    void library.scrollResets;
    untrack(() => {
      scrollTop = 0;
      if (viewport) viewport.scrollTop = 0;
    });
  });

  function cell(book: BookRow, key: ColumnKey): string {
    if (isCustomKey(key)) return customColumns.cell(book.custom, key);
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
      case 'publisher':
        return book.publisher ?? '';
      case 'published':
        return fmt.published(book.published);
      case 'language':
        return fmt.language(book.language);
      case 'status':
        return book.status === 'none' ? '' : t.readStatus[book.status];
      case 'shelves':
        return book.shelves;
    }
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

  // --- Ширина столбцов ---

  function startResize(e: PointerEvent, key: ColumnKey, startWidth: number) {
    e.preventDefault();
    e.stopPropagation();
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    const startX = e.clientX;
    const move = (ev: PointerEvent) => layout.setColumnWidth(key, startWidth + ev.clientX - startX);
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

  // --- Порядок столбцов: перетаскивание заголовка ---

  /** from — номер перетаскиваемого столбца, to — перед каким столбцом его поставить. */
  let drag = $state<{ from: number; to: number } | null>(null);
  /** После перетаскивания щелчок по заголовку не должен сортировать. */
  let suppressClick = false;

  const dropX = $derived(drag ? columns.slice(0, drag.to).reduce((sum, c) => sum + c.width, 0) : 0);

  function dropIndex(clientX: number): number {
    const x = clientX - header.getBoundingClientRect().left;
    let edge = 0;
    for (let i = 0; i < columns.length; i++) {
      if (x < edge + columns[i].width / 2) return i;
      edge += columns[i].width;
    }
    return columns.length;
  }

  function onHeaderPointerDown(e: PointerEvent, index: number) {
    if (e.button !== 0) return;
    suppressClick = false;
    const startX = e.clientX;
    const move = (ev: PointerEvent) => {
      if (!drag && Math.abs(ev.clientX - startX) < DRAG_THRESHOLD) return;
      drag = { from: index, to: dropIndex(ev.clientX) };
    };
    const done = (ev: PointerEvent) => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', done);
      window.removeEventListener('pointercancel', done);
      if (!drag) return;
      suppressClick = true;
      if (ev.type === 'pointerup') layout.moveVisibleColumn(drag.from, drag.to);
      drag = null;
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', done);
    window.addEventListener('pointercancel', done);
  }

  function onHeaderClick(key: ColumnKey) {
    if (suppressClick) {
      suppressClick = false;
      return;
    }
    void library.toggleSort(key);
  }

  // --- Меню столбцов (правая кнопка на заголовке) ---

  let menu = $state<{ x: number; y: number } | null>(null);

  function columnMenu(): MenuEntry[] {
    const visibleCount = layout.columns.filter((c) => c.visible).length;
    return [
      { kind: 'title', label: t.table.columnsMenu },
      ...layout.columns.map(
        (c): MenuEntry => ({
          kind: 'check',
          label: customColumns.title(c.key),
          checked: c.visible,
          disabled: c.visible && visibleCount === 1,
          action: () => layout.toggleColumn(c.key),
        }),
      ),
      { kind: 'separator' },
      { kind: 'action', label: t.table.customColumns, action: () => (ui.customColumnsOpen = true) },
      { kind: 'action', label: t.table.resetColumns, action: () => layout.resetColumns() },
    ];
  }

  function onHeaderContextMenu(e: MouseEvent) {
    e.preventDefault();
    menu = { x: e.clientX, y: e.clientY };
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
  <div
    class="header"
    class:dragging={drag !== null}
    role="row"
    tabindex="-1"
    aria-rowindex="1"
    bind:this={header}
    oncontextmenu={onHeaderContextMenu}
  >
    {#each columns as col, i (col.key)}
      {@const sorted = library.sortColumn === col.key}
      <div
        class="hcell"
        class:moving={drag?.from === i}
        role="columnheader"
        aria-sort={sorted ? (library.sortDirection === 'asc' ? 'ascending' : 'descending') : 'none'}
      >
        <button
          class="sort"
          class:end={col.align === 'right'}
          tabindex="-1"
          title={t.table.headerHint}
          onpointerdown={(e) => onHeaderPointerDown(e, i)}
          onclick={() => onHeaderClick(col.key)}
        >
          <span class="hlabel">{col.title}</span>
          {#if sorted}
            {#if library.sortDirection === 'asc'}<ArrowUp size={12} />{:else}<ArrowDown size={12} />{/if}
          {/if}
        </button>
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="resizer" onpointerdown={(e) => startResize(e, col.key, col.width)}></div>
      </div>
    {/each}
    {#if drag}
      <div class="drop" style:left="{dropX}px" aria-hidden="true"></div>
    {/if}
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
        oncontextmenu={(e) => void actions.bookMenu(e, index, row)}
      >
        {#if row}
          {#each columns as col (col.key)}
            <div class="cell {col.align ?? 'left'}" class:stars={col.stars} role="gridcell">
              {cell(row, col.key)}
            </div>
          {/each}
        {/if}
      </div>
    {/each}
  </div>

  <ListEmpty top={HEADER_HEIGHT} />
</div>

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} items={columnMenu()} onclose={() => (menu = null)} />
{/if}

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

  .header.dragging .sort:hover {
    background: transparent;
  }

  .hcell.moving {
    opacity: 0.45;
  }

  .drop {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--accent);
    pointer-events: none;
  }
</style>
