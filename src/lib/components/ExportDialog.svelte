<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { open } from '@tauri-apps/plugin-dialog';
  import { onMount } from 'svelte';
  import { api } from '../api';
  import { errorText } from '../errors';
  import { fmt, t } from '../i18n';
  import { library } from '../state/library.svelte';
  import { ui, type ExportRequest } from '../state/ui.svelte';
  import { checkTemplate } from '../template';

  let { request }: { request: ExportRequest } = $props();

  const FORMATS: readonly string[] = ['EPUB', 'FB2', 'FBZ', 'PDF', 'MOBI', 'AZW3', 'AZW', 'PRC', 'CBZ'];
  const DEFAULT_TEMPLATE = '{author}/{title}';
  const STORAGE_KEY = 'burma.export';

  interface Saved {
    target: string;
    template: string;
    formats: string[];
    cover: boolean;
    opf: boolean;
  }

  function load(): Saved {
    const fallback: Saved = { target: '', template: DEFAULT_TEMPLATE, formats: [...FORMATS], cover: false, opf: false };
    try {
      const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') as Partial<Saved>;
      return { ...fallback, ...saved };
    } catch {
      return fallback;
    }
  }

  const saved = load();
  let dialog: HTMLDialogElement;
  let target = $state(saved.target);
  let template = $state(saved.template);
  let chosen = $state<string[]>(saved.formats.filter((f) => FORMATS.includes(f)));
  let cover = $state(saved.cover);
  let opf = $state(saved.opf);
  let fields = $state<string[]>([]);
  let error = $state<string | null>(null);
  let busy = $state(false);

  onMount(() => {
    dialog.showModal();
    api
      .folderTemplate()
      .then((info) => (fields = info.fields))
      .catch(() => {});
  });

  function toggleFormat(code: string, on: boolean) {
    chosen = on ? FORMATS.filter((f) => f === code || chosen.includes(f)) : chosen.filter((f) => f !== code);
    error = null;
  }

  /** Путь для сравнения: «/», нижний регистр (Windows), «/» в конце. */
  function normalized(path: string): string {
    const p = path.replaceAll('\\', '/').toLowerCase();
    return p.endsWith('/') ? p : `${p}/`;
  }

  async function chooseTarget() {
    const path = await open({
      directory: true,
      multiple: false,
      title: t.exportBooks.chooseTitle,
      defaultPath: target || undefined,
    });
    if (typeof path === 'string') {
      target = path;
      error = null;
    }
  }

  function problem(value: string): string | null {
    if (!target) return t.exportBooks.noTarget;
    if (normalized(target).startsWith(normalized(library.path))) return t.exportBooks.insideLibrary;
    if (chosen.length === 0 && !cover && !opf) return t.exportBooks.nothing;
    return checkTemplate(value, fields, false);
  }

  async function submit() {
    if (busy) return;
    const value = template.trim();
    error = problem(value);
    if (error) return;
    busy = true;
    try {
      await api.exportBooks(request.ids, {
        target,
        template: value,
        formats: chosen.length === FORMATS.length ? null : chosen,
        cover,
        opf,
      });
      localStorage.setItem(STORAGE_KEY, JSON.stringify({ target, template: value, formats: chosen, cover, opf }));
      // Дальше — фоновое задание: ход в строке состояния, итог — сообщением.
      dialog.close();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dialog} class="modal" onclose={() => (ui.exportRequest = null)} aria-labelledby="export-title">
  <form
    method="dialog"
    onsubmit={(e) => {
      e.preventDefault();
      void submit();
    }}
  >
    <header>
      <h2 id="export-title">{t.exportBooks.title}</h2>
      <button
        type="button"
        class="icon-button"
        aria-label={t.exportBooks.cancel}
        title={t.exportBooks.cancel}
        onclick={() => dialog.close()}
      >
        <X size={16} />
      </button>
    </header>

    <div class="fields">
      <span class="label">{t.exportBooks.books}</span>
      <p class="value">
        {request.scope === 'selected' ? t.exportBooks.selected(request.ids.length) : t.exportBooks.list(request.ids.length)}
      </p>

      <label for="export-target">{t.exportBooks.target}</label>
      <div class="row">
        <input
          id="export-target"
          class="field"
          readonly
          value={target}
          title={target}
          placeholder={t.exportBooks.targetPlaceholder}
          onclick={chooseTarget}
        />
        <button type="button" class="button" onclick={chooseTarget}>{t.exportBooks.choose}</button>
      </div>

      <label for="export-template">{t.exportBooks.template}</label>
      <div>
        <input
          id="export-template"
          class="field mono"
          bind:value={template}
          spellcheck="false"
          oninput={() => (error = null)}
        />
        <p class="hint">
          {t.exportBooks.templateHint(fields.map((f) => `{${f}}`).join(' '))}
          {#if template.trim() !== DEFAULT_TEMPLATE}
            <button type="button" class="link" onclick={() => (template = DEFAULT_TEMPLATE)}>
              {t.exportBooks.templateDefault}
            </button>
          {/if}
        </p>
      </div>

      <span class="label">{t.exportBooks.formats}</span>
      <div class="checks">
        {#each FORMATS as code (code)}
          <label>
            <input
              type="checkbox"
              checked={chosen.includes(code)}
              onchange={(e) => toggleFormat(code, e.currentTarget.checked)}
            />
            {fmt.formatLabel(code)}
          </label>
        {/each}
      </div>

      <span class="label">{t.exportBooks.extras}</span>
      <div class="checks">
        <label><input type="checkbox" bind:checked={cover} onchange={() => (error = null)} />{t.exportBooks.cover}</label>
        <label><input type="checkbox" bind:checked={opf} onchange={() => (error = null)} />{t.exportBooks.opf}</label>
      </div>
    </div>

    {#if error}
      <p class="error">{error}</p>
    {/if}

    <footer>
      <button type="button" class="button" onclick={() => dialog.close()}>{t.exportBooks.cancel}</button>
      <button type="submit" class="button primary" disabled={busy}>{t.exportBooks.save}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(560px, calc(100vw - 32px));
  }

  .fields {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    gap: 12px 12px;
    align-items: start;
    padding: 14px 16px 16px;
  }

  .fields > label,
  .label {
    padding-top: 6px;
    color: var(--text-muted);
  }

  .value {
    padding-top: 6px;
  }

  .row {
    display: flex;
    gap: 8px;
  }

  .row .field {
    cursor: pointer;
  }

  .mono {
    font-family: Consolas, 'Cascadia Mono', monospace;
    font-size: 12px;
  }

  .hint {
    margin-top: 4px;
    font-size: 11px;
    line-height: 1.45;
    color: var(--text-muted);
  }

  .link {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    cursor: pointer;
  }

  .checks {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 18px;
    padding-top: 6px;
  }

  .checks label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .error {
    padding: 0 16px 12px;
    color: var(--icon-remove);
  }

  footer {
    justify-content: flex-end;
  }
</style>
