<script lang="ts">
  import Copy from '@lucide/svelte/icons/copy';
  import { onMount } from 'svelte';
  import { api, type NetworkAddress, type ServerSettings, type ServerStatus } from '../api';
  import { errorText } from '../errors';
  import { t } from '../i18n';
  import { ui } from '../state/ui.svelte';

  /** Раздел окна настроек: сервер для телефона (каталог OPDS, страница, WebDAV для MoonReader). */
  const s = t.settings.server;

  let status = $state<ServerStatus | null>(null);
  let addresses = $state<NetworkAddress[] | null>(null);
  let port = $state('');
  let auth = $state(false);
  let password = $state('');
  let error = $state<string | null>(null);
  let busy = $state(false);

  function show(next: ServerStatus) {
    status = next;
    port = String(next.settings.port);
    auth = next.settings.auth;
    password = next.settings.password;
  }

  onMount(() => {
    api
      .serverStatus()
      .then(show)
      .catch((err) => (error = errorText(err)));
    // Адреса и вид сети Windows (COM) — несколько десятков миллисекунд: отдельно от состояния.
    api
      .serverAddresses()
      .then((list) => (addresses = list))
      .catch(() => (addresses = []));
  });

  const portNumber = $derived(Number(port));
  const portValid = $derived(Number.isInteger(portNumber) && portNumber >= 1024 && portNumber <= 65535);
  const dirty = $derived(
    status !== null &&
      (portNumber !== status.settings.port || auth !== status.settings.auth || password !== status.settings.password),
  );

  async function save(enabled?: boolean) {
    if (!status) return;
    // Выключение — с сохранёнными настройками: недописанный порт или пароль ему не мешают.
    const next: ServerSettings =
      enabled === false
        ? { ...status.settings, enabled }
        : { enabled: enabled ?? status.settings.enabled, port: portNumber, auth, password };
    if (enabled !== false) {
      if (!portValid) {
        error = s.invalidPort;
        return;
      }
      if (next.auth && !next.password) {
        error = s.emptyPassword;
        return;
      }
    }
    busy = true;
    try {
      show(await api.setServerSettings(next));
      error = null;
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  /** Enter в поле применяет настройки (иначе форма окна закрыла бы его). */
  function onKey(e: KeyboardEvent) {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    if (dirty) void save();
  }

  const primary = $derived(addresses?.[0] ?? null);
  const links = $derived.by(() => {
    if (!primary || !status) return [];
    const base = `http://${primary.address}:${status.settings.port}`;
    return [
      { label: s.catalog, url: `${base}/opds` },
      { label: s.webdav, url: `${base}/dav/` },
      { label: s.page, url: `${base}/` },
    ];
  });
  const publicAdapter = $derived(addresses?.find((a) => a.public)?.adapter ?? null);

  function copy(url: string) {
    navigator.clipboard
      .writeText(url)
      .then(() => ui.notify(s.copied))
      .catch((err) => console.error('copy', err));
  }
</script>

<fieldset>
  <legend>{s.title}</legend>
  <label class="enable">
    <input
      type="checkbox"
      checked={status?.settings.enabled ?? false}
      disabled={!status || busy}
      onchange={(e) => save(e.currentTarget.checked)}
    />
    {s.enable}
  </label>
  <div class="form-row">
    <label>
      {s.port}
      <input class="field port" inputmode="numeric" bind:value={port} aria-invalid={!portValid} onkeydown={onKey} />
    </label>
    <label><input type="checkbox" bind:checked={auth} /> {s.auth}</label>
    {#if auth}
      <input
        class="field password"
        bind:value={password}
        placeholder={s.password}
        aria-label={s.password}
        autocomplete="off"
        spellcheck="false"
        onkeydown={onKey}
      />
    {/if}
    <button type="button" class="button" disabled={!dirty || busy} onclick={() => save()}>{s.apply}</button>
  </div>
  {#if status?.error}
    <p class="note error">{errorText(status.error)}</p>
  {:else if status?.running && addresses}
    {#if primary}
      <p class="note">{s.addresses(primary.adapter)}</p>
      <ul class="links">
        {#each links as link (link.url)}
          <li>
            <span class="link-label">{link.label}</span>
            <span class="url" title={link.url}>{link.url}</span>
            <button
              type="button"
              class="icon-button small"
              title={s.copy}
              aria-label={s.copyLabel(link.url)}
              onclick={() => copy(link.url)}
            >
              <Copy size={14} />
            </button>
          </li>
        {/each}
      </ul>
      {#if addresses.length > 1}
        <p class="muted note">{s.otherAddresses(addresses.slice(1).map((a) => `${a.address} (${a.adapter})`).join(', '))}</p>
      {/if}
      {#if publicAdapter}
        <p class="note error">{s.publicNetwork(publicAdapter)}</p>
      {/if}
    {:else}
      <p class="note error">{s.noAddresses}</p>
    {/if}
  {/if}
  {#if error}
    <p class="note error">{error}</p>
  {/if}
  <p class="muted note">{s.hint}</p>
  <p class="muted note">{s.moonHint}</p>
</fieldset>

<style>
  fieldset {
    min-width: 0;
    margin: 0;
    padding: 12px 16px 14px;
    border: none;
  }

  legend {
    float: left;
    width: 100%;
    margin-bottom: 8px;
    padding: 0;
    font-weight: 600;
  }

  label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .enable {
    display: flex;
    clear: both;
  }

  .form-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 14px;
    margin-top: 8px;
  }

  .field {
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--text);
  }

  .field[aria-invalid='true'] {
    border-color: var(--icon-remove);
  }

  .port {
    width: 72px;
  }

  .password {
    flex: 1;
    min-width: 120px;
  }

  .note {
    margin-top: 6px;
    font-size: 12px;
  }

  .error {
    color: var(--icon-remove);
  }

  .links {
    margin: 4px 0 0;
    padding: 0;
    list-style: none;
  }

  .links li {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 28px;
  }

  .link-label {
    flex: none;
    width: 96px;
    color: var(--text-muted);
    font-size: 12px;
  }

  .url {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-family: Consolas, 'Cascadia Mono', monospace;
    font-size: 12px;
    text-overflow: ellipsis;
    white-space: nowrap;
    user-select: text;
  }

  .icon-button.small {
    width: 24px;
    height: 24px;
  }
</style>
