<script lang="ts">
  import { t } from '../i18n';
  import { library } from '../state/library.svelte';

  /** Отступ сверху (под шапкой таблицы). */
  let { top = 0 }: { top?: number } = $props();
</script>

{#if library.loaded && library.total === 0 && !library.error}
  <div class="empty" style:top="{top}px">
    {#if library.appliedQuery}
      <p>{t.table.nothingFound}</p>
      <button class="button" onclick={() => void library.search('')}>{t.table.resetSearch}</button>
    {:else}
      <p>{t.table.empty}</p>
    {/if}
  </div>
{/if}

<style>
  .empty {
    position: absolute;
    right: 0;
    bottom: 0;
    left: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    padding: 24px;
    color: var(--text-muted);
    text-align: center;
  }

  .button {
    color: var(--text);
  }
</style>
