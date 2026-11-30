<script lang="ts">
  import BookOpen from '@lucide/svelte/icons/book-open';
  import BookPlus from '@lucide/svelte/icons/book-plus';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import FilePlus from '@lucide/svelte/icons/file-plus';
  import FolderPlus from '@lucide/svelte/icons/folder-plus';
  import Settings from '@lucide/svelte/icons/settings';
  import SquarePen from '@lucide/svelte/icons/square-pen';
  import Trash from '@lucide/svelte/icons/trash';
  import { actions } from '../actions';
  import { t } from '../i18n';
  import { library } from '../state/library.svelte';

  const ICON = { size: 28, strokeWidth: 1.6 };
  const noSelection = $derived(library.selected.size === 0);
  let menuOpen = $state(false);
  let addGroup: HTMLDivElement;

  function closeOnOutside(e: MouseEvent) {
    if (menuOpen && !addGroup.contains(e.target as Node)) menuOpen = false;
  }

  function choose(action: () => void) {
    menuOpen = false;
    action();
  }
</script>

<svelte:window onmousedown={closeOnOutside} onkeydown={(e) => e.key === 'Escape' && (menuOpen = false)} />

<header class="toolbar" role="toolbar" aria-label={t.toolbar.label}>
  <div class="split" bind:this={addGroup}>
    <button class="tool add" title={t.toolbar.addHint} onclick={actions.add}>
      <BookPlus {...ICON} />
      <span>{t.toolbar.add}</span>
    </button>
    <button
      class="menu-toggle"
      title={t.toolbar.addMenu}
      aria-label={t.toolbar.addMenu}
      aria-haspopup="menu"
      aria-expanded={menuOpen}
      onclick={() => (menuOpen = !menuOpen)}
    >
      <ChevronDown size={14} />
    </button>
    {#if menuOpen}
      <div class="menu" role="menu">
        <button role="menuitem" onclick={() => choose(actions.add)}>
          <FilePlus size={16} />
          {t.toolbar.addFiles}
        </button>
        <button role="menuitem" onclick={() => choose(actions.addFolder)}>
          <FolderPlus size={16} />
          {t.toolbar.addFolder}
        </button>
      </div>
    {/if}
  </div>
  <button class="tool edit" title={t.toolbar.editHint} disabled={noSelection} onclick={actions.edit}>
    <SquarePen {...ICON} />
    <span>{t.toolbar.edit}</span>
  </button>
  <button class="tool read" title={t.toolbar.readHint} disabled={noSelection} onclick={actions.read}>
    <BookOpen {...ICON} />
    <span>{t.toolbar.read}</span>
  </button>
  <button class="tool remove" title={t.toolbar.removeHint} disabled={noSelection} onclick={actions.remove}>
    <Trash {...ICON} />
    <span>{t.toolbar.remove}</span>
  </button>

  <div class="spacer"></div>

  <button class="tool settings" title={t.toolbar.settingsHint} onclick={actions.settings}>
    <Settings {...ICON} />
    <span>{t.toolbar.settings}</span>
  </button>
</header>

<style>
  .toolbar {
    display: flex;
    align-items: stretch;
    gap: 2px;
    padding: 4px 8px;
    background: var(--panel);
  }

  .spacer {
    flex: 1;
  }

  .split {
    position: relative;
    display: flex;
  }

  .split .tool {
    border-top-right-radius: 0;
    border-bottom-right-radius: 0;
  }

  .menu-toggle {
    display: flex;
    align-items: flex-end;
    padding: 0 3px 8px;
    border: 1px solid transparent;
    border-left: none;
    border-radius: 0 var(--radius) var(--radius) 0;
    background: transparent;
    color: var(--text-muted);
  }

  .menu-toggle:hover,
  .split:hover .tool,
  .split:hover .menu-toggle {
    background: var(--hover);
    border-color: var(--border);
  }

  .menu {
    position: absolute;
    top: calc(100% + 2px);
    left: 0;
    z-index: 30;
    min-width: 230px;
    padding: 4px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .menu button {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 6px 10px;
    border: none;
    border-radius: 4px;
    background: transparent;
    text-align: left;
    white-space: nowrap;
  }

  .menu button:hover {
    background: var(--selected);
    color: var(--selected-text);
  }

  .tool {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 3px;
    min-width: 76px;
    padding: 5px 10px 4px;
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: transparent;
    white-space: nowrap;
  }

  .tool:hover:not(:disabled) {
    background: var(--hover);
    border-color: var(--border);
  }

  .tool:active:not(:disabled) {
    background: var(--pressed);
  }

  .tool:disabled {
    opacity: 0.45;
  }

  .tool span {
    font-size: 12px;
  }

  .add {
    color: var(--icon-add);
  }
  .edit {
    color: var(--icon-edit);
  }
  .read {
    color: var(--icon-read);
  }
  .remove {
    color: var(--icon-remove);
  }
  .settings {
    color: var(--icon-settings);
  }

  .tool span {
    color: var(--text);
  }
</style>
