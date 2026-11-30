<script lang="ts">
  import { onMount } from 'svelte';
  import { t } from '../i18n';
  import { importer } from '../state/importer.svelte';

  let dialog: HTMLDialogElement;
  const errors = $derived(importer.last?.errors ?? []);

  onMount(() => dialog.showModal());
</script>

<dialog bind:this={dialog} onclose={() => (importer.reportOpen = false)} aria-labelledby="import-report-title">
  <form method="dialog">
    <header>
      <h2 id="import-report-title">{t.import.reportTitle}</h2>
    </header>
    <ul class="list">
      {#each errors as error, i (i)}
        <li>
          <div class="path" title={error.path}>{error.path}</div>
          <div class="reason">{t.errors[error.code] ?? t.errors.other}</div>
          <div class="detail muted">{error.detail}</div>
        </li>
      {/each}
    </ul>
    <footer>
      <button class="button primary">{t.import.reportClose}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(640px, calc(100vw - 48px));
    padding: 0;
    border: 1px solid var(--border-strong);
    border-radius: 10px;
    background: var(--surface);
    color: var(--text);
    box-shadow: var(--shadow);
  }

  dialog::backdrop {
    background: rgb(0 0 0 / 0.35);
  }

  header,
  footer {
    display: flex;
    align-items: center;
    padding: 12px 16px;
  }

  header {
    border-bottom: 1px solid var(--border);
  }

  footer {
    justify-content: flex-end;
    border-top: 1px solid var(--border);
  }

  h2 {
    font-size: 15px;
    font-weight: 600;
  }

  .list {
    max-height: 50vh;
    overflow: auto;
    padding: 4px 16px;
    user-select: text;
  }

  li {
    padding: 8px 0;
    border-bottom: 1px solid var(--border);
  }

  li:last-child {
    border-bottom: none;
  }

  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
  }

  .detail {
    font-size: 12px;
    font-family: Consolas, 'Cascadia Mono', monospace;
  }
</style>
