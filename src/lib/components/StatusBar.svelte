<script lang="ts">
  import LayoutGrid from '@lucide/svelte/icons/layout-grid';
  import Moon from '@lucide/svelte/icons/moon';
  import PanelLeft from '@lucide/svelte/icons/panel-left';
  import PanelRight from '@lucide/svelte/icons/panel-right';
  import Sun from '@lucide/svelte/icons/sun';
  import Table from '@lucide/svelte/icons/table';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import X from '@lucide/svelte/icons/x';
  import { t } from '../i18n';
  import { importer } from '../state/importer.svelte';
  import { jobs, progressText } from '../state/jobs.svelte';
  import { layout } from '../state/layout.svelte';
  import { library } from '../state/library.svelte';
  import { theme } from '../state/theme.svelte';
  import { appUpdate } from '../state/update.svelte';
  import Download from '@lucide/svelte/icons/download';

  const dark = $derived(theme.effective === 'dark');
  const progress = $derived(importer.progress);
  const percent = $derived(progress && progress.total > 0 ? (progress.processed / progress.total) * 100 : 0);
  const failedCount = $derived(importer.last?.errors.length ?? 0);
  const job = $derived(jobs.running ?? jobs.active[0] ?? null);
  const jobPercent = $derived(job && job.total > 0 ? (job.done / job.total) * 100 : 0);
</script>

<footer class="statusbar">
  <span>
    {library.appliedQuery ? t.status.found(library.total, library.libraryTotal) : t.status.total(library.total)}
  </span>
  {#if library.selected.size > 0}
    <span class="sep">·</span>
    <span>{t.status.selected(library.selected.size)}</span>
  {/if}
  {#if library.virtualLibrary}
    <span class="sep">·</span>
    <span>{t.virtualLibrary.status(library.virtualLibrary)}</span>
  {/if}

  {#if importer.running}
    <div class="import" role="status">
      <span>{progress && !progress.scanning ? t.import.progress(progress.processed, progress.total) : t.import.scanning}</span>
      <div class="bar" aria-hidden="true"><div class="fill" style:width="{percent}%"></div></div>
      <button class="icon-button" title={t.import.cancel} aria-label={t.import.cancel} onclick={() => importer.cancel()}>
        <X size={14} />
      </button>
    </div>
  {:else if failedCount > 0}
    <button class="icon-button errors" onclick={() => (importer.reportOpen = true)}>
      <TriangleAlert size={14} />
      <span>{t.import.errorsButton(failedCount)}</span>
    </button>
  {/if}

  {#if job}
    <div class="import" role="status">
      <span>{progressText(job)}</span>
      <div class="bar" aria-hidden="true"><div class="fill" style:width="{jobPercent}%"></div></div>
      {#if jobs.active.length > 1}
        <span class="queued">{t.jobs.queued(jobs.active.length - 1)}</span>
      {/if}
      <button class="icon-button" title={t.jobs.cancel} aria-label={t.jobs.cancel} onclick={() => jobs.cancel(job.id)}>
        <X size={14} />
      </button>
    </div>
  {/if}

  <div class="spacer"></div>

  {#if appUpdate.info}
    {#if appUpdate.installing}
      <span class="update" role="status">
        {appUpdate.progress === null ? t.update.downloading : t.update.progress(Math.round(appUpdate.progress * 100))}
      </span>
    {:else}
      <button class="icon-button update" title={appUpdate.info.notes ?? undefined} onclick={() => void appUpdate.install()}>
        <Download size={14} />
        <span>{t.update.available(appUpdate.info.version)}</span>
      </button>
    {/if}
  {/if}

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

  .import {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: 12px;
    color: var(--text);
  }

  .bar {
    width: 140px;
    height: 6px;
    overflow: hidden;
    border-radius: 3px;
    background: var(--border);
  }

  .fill {
    height: 100%;
    background: var(--accent);
    transition: width 0.15s linear;
  }

  .queued {
    color: var(--text-muted);
  }

  .errors {
    margin-left: 12px;
    padding: 0 6px;
    color: var(--icon-remove);
    font-size: 12px;
  }

  .sep {
    padding: 0 2px;
  }

  .update {
    margin-right: 8px;
    padding: 0 6px;
    color: var(--accent);
    font-size: 12px;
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
