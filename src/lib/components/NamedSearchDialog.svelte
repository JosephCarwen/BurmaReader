<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { onMount } from 'svelte';
  import { errorText } from '../errors';
  import { t } from '../i18n';
  import { searches } from '../state/searches.svelte';
  import { ui, type SearchDialogRequest } from '../state/ui.svelte';

  let { request }: { request: SearchDialogRequest } = $props();

  let dialog: HTMLDialogElement;
  // svelte-ignore state_referenced_locally (начальные значения берутся один раз)
  let name = $state(request.initial.name);
  // svelte-ignore state_referenced_locally
  let query = $state(request.initial.query);
  let error = $state<string | null>(null);
  let busy = $state(false);

  const title = $derived(request.kind === 'saved' ? t.searchDialog.savedTitle : t.searchDialog.virtualTitle);

  onMount(() => dialog.showModal());

  async function save() {
    if (busy) return;
    if (!name.trim()) {
      error = t.searchDialog.invalidName;
      return;
    }
    if (!query.trim()) {
      error = t.searchDialog.invalidQuery;
      return;
    }
    busy = true;
    try {
      const saved = await searches.save(request.kind, name, query, request.previous);
      // Новая виртуальная библиотека сразу выбирается.
      if (request.kind === 'virtual' && request.previous === null) await searches.useVirtual(saved);
      dialog.close();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dialog} class="modal" onclose={() => (ui.searchDialog = null)} aria-labelledby="search-dialog-title">
  <form
    method="dialog"
    onsubmit={(e) => {
      e.preventDefault();
      void save();
    }}
  >
    <header>
      <h2 id="search-dialog-title">{title}</h2>
      <button
        type="button"
        class="icon-button"
        aria-label={t.searchDialog.close}
        title={t.searchDialog.close}
        onclick={() => dialog.close()}
      >
        <X size={16} />
      </button>
    </header>

    <div class="fields">
      <label for="search-dialog-name">{t.searchDialog.name}</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input id="search-dialog-name" class="field" bind:value={name} spellcheck="false" autofocus />
      <label for="search-dialog-query">{t.searchDialog.query}</label>
      <div>
        <textarea id="search-dialog-query" class="field" rows="3" bind:value={query} spellcheck="false"></textarea>
        <p class="hint">{t.searchDialog.queryHint}</p>
      </div>
    </div>

    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}

    <footer>
      <span></span>
      <div class="actions">
        <button type="button" class="button" onclick={() => dialog.close()}>{t.searchDialog.cancel}</button>
        <button type="submit" class="button primary" disabled={busy}>{t.searchDialog.save}</button>
      </div>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(520px, calc(100vw - 32px));
  }

  .fields {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    gap: 10px 12px;
    align-items: start;
    padding: 14px 16px 16px;
  }

  .fields > label {
    padding-top: 6px;
    color: var(--text-muted);
  }

  textarea {
    font-family: Consolas, 'Cascadia Mono', monospace;
    font-size: 12px;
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
