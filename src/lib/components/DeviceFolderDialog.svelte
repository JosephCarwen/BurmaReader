<script lang="ts">
  import ArrowUp from '@lucide/svelte/icons/arrow-up';
  import Folder from '@lucide/svelte/icons/folder';
  import X from '@lucide/svelte/icons/x';
  import { onMount } from 'svelte';
  import { api } from '../api';
  import { errorText } from '../errors';
  import { t } from '../i18n';
  import { deviceLabel, devices } from '../state/devices.svelte';
  import { library } from '../state/library.svelte';
  import { ui, type DeviceFolderRequest } from '../state/ui.svelte';

  /** Окно «Папка на устройстве»: куда ложатся книги. Новой папки на устройстве может ещё не быть. */
  let { request }: { request: DeviceFolderRequest } = $props();

  // svelte-ignore state_referenced_locally (окно — для устройства на момент открытия)
  const { device, storage } = request;
  const storageName = device.storages.length > 1 ? (device.storages.find((s) => s.id === storage)?.name ?? '') : '';
  /** Ввод в поле папки перечитывает список после паузы. */
  const TYPING_MS = 400;

  let dialog: HTMLDialogElement;
  let path = $state(device.folder);
  /** Вложенные папки (null — загружаются). */
  let folders = $state<string[] | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const parts = $derived(
    path
      .split(/[\\/]/)
      .map((p) => p.trim())
      .filter(Boolean),
  );
  const selected = $derived(library.selected.size);

  onMount(() => {
    dialog.showModal();
    void load(path);
    return () => clearTimeout(timer);
  });

  async function load(value: string) {
    const current = ++seq;
    folders = null;
    try {
      const list = await api.deviceFolders(device.id, storage, value);
      if (current === seq) folders = list;
    } catch (err) {
      if (current === seq) {
        folders = [];
        error = errorText(err);
      }
    }
  }

  function go(value: string) {
    path = value;
    error = null;
    clearTimeout(timer);
    void load(value);
  }

  function typed() {
    error = null;
    clearTimeout(timer);
    timer = setTimeout(() => void load(path), TYPING_MS);
  }

  const enter = (name: string) => go([...parts, name].join('/'));

  async function save(send: boolean) {
    if (busy) return;
    busy = true;
    try {
      const folder = await api.setDeviceTarget(device.id, storage, path);
      devices.remember(device, storage, folder);
      if (send) await devices.send(await library.selectedInListOrder(), device, storage, folder);
      dialog.close();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dialog} class="modal" onclose={() => (ui.deviceFolder = null)} aria-labelledby="device-folder-title">
  <form
    method="dialog"
    onsubmit={(e) => {
      e.preventDefault();
      void save(false);
    }}
  >
    <header>
      <h2 id="device-folder-title">{t.devices.folderTitle}</h2>
      <button
        type="button"
        class="icon-button"
        aria-label={t.devices.cancel}
        title={t.devices.cancel}
        onclick={() => dialog.close()}
      >
        <X size={16} />
      </button>
    </header>

    <div class="body">
      <p class="device">{deviceLabel(device)}{storageName ? ` — ${storageName}` : ''}</p>
      <label for="device-folder">{t.devices.folder}</label>
      <input
        id="device-folder"
        class="field"
        bind:value={path}
        oninput={typed}
        placeholder={t.devices.rootPlaceholder}
        spellcheck="false"
      />
      <nav class="crumbs" aria-label={t.devices.folder}>
        <button type="button" class="link" onclick={() => go('')}>{t.devices.root}</button>
        {#each parts as part, i (i)}
          <span class="muted">/</span>
          <button type="button" class="link" onclick={() => go(parts.slice(0, i + 1).join('/'))}>{part}</button>
        {/each}
      </nav>
      <div class="list">
        {#if parts.length > 0}
          <button type="button" class="item" onclick={() => go(parts.slice(0, -1).join('/'))}>
            <ArrowUp size={16} />
            {t.devices.up}
          </button>
        {/if}
        {#if folders === null}
          <p class="note">{t.devices.loading}</p>
        {:else if folders.length === 0}
          <p class="note">{t.devices.noFolders}</p>
        {:else}
          {#each folders as name (name)}
            <button type="button" class="item" onclick={() => enter(name)}>
              <Folder size={16} />
              <span>{name}</span>
            </button>
          {/each}
        {/if}
      </div>
      <p class="hint">{t.devices.folderHint}</p>
    </div>

    {#if error}
      <p class="error">{error}</p>
    {/if}

    <footer>
      <button type="button" class="button" onclick={() => dialog.close()}>{t.devices.cancel}</button>
      <button type="submit" class="button" class:primary={selected === 0} disabled={busy}>{t.devices.save}</button>
      {#if selected > 0}
        <button type="button" class="button primary" disabled={busy} onclick={() => void save(true)}>
          {t.devices.sendHere(selected)}
        </button>
      {/if}
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(480px, calc(100vw - 32px));
  }

  .body {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 0;
    padding: 14px 16px 16px;
  }

  .device {
    font-weight: 600;
  }

  label {
    color: var(--text-muted);
  }

  .crumbs {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: baseline;
  }

  .link {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    cursor: pointer;
  }

  .list {
    display: flex;
    flex-direction: column;
    height: 220px;
    padding: 4px;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  .item {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    padding: 5px 8px;
    border: none;
    border-radius: 4px;
    background: transparent;
    text-align: left;
  }

  .item span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .item:hover {
    background: var(--selected);
    color: var(--selected-text);
  }

  .note {
    padding: 6px 8px;
    color: var(--text-muted);
  }

  .hint {
    font-size: 11px;
    line-height: 1.45;
    color: var(--text-muted);
  }

  .error {
    padding: 0 16px 12px;
    color: var(--icon-remove);
  }

  footer {
    justify-content: flex-end;
  }
</style>
