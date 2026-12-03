<script lang="ts">
  import BookOpen from '@lucide/svelte/icons/book-open';
  import BookPlus from '@lucide/svelte/icons/book-plus';
  import ChartColumn from '@lucide/svelte/icons/chart-column';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import Combine from '@lucide/svelte/icons/combine';
  import CopySearch from '@lucide/svelte/icons/search';
  import FilePlus from '@lucide/svelte/icons/file-plus';
  import FileSpreadsheet from '@lucide/svelte/icons/file-spreadsheet';
  import FolderDown from '@lucide/svelte/icons/folder-down';
  import HardDriveDownload from '@lucide/svelte/icons/hard-drive-download';
  import FolderCog from '@lucide/svelte/icons/folder-cog';
  import FolderPlus from '@lucide/svelte/icons/folder-plus';
  import Settings from '@lucide/svelte/icons/settings';
  import Smartphone from '@lucide/svelte/icons/smartphone';
  import SquarePen from '@lucide/svelte/icons/square-pen';
  import Tablet from '@lucide/svelte/icons/tablet';
  import Trash from '@lucide/svelte/icons/trash';
  import Usb from '@lucide/svelte/icons/usb';
  import { untrack } from 'svelte';
  import { actions } from '../actions';
  import type { Device, DeviceStorage } from '../api';
  import { fmt, t } from '../i18n';
  import { deviceLabel, devices } from '../state/devices.svelte';
  import { library } from '../state/library.svelte';
  import { ui } from '../state/ui.svelte';

  const ICON = { size: 28, strokeWidth: 1.6 };
  const noSelection = $derived(library.selected.size === 0);
  const empty = $derived(library.total === 0);
  type Menu = 'add' | 'edit' | 'read' | 'save' | 'device';
  /** Открытое выпадающее меню кнопки. */
  let menuOpen = $state<Menu | null>(null);
  let addGroup: HTMLDivElement;
  let editGroup: HTMLDivElement;
  let readGroup: HTMLDivElement;
  let saveGroup: HTMLDivElement;
  let deviceGroup: HTMLDivElement;

  function closeOnOutside(e: MouseEvent) {
    if (menuOpen === null) return;
    const group = { add: addGroup, edit: editGroup, read: readGroup, save: saveGroup, device: deviceGroup }[menuOpen];
    if (!group.contains(e.target as Node)) menuOpen = null;
  }

  function choose(action: () => void) {
    menuOpen = null;
    action();
  }

  function toggle(menu: Menu) {
    menuOpen = menuOpen === menu ? null : menu;
    // Список устройств — при каждом открытии меню: телефон мог открыть память после разблокировки.
    if (menuOpen === 'device') void devices.refresh();
  }

  // Меню устройств по просьбе «На устройство» (несколько устройств или ни одного) и меню книги.
  $effect(() => {
    if (devices.menuRequest === 0) return;
    untrack(() => {
      menuOpen = 'device';
      void devices.refresh();
    });
  });

  async function sendTo(device: Device, storage: DeviceStorage) {
    await devices.send(await library.selectedInListOrder(), device, storage.id, device.folder);
  }

  function storageLabel(device: Device, storage: DeviceStorage): string {
    const name = deviceLabel(device);
    return device.storages.length > 1 && storage.name ? `${name} — ${storage.name}` : name;
  }
</script>

<svelte:window onmousedown={closeOnOutside} onkeydown={(e) => e.key === 'Escape' && (menuOpen = null)} />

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
      aria-expanded={menuOpen === 'add'}
      onclick={() => toggle('add')}
    >
      <ChevronDown size={14} />
    </button>
    {#if menuOpen === 'add'}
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
  <div class="split" bind:this={editGroup}>
    <button class="tool edit" title={t.toolbar.editHint} disabled={noSelection} onclick={actions.edit}>
      <SquarePen {...ICON} />
      <span>{t.toolbar.edit}</span>
    </button>
    <button
      class="menu-toggle"
      title={t.toolbar.editMenu}
      aria-label={t.toolbar.editMenu}
      aria-haspopup="menu"
      aria-expanded={menuOpen === 'edit'}
      onclick={() => toggle('edit')}
    >
      <ChevronDown size={14} />
    </button>
    {#if menuOpen === 'edit'}
      <div class="menu" role="menu">
        <button role="menuitem" disabled={library.selected.size < 2} onclick={() => choose(() => void actions.merge())}>
          <Combine size={16} />
          {t.merge.action}
        </button>
        <button role="menuitem" onclick={() => choose(() => actions.findDuplicates())}>
          <CopySearch size={16} />
          {t.merge.findDuplicates}
        </button>
        <button role="menuitem" onclick={() => choose(() => actions.findDuplicates(true))}>
          <CopySearch size={16} />
          {t.merge.findTitleDuplicates}
        </button>
      </div>
    {/if}
  </div>
  <div class="split" bind:this={readGroup}>
    <button class="tool read" title={t.toolbar.readHint} disabled={noSelection} onclick={actions.read}>
      <BookOpen {...ICON} />
      <span>{t.toolbar.read}</span>
    </button>
    <button
      class="menu-toggle"
      title={t.toolbar.readMenu}
      aria-label={t.toolbar.readMenu}
      aria-haspopup="menu"
      aria-expanded={menuOpen === 'read'}
      onclick={() => toggle('read')}
    >
      <ChevronDown size={14} />
    </button>
    {#if menuOpen === 'read'}
      <div class="menu" role="menu">
        <button role="menuitem" onclick={() => choose(actions.stats)}>
          <ChartColumn size={16} />
          {t.stats.open}
        </button>
        <button role="menuitem" onclick={() => choose(() => void actions.moonImport())}>
          <Smartphone size={16} />
          {t.moon.open}
        </button>
      </div>
    {/if}
  </div>
  <div class="split" bind:this={saveGroup}>
    <button class="tool save" title={t.toolbar.saveHint} disabled={empty} onclick={() => void actions.exportBooks()}>
      <HardDriveDownload {...ICON} />
      <span>{t.toolbar.save}</span>
    </button>
    <button
      class="menu-toggle"
      title={t.toolbar.saveMenu}
      aria-label={t.toolbar.saveMenu}
      aria-haspopup="menu"
      aria-expanded={menuOpen === 'save'}
      disabled={empty}
      onclick={() => toggle('save')}
    >
      <ChevronDown size={14} />
    </button>
    {#if menuOpen === 'save'}
      <div class="menu" role="menu">
        <button role="menuitem" onclick={() => choose(() => void actions.exportBooks())}>
          <FolderDown size={16} />
          {t.toolbar.saveFiles}
        </button>
        <button role="menuitem" onclick={() => choose(() => void actions.exportCsv())}>
          <FileSpreadsheet size={16} />
          {t.toolbar.saveCsv}
        </button>
      </div>
    {/if}
  </div>
  <div class="split" bind:this={deviceGroup}>
    <button class="tool device" title={t.toolbar.deviceHint} disabled={noSelection} onclick={() => void actions.sendToDevice()}>
      <Usb {...ICON} />
      <span>{t.toolbar.device}</span>
    </button>
    <button
      class="menu-toggle"
      title={t.toolbar.deviceMenu}
      aria-label={t.toolbar.deviceMenu}
      aria-haspopup="menu"
      aria-expanded={menuOpen === 'device'}
      onclick={() => toggle('device')}
    >
      <ChevronDown size={14} />
    </button>
    {#if menuOpen === 'device'}
      <div class="menu devices" role="menu">
        {#if devices.list.length === 0}
          <p class="note">{devices.loading || !devices.loaded ? t.devices.searching : t.devices.none}</p>
        {/if}
        {#each devices.list as device (device.id)}
          {@const Icon = device.kind === 'phone' ? Smartphone : device.kind === 'drive' ? Usb : Tablet}
          {#if device.storages.length === 0}
            <button role="menuitem" disabled>
              <Icon size={16} />
              <span class="lines">
                <span>{deviceLabel(device)}</span>
                <span class="sub">{t.devices.locked}</span>
              </span>
            </button>
          {:else}
            {#each device.storages as storage (storage.id)}
              <div class="device-row">
                <button
                  role="menuitem"
                  disabled={noSelection}
                  title={noSelection ? t.devices.selectBooks : undefined}
                  onclick={() => choose(() => void sendTo(device, storage))}
                >
                  <Icon size={16} />
                  <span class="lines">
                    <span>{storageLabel(device, storage)}</span>
                    <span class="sub">
                      {t.devices.where(device.folder, storage.free === null ? null : fmt.size(storage.free))}
                    </span>
                  </span>
                </button>
                <button
                  class="folder"
                  role="menuitem"
                  title={t.devices.chooseFolder}
                  aria-label={t.devices.chooseFolder}
                  onclick={() => choose(() => (ui.deviceFolder = { device, storage: storage.id }))}
                >
                  <FolderCog size={16} />
                </button>
              </div>
            {/each}
          {/if}
        {/each}
        {#if devices.loading && devices.list.length > 0}
          <p class="note">{t.devices.refreshing}</p>
        {/if}
      </div>
    {/if}
  </div>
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

  .menu-toggle:disabled {
    opacity: 0.45;
  }

  .menu-toggle:hover:not(:disabled),
  .split:hover .tool:not(:disabled),
  .split:hover .menu-toggle:not(:disabled) {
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

  .menu button:hover:not(:disabled) {
    background: var(--selected);
    color: var(--selected-text);
  }

  .menu button:disabled {
    opacity: 0.45;
  }

  .devices {
    min-width: 300px;
    max-width: 420px;
  }

  .device-row {
    display: flex;
    gap: 2px;
  }

  .device-row button:first-child {
    flex: 1;
    min-width: 0;
  }

  .menu .device-row .folder {
    flex: none;
    width: auto;
    padding: 6px 8px;
  }

  .lines {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .lines span {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sub {
    font-size: 11px;
    color: var(--text-muted);
  }

  .menu button:hover:not(:disabled) .sub {
    color: inherit;
  }

  .note {
    padding: 6px 10px;
    max-width: 320px;
    color: var(--text-muted);
    white-space: normal;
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
  .save {
    color: var(--icon-settings);
  }
  .device {
    color: var(--icon-settings);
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
