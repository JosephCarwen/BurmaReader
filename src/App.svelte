<script lang="ts">
  import BookTable from './lib/components/BookTable.svelte';
  import CatalogDialog from './lib/components/CatalogDialog.svelte';
  import CoverGrid from './lib/components/CoverGrid.svelte';
  import CustomColumnsDialog from './lib/components/CustomColumnsDialog.svelte';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import DetailsPanel from './lib/components/DetailsPanel.svelte';
  import DeviceFolderDialog from './lib/components/DeviceFolderDialog.svelte';
  import DropOverlay from './lib/components/DropOverlay.svelte';
  import BookMenu from './lib/components/BookMenu.svelte';
  import ExportDialog from './lib/components/ExportDialog.svelte';
  import ShelfDialog from './lib/components/ShelfDialog.svelte';
  import LibraryCheckDialog from './lib/components/LibraryCheckDialog.svelte';
  import MoonImportDialog from './lib/components/MoonImportDialog.svelte';
  import ImportReport from './lib/components/ImportReport.svelte';
  import NamedSearchDialog from './lib/components/NamedSearchDialog.svelte';
  import FilterTree from './lib/components/FilterTree.svelte';
  import SearchBar from './lib/components/SearchBar.svelte';
  import SettingsDialog from './lib/components/SettingsDialog.svelte';
  import StatsDialog from './lib/components/StatsDialog.svelte';
  import Splitter from './lib/components/Splitter.svelte';
  import StatusBar from './lib/components/StatusBar.svelte';
  import Toast from './lib/components/Toast.svelte';
  import Toolbar from './lib/components/Toolbar.svelte';
  import CommandPalette from './lib/components/CommandPalette.svelte';
  import ShortcutsDialog from './lib/components/ShortcutsDialog.svelte';
  import { onWindowKey } from './lib/commands.svelte';
  import { events } from './lib/api';
  import { errorText } from './lib/errors';
  import { onMount } from 'svelte';
  import { t } from './lib/i18n';
  import { customColumns } from './lib/state/custom.svelte';
  import { importer } from './lib/state/importer.svelte';
  import { layout } from './lib/state/layout.svelte';
  import { library } from './lib/state/library.svelte';
  import { ui } from './lib/state/ui.svelte';

  // Книга из Проводника не открылась (открывает её ядро, сообщает сюда).
  onMount(() => {
    const unlisten = events.onOpenFailed((file, error) => ui.notify(t.openWith.failed(file, errorText(error))));
    return () => void unlisten.then((stop) => stop());
  });

  // Свои столбцы — при запуске и после изменений библиотеки (в том числе смены папки).
  $effect(() => {
    void library.dataVersion;
    void customColumns.load();
  });
</script>

<svelte:window onkeydown={onWindowKey} />

<div class="app">
  <Toolbar />
  <SearchBar />

  <main class="workspace">
    {#if layout.leftVisible}
      <aside class="side left" style:width="{layout.leftWidth}px">
        <FilterTree />
      </aside>
      <Splitter side="left" />
    {/if}

    <section class="center">
      {#if library.error}
        <div class="library-error">
          <h2>{t.library.unavailable}</h2>
          <p class="muted path">{library.path}</p>
          <p>{t.errors[library.error.code] ?? t.errors.other}</p>
          <button class="button" onclick={() => (ui.settingsOpen = true)}>
            <FolderOpen size={16} />
            {t.library.choose}
          </button>
        </div>
      {:else if layout.viewMode === 'table'}
        <BookTable />
      {:else}
        <CoverGrid />
      {/if}
    </section>

    {#if layout.rightVisible}
      <Splitter side="right" />
      <aside class="side right" style:width="{layout.rightWidth}px">
        <DetailsPanel />
      </aside>
    {/if}
  </main>

  <StatusBar />
</div>

{#if ui.settingsOpen}
  <SettingsDialog />
{/if}
{#if importer.reportOpen}
  <ImportReport />
{/if}
{#if ui.catalog}
  {#key ui.catalog}
    <CatalogDialog category={ui.catalog.category} item={ui.catalog.item} />
  {/key}
{/if}
{#if ui.customColumnsOpen}
  <CustomColumnsDialog />
{/if}
{#if ui.exportRequest}
  {#key ui.exportRequest}
    <ExportDialog request={ui.exportRequest} />
  {/key}
{/if}
{#if ui.checkOpen}
  <LibraryCheckDialog />
{/if}
{#if ui.statsOpen}
  <StatsDialog />
{/if}
{#if ui.moonBackup}
  {#key ui.moonBackup}
    <MoonImportDialog path={ui.moonBackup} />
  {/key}
{/if}
{#if ui.searchDialog}
  {#key ui.searchDialog}
    <NamedSearchDialog request={ui.searchDialog} />
  {/key}
{/if}
{#if ui.shelfDialog}
  {#key ui.shelfDialog}
    <ShelfDialog request={ui.shelfDialog} />
  {/key}
{/if}
{#if ui.deviceFolder}
  {#key ui.deviceFolder}
    <DeviceFolderDialog request={ui.deviceFolder} />
  {/key}
{/if}
{#if ui.paletteOpen}
  <CommandPalette />
{/if}
{#if ui.shortcutsOpen}
  <ShortcutsDialog />
{/if}
{#if ui.bookMenu}
  {#key ui.bookMenu}
    <BookMenu request={ui.bookMenu} />
  {/key}
{/if}
<!-- Редакторы загружаются отдельным чанком при первом открытии: запуск их не ждёт. -->
{#if ui.editor}
  {#key ui.editor}
    {#if ui.editor.kind === 'single'}
      {#await import('./lib/components/MetadataEditor.svelte') then { default: MetadataEditor }}
        <MetadataEditor id={ui.editor.id} index={ui.editor.index} />
      {/await}
    {:else}
      {#await import('./lib/components/BulkEditor.svelte') then { default: BulkEditor }}
        <BulkEditor ids={ui.editor.ids} />
      {/await}
    {/if}
  {/key}
{/if}
<DropOverlay />
<Toast />

<style>
  .app {
    display: grid;
    grid-template-rows: auto auto minmax(0, 1fr) auto;
    height: 100%;
  }

  .workspace {
    display: flex;
    min-height: 0;
    border-top: 1px solid var(--border);
  }

  .side {
    flex: none;
    min-width: 0;
    overflow: hidden;
    background: var(--panel);
  }

  .center {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    background: var(--surface);
  }

  .library-error {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    height: 100%;
    padding: 24px;
    text-align: center;
  }

  .library-error h2 {
    font-size: 16px;
  }

  .library-error .path {
    max-width: 100%;
    overflow-wrap: anywhere;
    user-select: text;
  }
</style>
