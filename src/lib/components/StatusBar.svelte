<script lang="ts">
  import LayoutGrid from '@lucide/svelte/icons/layout-grid';
  import Moon from '@lucide/svelte/icons/moon';
  import PanelLeft from '@lucide/svelte/icons/panel-left';
  import PanelRight from '@lucide/svelte/icons/panel-right';
  import Sun from '@lucide/svelte/icons/sun';
  import Table from '@lucide/svelte/icons/table';
  import { t } from '../i18n';
  import { layout } from '../state/layout.svelte';
  import { library } from '../state/library.svelte';
  import { theme } from '../state/theme.svelte';

  const dark = $derived(theme.effective === 'dark');
</script>

<footer class="statusbar">
  <span>{t.status.total(library.total)}</span>
  {#if library.selected.size > 0}
    <span class="sep">·</span>
    <span>{t.status.selected(library.selected.size)}</span>
  {/if}

  <div class="spacer"></div>

  <button
    class="icon-button"
    aria-pressed={layout.leftVisible}
    title={t.status.toggleFilters}
    aria-label={t.status.toggleFilters}
    onclick={() => layout.toggleLeft()}
  >
    <PanelLeft size={16} />
  </button>
  <button
    class="icon-button"
    aria-pressed={layout.rightVisible}
    title={t.status.toggleDetails}
    aria-label={t.status.toggleDetails}
    onclick={() => layout.toggleRight()}
  >
    <PanelRight size={16} />
  </button>

  <div class="divider"></div>

  <div class="segmented" role="group" aria-label={t.status.view}>
    <button
      class="icon-button"
      aria-pressed={layout.viewMode === 'table'}
      title={t.status.viewTableHint}
      onclick={() => layout.setViewMode('table')}
    >
      <Table size={15} />
      <span>{t.status.viewTable}</span>
    </button>
    <button
      class="icon-button"
      aria-pressed={layout.viewMode === 'grid'}
      title={t.status.viewGridHint}
      onclick={() => layout.setViewMode('grid')}
    >
      <LayoutGrid size={15} />
      <span>{t.status.viewGrid}</span>
    </button>
  </div>

  <div class="divider"></div>

  <button
    class="icon-button"
    title={dark ? t.status.themeToLight : t.status.themeToDark}
    aria-label={dark ? t.status.themeToLight : t.status.themeToDark}
    onclick={() => theme.toggle()}
  >
    {#if dark}<Sun size={16} />{:else}<Moon size={16} />{/if}
  </button>
</footer>

<style>
  .statusbar {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 30px;
    padding: 0 6px 0 10px;
    border-top: 1px solid var(--border);
    background: var(--panel);
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .sep {
    padding: 0 2px;
  }

  .spacer {
    flex: 1;
  }

  .divider {
    width: 1px;
    height: 16px;
    margin: 0 4px;
    background: var(--border);
  }

  .segmented {
    display: flex;
    gap: 2px;
  }

  .segmented .icon-button {
    padding: 0 7px;
    font-size: 12px;
  }
</style>
