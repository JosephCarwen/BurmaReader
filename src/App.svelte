<script lang="ts">
  import BookTable from './lib/components/BookTable.svelte';
  import CoverGrid from './lib/components/CoverGrid.svelte';
  import DetailsPanel from './lib/components/DetailsPanel.svelte';
  import FilterTree from './lib/components/FilterTree.svelte';
  import SearchBar from './lib/components/SearchBar.svelte';
  import SettingsDialog from './lib/components/SettingsDialog.svelte';
  import Splitter from './lib/components/Splitter.svelte';
  import StatusBar from './lib/components/StatusBar.svelte';
  import Toast from './lib/components/Toast.svelte';
  import Toolbar from './lib/components/Toolbar.svelte';
  import { layout } from './lib/state/layout.svelte';
  import { ui } from './lib/state/ui.svelte';
</script>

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
      {#if layout.viewMode === 'table'}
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
</style>
