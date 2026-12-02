<script lang="ts">
  import BookA from '@lucide/svelte/icons/book-a';
  import Copy from '@lucide/svelte/icons/copy';
  import Headphones from '@lucide/svelte/icons/headphones';
  import Highlighter from '@lucide/svelte/icons/highlighter';
  import NotebookPen from '@lucide/svelte/icons/notebook-pen';
  import Strikethrough from '@lucide/svelte/icons/strikethrough';
  import Trash from '@lucide/svelte/icons/trash';
  import Underline from '@lucide/svelte/icons/underline';
  import { t } from '../lib/i18n';
  import { colorValue, HIGHLIGHT_COLORS, HIGHLIGHT_STYLES, type HighlightColor } from './highlights';
  import NoteEditor from './NoteEditor.svelte';
  import { settings } from './settings.svelte';
  import { reader } from './state.svelte';

  /** Отступ панели от текста и от краёв окна, px. */
  const GAP = 8;

  const strings = t.reader.highlights;
  const popup = $derived(reader.popup);
  const highlight = $derived.by(() => {
    const id = popup?.highlight;
    return id == null ? null : (reader.highlights.find((h) => h.id === id) ?? null);
  });
  /** Короткий текст (слово, выражение) можно перевести в словаре. */
  const canLookup = $derived.by(() => {
    const text = (highlight?.text ?? popup?.selection?.text ?? '').trim();
    return text.length > 0 && text.length <= 80 && text.split(/\s+/).length <= 5;
  });
  /** Выделенный текст можно сохранить (у PDF — только скопировать). */
  const canSave = $derived(highlight !== null || (popup?.selection?.index ?? null) !== null);
  let width = $state(0);
  let height = $state(0);
  /** Выделение, заметку которого правят: заметку сохраняют и после закрытия панели (щелчок мимо). */
  let noteFor: number | null = null;
  $effect(() => {
    if (popup?.editing && popup.highlight !== null) noteFor = popup.highlight;
  });

  /** Над текстом, если там есть место, иначе под ним; по горизонтали — в пределах окна. */
  const position = $derived.by(() => {
    if (!popup) return null;
    const { anchor } = popup;
    let top = anchor.top - height - GAP;
    if (top < GAP) top = anchor.bottom + GAP;
    if (top + height > innerHeight - GAP) top = Math.max(GAP, innerHeight - height - GAP);
    const left = Math.max(GAP, Math.min((anchor.left + anchor.right - width) / 2, innerWidth - width - GAP));
    return { top, left };
  });

  function pickColor(color: HighlightColor) {
    if (highlight) void reader.updateHighlight(highlight.id, { color });
    else void reader.addHighlight(color);
  }

  function editNote() {
    if (highlight && popup) reader.popup = { ...popup, editing: true };
    else void reader.addHighlight(settings.values.highlightColor, true);
  }

  async function saveNote(note: string) {
    const id = noteFor;
    if (id === null || !(await reader.updateHighlight(id, { note }))) return;
    // Сохранили кнопкой — панель закрывается; щелчком мимо — она уже закрыта (или открыта другая).
    if (reader.popup?.editing && reader.popup.highlight === id) reader.closePopup();
  }

  function readAloud() {
    const selection = popup?.selection;
    if (selection) void reader.speech.startAt(selection.doc, selection.range);
    else if (highlight) void reader.speech.startAtCfi(highlight.position);
    reader.closePopup(true);
  }

  function copy() {
    const text = highlight?.text ?? popup?.selection?.text;
    if (text) navigator.clipboard.writeText(text).catch((err) => console.error('copy', err));
    reader.closePopup(true);
  }
</script>

{#if popup && position}
  <div
    class="highlight-popup"
    class:measuring={width === 0}
    class:editing={popup.editing}
    role="dialog"
    aria-label={strings.label}
    style:top="{position.top}px"
    style:left="{position.left}px"
    bind:clientWidth={width}
    bind:clientHeight={height}
  >
    {#if popup.editing && highlight}
      <NoteEditor value={highlight.note ?? ''} onsave={saveNote} oncancel={() => reader.closePopup()} />
    {:else}
      <div class="row">
        {#if canSave}
          {#each HIGHLIGHT_COLORS as color (color)}
            <button
              class="swatch"
              style:--swatch={colorValue(color)}
              title={strings.colors[color]}
              aria-label={strings.colors[color]}
              aria-pressed={highlight ? highlight.color === color : undefined}
              onclick={() => pickColor(color)}
            ></button>
          {/each}
          <span class="separator"></span>
          <button class="icon-button" title={highlight?.note ? strings.editNote : strings.addNote} aria-label={highlight?.note ? strings.editNote : strings.addNote} onclick={editNote}>
            <NotebookPen size={16} />
          </button>
        {/if}
        {#if canLookup}
          <button class="icon-button" title={t.reader.dictionary.lookup} aria-label={t.reader.dictionary.lookup} onclick={() => reader.lookup()}>
            <BookA size={16} />
          </button>
        {/if}
        <button class="icon-button" title={strings.copy} aria-label={strings.copy} onclick={copy}>
          <Copy size={16} />
        </button>
        {#if reader.speech.available}
          <button class="icon-button" title={t.reader.speech.fromHere} aria-label={t.reader.speech.fromHere} onclick={readAloud}>
            <Headphones size={16} />
          </button>
        {/if}
        {#if highlight}
          <button class="icon-button" title={strings.remove} aria-label={strings.remove} onclick={() => reader.removeHighlight(highlight.id)}>
            <Trash size={16} />
          </button>
        {/if}
      </div>
      {#if highlight}
        <div class="row">
          {#each HIGHLIGHT_STYLES as style (style)}
            <button
              class="icon-button"
              title={strings.styles[style]}
              aria-label={strings.styles[style]}
              aria-pressed={highlight.style === style}
              onclick={() => reader.updateHighlight(highlight.id, { style })}
            >
              {#if style === 'highlight'}
                <Highlighter size={16} />
              {:else if style === 'underline'}
                <Underline size={16} />
              {:else if style === 'strikethrough'}
                <Strikethrough size={16} />
              {:else}
                <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
                  <path d="M6 3v6a6 6 0 0 0 12 0V3" />
                  <path d="M3 20q1.5-2.5 3 0t3 0 3 0 3 0 3 0 3 0" />
                </svg>
              {/if}
            </button>
          {/each}
        </div>
        {#if highlight.note}
          <button class="note" title={strings.editNote} onclick={editNote}>{highlight.note}</button>
        {/if}
      {/if}
    {/if}
  </div>
{/if}

<style>
  .highlight-popup {
    position: fixed;
    z-index: 35;
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-width: min(360px, calc(100vw - 16px));
    padding: 6px;
    border: 1px solid var(--border-strong);
    border-radius: 8px;
    background: var(--panel);
    color: var(--text);
    box-shadow: var(--shadow);
  }

  .highlight-popup.editing {
    width: min(360px, calc(100vw - 16px));
  }

  .measuring {
    visibility: hidden;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .icon-button {
    width: 28px;
    height: 28px;
  }

  .swatch {
    width: 22px;
    height: 22px;
    margin: 0 1px;
    padding: 0;
    border: 1px solid rgb(0 0 0 / 0.15);
    border-radius: 50%;
    background: var(--swatch);
  }

  .swatch:hover {
    transform: scale(1.1);
  }

  .swatch[aria-pressed='true'] {
    box-shadow:
      0 0 0 2px var(--panel),
      0 0 0 4px var(--swatch);
  }

  .separator {
    width: 1px;
    height: 20px;
    margin: 0 2px;
    background: var(--border);
  }

  .note {
    display: -webkit-box;
    max-width: 100%;
    overflow: hidden;
    padding: 4px 6px;
    border: none;
    border-radius: 4px;
    background: var(--surface-alt);
    text-align: left;
    white-space: pre-line;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 6;
    line-clamp: 6;
    font-size: 12px;
    line-height: 1.4;
  }

  .note:hover {
    background: var(--hover);
  }
</style>
