<script lang="ts">
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import ChevronUp from '@lucide/svelte/icons/chevron-up';
  import X from '@lucide/svelte/icons/x';
  import { ask, open } from '@tauri-apps/plugin-dialog';
  import { onMount } from 'svelte';
  import {
    api,
    events,
    isApiError,
    type DeviceOptions,
    type DictionariesInfo,
    type DictionariesProgress,
    type DictionaryInfo,
    type WatchSettings,
  } from '../api';
  import { errorText } from '../errors';
  import { emit } from '@tauri-apps/api/event';
  import { fmt, setUiLanguage, t, UI_LANGUAGES, uiLanguage, type UiLanguage } from '../i18n';
  import { importer } from '../state/importer.svelte';
  import { jobs } from '../state/jobs.svelte';
  import { library } from '../state/library.svelte';
  import { theme, type ThemeChoice } from '../state/theme.svelte';
  import { checkTemplate } from '../template';
  import OnlineSources from './OnlineSources.svelte';
  import ServerSettings from './ServerSettings.svelte';
  import { ui } from '../state/ui.svelte';
  import { appUpdate } from '../state/update.svelte';
  import { getVersion } from '@tauri-apps/api/app';

  let dialog: HTMLDialogElement;

  /** Новый язык: строки берутся при запуске окна — окна перезагружаются (читалка — на той же позиции). */
  async function changeLanguage(code: UiLanguage) {
    if (code === uiLanguage) return;
    setUiLanguage(code);
    await emit('ui-language', code).catch(() => {});
    location.reload();
  }

  const themes: { value: ThemeChoice; label: string }[] = [
    { value: 'light', label: t.settings.themeLight },
    { value: 'dark', label: t.settings.themeDark },
    { value: 'system', label: t.settings.themeSystem },
  ];

  let libraryError = $state<string | null>(null);

  onMount(() => dialog.showModal());

  // --- Обновления (src-tauri/src/update.rs) ---
  let updateCheck = $state(true);
  let updateChecking = $state(false);
  let updateResult = $state<string | null>(null);
  let appVersion = $state('');
  onMount(() => {
    void getVersion().then((v) => (appVersion = v));
    void api.updateCheckEnabled().then((on) => (updateCheck = on));
  });

  async function checkUpdateNow() {
    updateChecking = true;
    updateResult = t.update.checking;
    try {
      const info = await api.checkUpdate();
      appUpdate.info = info;
      updateResult = info ? t.update.available(info.version) : t.update.upToDate;
    } catch (err) {
      updateResult = errorText(err);
    } finally {
      updateChecking = false;
    }
  }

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

  // --- Шаблон папок книг ---
  let template = $state('');
  let savedTemplate = $state('');
  let defaultTemplate = $state('');
  let templateFields = $state<string[]>([]);
  let templateError = $state<string | null>(null);

  $effect(() => {
    void library.path;
    api
      .folderTemplate()
      .then((info) => {
        template = savedTemplate = info.template;
        defaultTemplate = info.default;
        templateFields = info.fields;
      })
      .catch(() => {});
  });

  // --- Словари ---
  const dictStrings = t.settings.dictionaries;
  let dicts = $state<DictionariesInfo | null>(null);
  let dictProgress = $state<DictionariesProgress | null>(null);
  let dictError = $state<string | null>(null);

  async function updateDicts(action: () => Promise<DictionariesInfo>) {
    try {
      const info = await action();
      dicts = info;
      dictProgress = info.progress;
      dictError = null;
    } catch (err) {
      dictError = errorText(err);
    }
  }

  onMount(() => {
    void updateDicts(api.dictionaries);
    const unlisten = events.onDictionariesChanged((progress) => {
      if (progress) dictProgress = progress;
      else void updateDicts(api.dictionaries);
    });
    return () => void unlisten.then((stop) => stop());
  });

  async function chooseDictionaries() {
    const path = await open({ directory: true, multiple: false, title: dictStrings.title });
    if (typeof path === 'string') await updateDicts(() => api.setDictionariesFolder(path));
  }

  /** Языки DSL названы по-английски («English»): по-русски, если язык знакомый. */
  const LANGUAGE_CODES: Record<string, string> = {
    english: 'en',
    russian: 'ru',
    german: 'de',
    germannewspelling: 'de',
    french: 'fr',
    spanish: 'es',
    italian: 'it',
    portuguese: 'pt',
    ukrainian: 'uk',
    belarusian: 'be',
    polish: 'pl',
    czech: 'cs',
    dutch: 'nl',
    swedish: 'sv',
    norwegian: 'no',
    danish: 'da',
    finnish: 'fi',
    hungarian: 'hu',
    greek: 'el',
    latin: 'la',
    turkish: 'tr',
    chinese: 'zh',
    japanese: 'ja',
    korean: 'ko',
    arabic: 'ar',
    hebrew: 'he',
  };
  const languageName = (name: string) => {
    const code = LANGUAGE_CODES[name.toLowerCase()];
    return code ? fmt.language(code) : name;
  };

  function dictMeta(d: DictionaryInfo): string {
    if (d.error) return dictStrings.broken;
    const parts = [dictStrings.entries(d.entries)];
    if (d.langFrom && d.langTo) parts.push(`${languageName(d.langFrom)} → ${languageName(d.langTo)}`);
    return parts.join(' · ');
  }

  // --- Слежение за папками ---
  const watchStrings = t.settings.watch;
  let watching = $state<WatchSettings | null>(null);
  /** Выбранная папка, в которой уже есть книги: добавить их сейчас или только новые. */
  let watchPending = $state<{ folder: string; count: number } | null>(null);
  let watchError = $state<string | null>(null);
  /** Считаются книги в выбранной папке. */
  let watchCounting = $state(false);

  $effect(() => {
    void library.path;
    api
      .watchSettings()
      .then((settings) => (watching = settings))
      .catch(() => {});
  });

  function watchErrorText(err: unknown): string {
    return isApiError(err) && err.code === 'not_found' ? watchStrings.folderMissing : errorText(err);
  }

  async function updateWatch(action: () => Promise<WatchSettings>) {
    try {
      watching = await action();
      watchError = null;
    } catch (err) {
      watchError = watchErrorText(err);
    }
  }

  async function chooseWatchFolder() {
    const folder = await open({ directory: true, multiple: false, title: watchStrings.choose });
    if (typeof folder !== 'string') return;
    watchCounting = true;
    try {
      const count = await api.countWatchFiles(folder);
      watchError = null;
      if (count > 0) watchPending = { folder, count };
      else await updateWatch(() => api.addWatchFolder(folder, true));
    } catch (err) {
      watchError = watchErrorText(err);
    } finally {
      watchCounting = false;
    }
  }

  async function addPendingWatch(existing: boolean) {
    const pending = watchPending;
    watchPending = null;
    if (pending) await updateWatch(() => api.addWatchFolder(pending.folder, existing));
  }

  // --- Отправка на устройство ---
  let deviceOptions = $state<DeviceOptions | null>(null);
  let deviceError = $state<string | null>(null);

  onMount(() => {
    api
      .deviceOptions()
      .then((options) => (deviceOptions = options))
      .catch((err) => (deviceError = errorText(err)));
  });

  async function setEmbed(embedMetadata: boolean) {
    try {
      deviceOptions = await api.setDeviceOptions({ embedMetadata });
      deviceError = null;
    } catch (err) {
      deviceError = errorText(err);
    }
  }

  async function applyTemplate() {
    const value = template.trim();
    templateError = checkTemplate(value, templateFields, true);
    if (templateError || value === savedTemplate) return;
    const confirmed = await ask(t.settings.templateConfirm, { title: t.settings.template, kind: 'warning' });
    if (!confirmed) return;
    try {
      await api.setFolderTemplate(value);
      savedTemplate = value;
    } catch (err) {
      templateError = errorText(err);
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
      <legend>{t.settings.language}</legend>
      <div class="radios">
        {#each UI_LANGUAGES as option (option.code)}
          <label>
            <input
              type="radio"
              name="ui-language"
              value={option.code}
              checked={uiLanguage === option.code}
              onchange={() => void changeLanguage(option.code)}
            />
            {option.name}
          </label>
        {/each}
      </div>
      <p class="muted note">{t.settings.languageHint}</p>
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
      <legend>{t.settings.template}</legend>
      <div class="path-row">
        <input
          class="path template"
          bind:value={template}
          spellcheck="false"
          aria-label={t.settings.template}
          oninput={() => (templateError = null)}
        />
        <button
          type="button"
          class="button"
          disabled={jobs.running !== null || template.trim() === savedTemplate}
          onclick={applyTemplate}
        >
          {t.settings.templateApply}
        </button>
      </div>
      {#if templateError}
        <p class="note error">{templateError}</p>
      {/if}
      <p class="muted note">
        {t.settings.templateHint(templateFields.map((f) => `{${f}}`).join(' '))}
        {#if template.trim() !== defaultTemplate}
          <button type="button" class="link" onclick={() => (template = defaultTemplate)}>{t.settings.templateDefault}</button>
        {/if}
      </p>
    </fieldset>

    <fieldset>
      <legend>{watchStrings.title}</legend>
      {#if watching && watching.folders.length > 0}
        <ul class="dicts">
          {#each watching.folders as folder (folder)}
            <li>
              <span class="dict-name dict-title" title={folder}>{folder}</span>
              <button
                type="button"
                class="icon-button small"
                title={watchStrings.remove}
                aria-label={watchStrings.removeLabel(folder)}
                onclick={() => updateWatch(() => api.removeWatchFolder(folder))}
              >
                <X size={14} />
              </button>
            </li>
          {/each}
        </ul>
      {/if}
      {#if watchPending}
        <div class="watch-pending">
          <p class="note" title={watchPending.folder}>{watchStrings.existing(watchPending.count)}</p>
          <div class="watch-buttons">
            <button type="button" class="button primary" onclick={() => addPendingWatch(true)}>
              {watchStrings.importExisting}
            </button>
            <button type="button" class="button" onclick={() => addPendingWatch(false)}>{watchStrings.onlyNew}</button>
            <button type="button" class="button" onclick={() => (watchPending = null)}>{watchStrings.cancel}</button>
          </div>
        </div>
      {:else}
        <div class="watch-buttons">
          <button type="button" class="button" disabled={watchCounting} onclick={chooseWatchFolder}>
            {watchStrings.add}
          </button>
          {#if watchCounting}
            <span class="muted note watch-counting">{watchStrings.counting}</span>
          {/if}
        </div>
      {/if}
      <label class="watch-delete">
        <input
          type="checkbox"
          checked={watching?.deleteAdded ?? false}
          disabled={!watching}
          onchange={(e) => updateWatch(() => api.setWatchDelete(e.currentTarget.checked))}
        />
        {watchStrings.deleteAdded}
      </label>
      {#if watchError}
        <p class="note error">{watchError}</p>
      {/if}
      <p class="muted note">{watchStrings.hint}</p>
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

    <fieldset>
      <legend>{t.commands.shortcuts.title}</legend>
      <div class="path-row">
        <span class="muted note">{t.commands.shortcuts.hint}</span>
        <button
          type="button"
          class="button"
          onclick={() => {
            ui.settingsOpen = false;
            ui.shortcutsOpen = true;
          }}
        >
          {t.settings.shortcutsButton}
        </button>
      </div>
    </fieldset>

    <fieldset>
      <legend>{t.update.title}</legend>
      <div class="path-row">
        <label class="grow">
          <input
            type="checkbox"
            checked={updateCheck}
            onchange={(e) => {
              updateCheck = e.currentTarget.checked;
              void api.setUpdateCheck(updateCheck).catch((err: unknown) => ui.notify(errorText(err)));
            }}
          />
          {t.update.atStartup}
        </label>
        <button type="button" class="button" disabled={updateChecking} onclick={checkUpdateNow}>{t.update.checkNow}</button>
      </div>
      <p class="muted note">{t.update.version(appVersion)}{updateResult ? ` · ${updateResult}` : ''}</p>
    </fieldset>

    <fieldset>
      <legend>{t.check.title}</legend>
      <div class="path-row custom-row">
        <p class="muted note grow">{t.check.settingsHint}</p>
        <button
          type="button"
          class="button"
          onclick={() => {
            ui.settingsOpen = false;
            ui.checkOpen = true;
          }}
        >
          {t.check.open}
        </button>
      </div>
    </fieldset>

    <fieldset>
      <legend>{dictStrings.title}</legend>
      <div class="path-row">
        <input
          class="path"
          readonly
          value={dicts?.folder ?? ''}
          placeholder={dictStrings.noFolder}
          title={dicts?.folder ?? ''}
          aria-label={dictStrings.folder}
        />
        <button type="button" class="button" onclick={chooseDictionaries}>{t.settings.choose}</button>
      </div>
      {#if dicts?.folder}
        {#if dicts.dictionaries.length > 0}
          <ul class="dicts">
            {#each dicts.dictionaries as dict, i (dict.path)}
              <li>
                <label class="dict-name" title={dict.path}>
                  <input
                    type="checkbox"
                    checked={dict.enabled && !dict.error}
                    disabled={dict.error !== null}
                    onchange={(e) => updateDicts(() => api.setDictionaryEnabled(dict.path, e.currentTarget.checked))}
                  />
                  <span class="dict-title">{dict.name}</span>
                </label>
                <span class="dict-meta" class:error={dict.error !== null} title={dict.error ?? ''}>{dictMeta(dict)}</span>
                <button
                  type="button"
                  class="icon-button small"
                  disabled={i === 0}
                  title={dictStrings.up}
                  aria-label={dictStrings.upLabel(dict.name)}
                  onclick={() => updateDicts(() => api.moveDictionary(dict.path, -1))}
                >
                  <ChevronUp size={14} />
                </button>
                <button
                  type="button"
                  class="icon-button small"
                  disabled={i === dicts.dictionaries.length - 1}
                  title={dictStrings.down}
                  aria-label={dictStrings.downLabel(dict.name)}
                  onclick={() => updateDicts(() => api.moveDictionary(dict.path, 1))}
                >
                  <ChevronDown size={14} />
                </button>
              </li>
            {/each}
          </ul>
        {:else if !dictProgress}
          <p class="muted note">{dictStrings.empty}</p>
        {/if}
        {#if dictProgress}
          <div class="dict-progress">
            <span class="muted note">{dictStrings.indexing(dictProgress.name, dictProgress.total ? dictProgress.done / dictProgress.total : 0)}</span>
            <progress max={dictProgress.total || 1} value={dictProgress.done}></progress>
          </div>
        {/if}
        {#if dicts.error}
          <p class="note error">{dicts.error.code === 'not_found' ? dictStrings.folderMissing : errorText(dicts.error)}</p>
        {/if}
      {/if}
      {#if dictError}
        <p class="note error">{dictError}</p>
      {/if}
      <p class="muted note">
        {dictStrings.hint}
        {#if dicts?.folder && !dictProgress}
          <button type="button" class="link" onclick={() => updateDicts(api.rescanDictionaries)}>{dictStrings.rescan}</button>
        {/if}
      </p>
    </fieldset>

    <OnlineSources />

    <ServerSettings />

    <fieldset>
      <legend>{t.settings.devices.title}</legend>
      <label class="option">
        <input
          type="checkbox"
          checked={deviceOptions?.embedMetadata ?? true}
          disabled={!deviceOptions}
          onchange={(e) => setEmbed(e.currentTarget.checked)}
        />
        {t.settings.devices.embed}
      </label>
      {#if deviceError}
        <p class="note error">{deviceError}</p>
      {/if}
      <p class="muted note">{t.settings.devices.hint}</p>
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
    /* Без этого длинный путь в списке расширяет раздел (min-width у fieldset — по содержимому). */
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

  .template {
    color: var(--text);
    background: var(--surface);
    font-family: Consolas, 'Cascadia Mono', monospace;
    font-size: 12px;
  }

  .link {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    cursor: pointer;
  }

  .grow {
    flex: 1;
    margin-top: 0;
  }

  .dicts {
    max-height: 220px;
    margin: 8px 0 0;
    padding: 0;
    overflow-y: auto;
    clear: both;
    list-style: none;
  }

  .dicts li {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 28px;
  }

  .dict-name {
    flex: 1;
    min-width: 0;
  }

  .dict-title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dict-meta {
    flex: none;
    color: var(--text-muted);
    font-size: 12px;
  }

  .dict-meta.error {
    color: var(--icon-remove);
  }

  .icon-button.small {
    width: 24px;
    height: 24px;
  }

  .watch-pending,
  .watch-buttons {
    clear: both;
  }

  .watch-buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 8px;
  }

  .watch-counting {
    align-self: center;
    margin-top: 0;
  }

  .watch-delete {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 10px;
  }

  .option {
    display: flex;
    align-items: center;
    gap: 6px;
    clear: both;
  }

  .dict-progress {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-top: 6px;
  }

  .dict-progress .note {
    margin-top: 0;
  }

  .dict-progress progress {
    width: 100%;
    height: 6px;
  }
</style>
