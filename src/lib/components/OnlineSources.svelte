<script lang="ts">
  import { onMount } from 'svelte';
  import { api, isApiError, type OnlineSettings, type OnlineSource } from '../api';
  import { errorText } from '../errors';
  import { t } from '../i18n';
  import { ui } from '../state/ui.svelte';

  /** Раздел окна настроек: источники метаданных из интернета и свой каталог OPDS. */
  const s = t.settings.online;
  const BUILT_IN: OnlineSource[] = ['fantlab', 'google', 'openLibrary'];

  let settings = $state<OnlineSettings | null>(null);
  let url = $state('');
  let error = $state<string | null>(null);
  let busy = $state(false);

  onMount(() => {
    api
      .onlineSettings()
      .then((next) => {
        settings = next;
        url = next.opdsUrl;
      })
      .catch((err) => (error = errorText(err)));
  });

  const dirty = $derived(settings !== null && url.trim() !== settings.opdsUrl);

  function enabled(source: OnlineSource): boolean {
    return settings !== null && !settings.disabled.includes(source);
  }

  async function save(next: OnlineSettings, withUrl: boolean) {
    busy = true;
    try {
      settings = await api.setOnlineSettings(next);
      // Недописанный адрес в поле переключение источника не трогает.
      if (withUrl) {
        url = settings.opdsUrl;
        ui.notify(s.saved);
      }
      error = null;
    } catch (err) {
      error = isApiError(err) && err.code === 'invalid_input' ? s.invalidUrl : errorText(err);
    } finally {
      busy = false;
    }
  }

  function toggle(source: OnlineSource, on: boolean) {
    if (!settings) return;
    const disabled = settings.disabled.filter((d) => d !== source);
    if (!on) disabled.push(source);
    void save({ ...settings, disabled }, false);
  }

  function applyUrl() {
    if (!settings || !dirty) return;
    const value = url.trim();
    if (value && !/^https?:\/\//i.test(value)) {
      error = s.invalidUrl;
      return;
    }
    void save({ ...settings, opdsUrl: value }, true);
  }

  /** Enter в поле применяет адрес (иначе форма окна закрыла бы его). */
  function onKey(e: KeyboardEvent) {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    applyUrl();
  }
</script>

<fieldset>
  <legend>{s.title}</legend>
  <div class="sources">
    {#each BUILT_IN as source (source)}
      <label>
        <input
          type="checkbox"
          checked={enabled(source)}
          disabled={!settings || busy}
          onchange={(e) => toggle(source, e.currentTarget.checked)}
        />
        {t.online.sources[source]}
      </label>
    {/each}
  </div>
  <div class="form-row">
    <label>
      <input
        type="checkbox"
        checked={enabled('opds')}
        disabled={!settings || busy || !settings.opdsUrl}
        onchange={(e) => toggle('opds', e.currentTarget.checked)}
      />
      {s.opds}
    </label>
  </div>
  <div class="form-row">
    <input
      class="field url"
      bind:value={url}
      placeholder={s.opdsPlaceholder}
      aria-label={s.opds}
      spellcheck="false"
      autocomplete="off"
      onkeydown={onKey}
    />
    <button type="button" class="button" disabled={!dirty || busy} onclick={applyUrl}>{s.apply}</button>
  </div>
  {#if error}
    <p class="note error">{error}</p>
  {/if}
  <p class="muted note">{s.opdsHint}</p>
  <p class="muted note">{s.hint}</p>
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

  .sources {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 18px;
    clear: both;
  }

  .form-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
  }

  .url {
    flex: 1;
    width: auto;
  }

  .note {
    margin-top: 6px;
    font-size: 12px;
  }

  .error {
    color: var(--icon-remove);
  }
</style>
