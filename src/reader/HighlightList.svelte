<script lang="ts">
  import FileDown from '@lucide/svelte/icons/file-down';
  import Pencil from '@lucide/svelte/icons/pencil';
  import X from '@lucide/svelte/icons/x';
  import { onDestroy } from 'svelte';
  import type { Attachment } from 'svelte/attachments';
  import { fmt, t } from '../lib/i18n';
  import type { Highlight } from './api';
  import { colorValue } from './highlights';
  import { isLost, isPending } from './imported';
  import NoteEditor from './NoteEditor.svelte';
  import { reader } from './state.svelte';

  const strings = t.reader.highlights;
  /** Запас над и под видимой частью списка, px: пункты в нём уже нарисованы. */
  const OVERSCAN = 300;
  /** Промежуток между пунктами, px (margin-bottom у .item). */
  const GAP = 4;

  /** Выделение, заметку которого правят в списке. */
  let editing = $state<number | null>(null);
  let status = $state<string | null>(null);
  let exporting = $state(false);

  // Список виртуальный: выделений в книге бывают сотни и тысячи, а рисуются только видимые пункты.
  // Высота пункта разная: до первой отрисовки она оценивается по длине текста, потом измеряется.
  let scroller = $state<HTMLElement>();
  let scrollTop = $state(0);
  let viewHeight = $state(0);
  let width = $state(0);
  /** Измеренные высоты пунктов (id → px) при ширине heightsWidth; measured — их версия. */
  const heights = new Map<number, number>();
  let heightsWidth = 0;
  let measured = $state(0);

  const observer = new ResizeObserver((entries) => {
    let changed = false;
    for (const entry of entries) {
      const item = entry.target as HTMLElement;
      const height = entry.borderBoxSize[0]?.blockSize ?? item.offsetHeight;
      const id = Number(item.dataset.id);
      if (height > 0 && heights.get(id) !== height) {
        heights.set(id, height);
        changed = true;
      }
    }
    if (changed) measured++;
  });
  onDestroy(() => observer.disconnect());

  const measure: Attachment<HTMLElement> = (item) => {
    observer.observe(item);
    return () => observer.unobserve(item);
  };

  /** Строк в тексте при perLine знаках в строке, но не больше max (дальше текст обрезан). */
  function lines(text: string, perLine: number, max: number): number {
    let count = 0;
    for (const paragraph of text.split('\n')) {
      count += Math.max(1, Math.ceil(paragraph.length / perLine));
      if (count >= max) return max;
    }
    return count;
  }

  /** Высота пункта до измерения — по шрифтам и отступам из стилей ниже. */
  function estimate(highlight: Highlight): number {
    const perLine = Math.max(10, (width - 56) / 6.6);
    let height = 12 + lines(highlight.text, perLine, 5) * 18 + 4 + 15;
    if (highlight.note) height += 4 + 6 + lines(highlight.note, perLine * 1.1, 4) * 17;
    return height;
  }

  /** Верх каждого пункта; последнее число — высота всего списка. */
  const tops = $derived.by(() => {
    void measured;
    // Другая ширина — другие переносы: измеренные высоты устарели.
    if (width !== heightsWidth) {
      heights.clear();
      heightsWidth = width;
    }
    const list = reader.highlights;
    const result = new Float64Array(list.length + 1);
    for (let i = 0; i < list.length; i++) {
      result[i + 1] = result[i] + (heights.get(list[i].id) ?? estimate(list[i])) + GAP;
    }
    return result;
  });

  /** Номер пункта, нижний край которого ниже y (или число пунктов). */
  function indexBelow(y: number): number {
    let low = 0;
    let high = tops.length - 1;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (tops[middle + 1] <= y) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  const first = $derived(indexBelow(scrollTop - OVERSCAN));
  const last = $derived(Math.min(tops.length - 1, indexBelow(scrollTop + viewHeight + OVERSCAN) + 1));

  async function exportMarkdown() {
    exporting = true;
    try {
      const path = await reader.exportHighlights();
      if (path) status = strings.exported(path);
    } catch (err) {
      console.error('export highlights', err);
      status = strings.exportFailed;
    } finally {
      exporting = false;
    }
  }

  async function saveNote(highlight: Highlight, note: string) {
    if (await reader.updateHighlight(highlight.id, { note })) editing = null;
  }

  /** Место в книге; у перенесённых из MoonReader — пока ищется или не нашлось. */
  const place = (h: Highlight) =>
    isPending(h.position) ? t.reader.imported.pending : isLost(h.position) ? t.reader.imported.lost : t.reader.percent(h.percent);
  const meta = (h: Highlight) => [h.chapter, place(h), fmt.unixDate(h.createdAt)].filter(Boolean).join(' · ');
</script>

<div class="highlights">
  {#if reader.highlights.length === 0}
    <p class="empty muted">{reader.fixedLayout ? strings.fixedLayout : strings.empty}</p>
  {:else}
    <div class="toolbar">
      <span class="muted">{strings.count(reader.highlights.length)}</span>
      <button class="icon-button export" title={strings.exportHint} disabled={exporting} onclick={exportMarkdown}>
        <FileDown size={15} />{strings.export}
      </button>
    </div>
    {#if status}
      <p class="status muted" title={status}>{status}</p>
    {/if}
    <div
      class="scroller"
      bind:this={scroller}
      bind:clientHeight={viewHeight}
      bind:clientWidth={width}
      onscroll={() => (scrollTop = scroller?.scrollTop ?? 0)}
    >
      <ul class="list" style:padding-top="{tops[first]}px" style:padding-bottom="{tops[tops.length - 1] - tops[last]}px">
        {#each reader.highlights.slice(first, last) as highlight (highlight.id)}
          <li class="item" data-id={highlight.id} style:--mark={colorValue(highlight.color)} {@attach measure}>
            <button class="open" onclick={() => reader.goToHighlight(highlight)}>
              <span class="text">{highlight.text}</span>
              {#if highlight.note && editing !== highlight.id}
                <span class="note">{highlight.note}</span>
              {/if}
              <span class="meta muted">{meta(highlight)}</span>
            </button>
            <span class="actions">
              <button
                class="icon-button"
                title={highlight.note ? strings.editNote : strings.addNote}
                aria-label={highlight.note ? strings.editNote : strings.addNote}
                onclick={() => (editing = highlight.id)}
              >
                <Pencil size={14} />
              </button>
              <button class="icon-button" title={strings.remove} aria-label={strings.remove} onclick={() => reader.removeHighlight(highlight.id)}>
                <X size={14} />
              </button>
            </span>
            {#if editing === highlight.id}
              <div class="editor">
                <NoteEditor value={highlight.note ?? ''} onsave={(note) => saveNote(highlight, note)} oncancel={() => (editing = null)} />
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    </div>
  {/if}
</div>

<style>
  .highlights {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
  }

  .empty {
    padding: 12px;
    line-height: 1.5;
  }

  .toolbar {
    display: flex;
    flex: none;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 2px 10px 6px 14px;
    font-size: 12px;
  }

  .export {
    height: 26px;
    padding: 0 8px;
    color: var(--text);
  }

  .status {
    flex: none;
    overflow: hidden;
    padding: 0 14px 6px;
    font-size: 11px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .scroller {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 0 6px 6px;
  }

  .list {
    /* Свой контекст: отступ последнего пункта не выходит за список. */
    display: flow-root;
  }

  .item {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    margin-bottom: 4px;
    border-left: 3px solid var(--mark);
    border-radius: 0 6px 6px 0;
  }

  .item:hover {
    background: var(--hover);
  }

  .open {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    padding: 6px 4px 6px 8px;
    border: none;
    background: none;
    text-align: left;
  }

  .text,
  .note {
    display: -webkit-box;
    overflow: hidden;
    overflow-wrap: anywhere;
    -webkit-box-orient: vertical;
    line-height: 1.4;
  }

  .text {
    -webkit-line-clamp: 5;
    line-clamp: 5;
    white-space: pre-line;
  }

  .note {
    padding: 3px 6px;
    border-radius: 4px;
    background: var(--surface-alt);
    -webkit-line-clamp: 4;
    line-clamp: 4;
    white-space: pre-line;
    font-size: 12px;
  }

  .meta {
    overflow: hidden;
    font-size: 11px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 4px 4px 0 0;
    opacity: 0;
  }

  .item:hover .actions,
  .actions:focus-within {
    opacity: 1;
  }

  .editor {
    grid-column: 1 / -1;
    padding: 0 6px 6px 8px;
  }
</style>
