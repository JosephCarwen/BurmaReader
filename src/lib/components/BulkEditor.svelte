<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { onMount } from 'svelte';
  import { api, type BulkChanges } from '../api';
  import { errorText } from '../errors';
  import { fmt, t } from '../i18n';
  import { filters } from '../state/filters.svelte';
  import { ui } from '../state/ui.svelte';
  import SuggestInput from './SuggestInput.svelte';

  /** id книг в порядке списка: в этом порядке они нумеруются в серии. */
  let { ids }: { ids: number[] } = $props();

  let dialog: HTMLDialogElement;
  let authors = $state('');
  let series = $state('');
  let clearSeries = $state(false);
  let numbered = $state(false);
  let seriesStart = $state('1');
  /** -1 — не менять. */
  let rating = $state(-1);
  let addTags = $state('');
  let removeTags = $state('');
  let publisher = $state('');
  let clearPublisher = $state(false);
  let language = $state('');
  let error = $state<string | null>(null);
  let busy = $state(false);

  onMount(() => dialog.showModal());

  const clean = (s: string) => s.replace(/\s+/g, ' ').trim();
  const list = (s: string, separator: string) => s.split(separator).map(clean).filter(Boolean);

  function changes(): BulkChanges | string {
    const c: BulkChanges = {};
    const names = list(authors, '&');
    if (names.length > 0) c.authors = names;
    if (clearSeries) c.series = null;
    else if (clean(series)) {
      c.series = clean(series);
      if (numbered) {
        const start = Number(seriesStart.trim().replace(',', '.'));
        if (!seriesStart.trim() || !Number.isFinite(start) || start < 0) return t.editor.invalid.seriesStart;
        c.seriesStart = start;
      }
    }
    if (rating >= 0) c.rating = rating;
    const add = list(addTags, ',');
    if (add.length > 0) c.addTags = add;
    const remove = list(removeTags, ',');
    if (remove.length > 0) c.removeTags = remove;
    if (clearPublisher) c.publisher = null;
    else if (clean(publisher)) c.publisher = clean(publisher);
    if (clean(language)) c.language = clean(language);
    return c;
  }

  async function save() {
    if (busy) return;
    const c = changes();
    if (typeof c === 'string') {
      error = c;
      return;
    }
    if (Object.keys(c).length === 0) {
      dialog.close();
      return;
    }
    busy = true;
    try {
      const result = await api.updateBooks(ids, c);
      if (result.notMoved > 0) ui.notify(t.editor.notMoved(result.notMoved), 6000);
      dialog.close();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dialog} class="modal" onclose={() => (ui.editor = null)} aria-labelledby="bulk-title">
  <form
    method="dialog"
    onsubmit={(e) => {
      e.preventDefault();
      void save();
    }}
  >
    <header>
      <h2 id="bulk-title">{t.editor.bulkTitle(ids.length)}</h2>
      <button type="button" class="icon-button" aria-label={t.editor.close} title={t.editor.close} onclick={() => dialog.close()}>
        <X size={16} />
      </button>
    </header>

    <div class="fields">
      <p class="hint wide">{t.editor.bulk.hint}</p>

      <label for="bulk-authors">{t.editor.fields.authors}</label>
      <div>
        <SuggestInput id="bulk-authors" bind:value={authors} options={filters.names.authors} separator="&" />
        <p class="hint">{t.editor.authorsHint}</p>
      </div>

      <label for="bulk-series">{t.editor.fields.series}</label>
      <div class="stack">
        <div class:disabled={clearSeries}>
          <SuggestInput id="bulk-series" bind:value={series} options={filters.names.series} />
        </div>
        <div class="options">
          <label class="check">
            <input type="checkbox" bind:checked={numbered} disabled={clearSeries || !clean(series)} />
            {t.editor.bulk.numberFrom}
          </label>
          <input
            class="field short"
            inputmode="decimal"
            aria-label={t.editor.bulk.numberFrom}
            bind:value={seriesStart}
            disabled={!numbered || clearSeries || !clean(series)}
          />
          <label class="check">
            <input type="checkbox" bind:checked={clearSeries} />
            {t.editor.bulk.clearSeries}
          </label>
        </div>
      </div>

      <label for="bulk-rating">{t.editor.fields.rating}</label>
      <select id="bulk-rating" class="field" bind:value={rating}>
        <option value={-1}>{t.editor.bulk.ratingKeep}</option>
        <option value={0}>{t.editor.ratingClear}</option>
        {#each [5, 4, 3, 2, 1] as n (n)}
          <option value={n}>{fmt.stars(n)}</option>
        {/each}
      </select>

      <label for="bulk-add-tags">{t.editor.bulk.addTags}</label>
      <SuggestInput id="bulk-add-tags" bind:value={addTags} options={filters.names.tags} separator="," />

      <label for="bulk-remove-tags">{t.editor.bulk.removeTags}</label>
      <div>
        <SuggestInput id="bulk-remove-tags" bind:value={removeTags} options={filters.names.tags} separator="," />
        <p class="hint">{t.editor.tagsHint}</p>
      </div>

      <label for="bulk-publisher">{t.editor.fields.publisher}</label>
      <div class="options">
        <input id="bulk-publisher" class="field" bind:value={publisher} disabled={clearPublisher} spellcheck="false" />
        <label class="check">
          <input type="checkbox" bind:checked={clearPublisher} />
          {t.editor.bulk.clearPublisher}
        </label>
      </div>

      <label for="bulk-language">{t.editor.fields.language}</label>
      <input id="bulk-language" class="field short" bind:value={language} spellcheck="false" />
    </div>

    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}

    <footer>
      <span></span>
      <div class="actions">
        <button type="button" class="button" onclick={() => dialog.close()}>{t.editor.cancel}</button>
        <button type="submit" class="button primary" disabled={busy}>{t.editor.save}</button>
      </div>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(600px, calc(100vw - 32px));
  }

  .fields {
    display: grid;
    grid-template-columns: 124px minmax(0, 1fr);
    gap: 10px 12px;
    align-items: start;
    padding: 14px 16px 16px;
    overflow: auto;
  }

  .fields > label {
    padding-top: 6px;
    color: var(--text-muted);
  }

  .wide {
    grid-column: 1 / -1;
    margin: 0 0 2px;
  }

  .stack {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .disabled {
    opacity: 0.5;
    pointer-events: none;
  }

  .options {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .options .field:not(.short) {
    flex: 1;
  }

  .check {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 6px;
  }

  .short {
    flex: none;
    width: 72px;
  }

  select.field {
    width: auto;
    min-width: 180px;
  }

  .field:disabled {
    opacity: 0.5;
  }

  .hint {
    margin-top: 3px;
    font-size: 11px;
    color: var(--text-muted);
  }

  .error {
    padding: 0 16px 10px;
    color: var(--icon-remove);
  }

  .actions {
    display: flex;
    gap: 8px;
  }
</style>
