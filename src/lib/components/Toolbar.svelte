<script lang="ts">
  import BookOpen from '@lucide/svelte/icons/book-open';
  import BookPlus from '@lucide/svelte/icons/book-plus';
  import Settings from '@lucide/svelte/icons/settings';
  import SquarePen from '@lucide/svelte/icons/square-pen';
  import Trash from '@lucide/svelte/icons/trash';
  import { actions } from '../actions';
  import { t } from '../i18n';
  import { library } from '../state/library.svelte';

  const ICON = { size: 28, strokeWidth: 1.6 };
  const noSelection = $derived(library.selected.size === 0);
</script>

<header class="toolbar" role="toolbar" aria-label={t.toolbar.label}>
  <button class="tool add" title={t.toolbar.addHint} onclick={actions.add}>
    <BookPlus {...ICON} />
    <span>{t.toolbar.add}</span>
  </button>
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
