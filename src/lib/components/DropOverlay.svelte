<script lang="ts">
  import BookPlus from '@lucide/svelte/icons/book-plus';
  import { fade } from 'svelte/transition';
  import { t } from '../i18n';
  import { importer } from '../state/importer.svelte';
</script>

{#if importer.dragging}
  <div class="overlay" transition:fade={{ duration: 100 }}>
    <div class="box">
      <BookPlus size={40} strokeWidth={1.5} />
      <div class="hint">{t.import.dropHint}</div>
      <div class="muted">{t.import.dropFormats}</div>
    </div>
  </div>
{/if}

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 60;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 0.25);
    pointer-events: none;
  }

  .box {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 28px 40px;
    border: 2px dashed var(--accent);
    border-radius: 12px;
    background: var(--surface);
    color: var(--accent);
    box-shadow: var(--shadow);
  }

  .hint {
    font-size: 16px;
    font-weight: 600;
    color: var(--text);
  }
</style>
