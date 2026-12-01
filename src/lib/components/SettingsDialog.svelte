<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { open } from '@tauri-apps/plugin-dialog';
  import { onMount } from 'svelte';
  import { api } from '../api';
  import { errorText } from '../errors';
  import { t } from '../i18n';
  import { importer } from '../state/importer.svelte';
  import { library } from '../state/library.svelte';
  import { theme, type ThemeChoice } from '../state/theme.svelte';
  import { ui } from '../state/ui.svelte';

  let dialog: HTMLDialogElement;

  const themes: { value: ThemeChoice; label: string }[] = [
    { value: 'light', label: t.settings.themeLight },
    { value: 'dark', label: t.settings.themeDark },
    { value: 'system', label: t.settings.themeSystem },
  ];

  let libraryError = $state<string | null>(null);

  onMount(() => dialog.showModal());

  async function chooseLibrary() {
    const path = await open({ directory: true, multiple: false, title: t.settings.library });
    if (typeof path !== 'string') return;
    try {
      await api.switchLibrary(path);
      libraryError = null;
      await library.reset();
      ui.notify(t.settings.switched);
    } catch (err) {
      libraryError = errorText(err);
    }
  }
</script>

<dialog bind:this={dialog} onclose={() => (ui.settingsOpen = false)} aria-labelledby="settings-title">
  <form method="dialog">
    <header>
      <h2 id="settings-title">{t.settings.title}</h2>
      <button class="icon-button" aria-label={t.settings.close} title={t.settings.close}>
        <X size={16} />
      </button>
    </header>

    <fieldset>
      <legend>{t.settings.theme}</legend>
      <div class="radios">
        {#each themes as option (option.value)}
          <label>
            <input
              type="radio"
              name="theme"
              value={option.value}
              checked={theme.choice === option.value}
              onchange={() => theme.set(option.value)}
            />
            {option.label}
          </label>
        {/each}
      </div>
    </fieldset>

    <fieldset>
      <legend>{t.settings.library}</legend>
      <div class="path-row">
        <input class="path" readonly value={library.path} title={library.path} aria-label={t.settings.library} />
        <button type="button" class="button" disabled={importer.running} onclick={chooseLibrary}>{t.settings.choose}</button>
      </div>
      {#if libraryError}
        <p class="note error">{libraryError}</p>
      {/if}
      <p class="muted note">{t.settings.libraryHint}</p>
    </fieldset>

    <fieldset>
      <legend>{t.settings.customColumns}</legend>
      <div class="path-row custom-row">
        <p class="muted note grow">{t.settings.customColumnsHint}</p>
        <button
          type="button"
          class="button"
          onclick={() => {
            ui.settingsOpen = false;
            ui.customColumnsOpen = true;
          }}
        >
          {t.settings.customColumnsButton}
        </button>
      </div>
    </fieldset>

    <footer>
      <button class="button primary">{t.settings.close}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(480px, calc(100vw - 48px));
    padding: 0;
    border: 1px solid var(--border-strong);
    border-radius: 10px;
    background: var(--surface);
    color: var(--text);
    box-shadow: var(--shadow);
  }

  dialog::backdrop {
    background: rgb(0 0 0 / 0.35);
  }

  header,
  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 12px 16px;
  }

  header {
    border-bottom: 1px solid var(--border);
  }

  footer {
    justify-content: flex-end;
    border-top: 1px solid var(--border);
  }

  h2 {
    font-size: 15px;
    font-weight: 600;
  }

  fieldset {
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

  .radios {
    display: flex;
    gap: 18px;
    clear: both;
  }

  label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .path-row {
    display: flex;
    gap: 8px;
    clear: both;
  }

  .path {
    flex: 1;
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface-alt);
    color: var(--text-muted);
  }

  .note {
    margin-top: 6px;
    font-size: 12px;
  }

  .error {
    color: var(--icon-remove);
  }

  .custom-row {
    align-items: center;
  }

  .grow {
    flex: 1;
    margin-top: 0;
  }
</style>
