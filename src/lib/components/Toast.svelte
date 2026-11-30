<script lang="ts">
  import { fade } from 'svelte/transition';
  import { ui } from '../state/ui.svelte';
</script>

{#if ui.toast}
  <div class="toast" role="status" transition:fade={{ duration: 120 }}>{ui.toast}</div>
{/if}

<style>
  .toast {
    position: fixed;
    bottom: 44px;
    left: 50%;
    z-index: 50;
    max-width: 60vw;
    padding: 8px 14px;
    border-radius: var(--radius);
    background: var(--text);
    color: var(--bg);
    box-shadow: var(--shadow);
    transform: translateX(-50%);
    pointer-events: none;
  }
</style>
