<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { onMount } from 'svelte';
  import { api } from '../api';
  import { errorText } from '../errors';
  import { t } from '../i18n';
  import { jobs } from '../state/jobs.svelte';
  import { ui, type ShelfDialogRequest } from '../state/ui.svelte';

  /** Новая полка; книги из запроса сразу кладутся на неё. */
  let { request }: { request: ShelfDialogRequest } = $props();

  let dialog: HTMLDialogElement;
  let name = $state('');
  let error = $state<string | null>(null);
  let busy = $state(false);

  onMount(() => dialog.showModal());

  async function create() {
    const value = name.replace(/\s+/g, ' ').trim();
    if (busy || !value) return;
    busy = true;
    error = null;
    try {
      const created = await api.createShelf(value);
      const books = request.books;
      if (books.length > 0) {
        const job = await jobs.wait(await api.updateBooks(books, { addShelves: [created] }));
        if (job.state === 'failed') {
          error = errorText(job.error);
          return;
        }
        ui.notify(t.shelves.createdWith(created, books.length));
      } else {
        ui.notify(t.shelves.created(created));
      }
      dialog.close();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dialog} class="modal" onclose={() => (ui.shelfDialog = null)} aria-labelledby="shelf-dialog-title">
  <form
    method="dialog"
    onsubmit={(e) => {
      e.preventDefault();
      void create();
    }}
  >
    <header>
      <h2 id="shelf-dialog-title">{t.shelves.createTitle}</h2>
      <button type="button" class="icon-button" aria-label={t.shelves.cancel} title={t.shelves.cancel} onclick={() => dialog.close()}>
        <X size={16} />
      </button>
    </header>

    <div class="fields">
      <label for="shelf-dialog-name">{t.shelves.name}</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input id="shelf-dialog-name" class="field" bind:value={name} spellcheck="false" maxlength="200" autofocus />
    </div>

    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}

    <footer>
      <span></span>
      <div class="actions">
        <button type="button" class="button" onclick={() => dialog.close()}>{t.shelves.cancel}</button>
        <button type="submit" class="button primary" disabled={busy || !name.trim()}>{t.shelves.createButton}</button>
      </div>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(420px, calc(100vw - 32px));
  }

  .fields {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    gap: 10px 12px;
    align-items: center;
    padding: 14px 16px 16px;
  }

  .fields > label {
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
