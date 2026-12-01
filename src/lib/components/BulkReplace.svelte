<script module lang="ts">
  import type { ReplaceFieldKey, ReplaceSpec } from '../api';
  import { customColumns } from '../state/custom.svelte';

  /** Поля формы; field — встроенное поле или свой столбец (`#имя`). */
  export interface ReplaceForm {
    field: ReplaceFieldKey | `#${string}`;
    find: string;
    replace: string;
    regex: boolean;
    caseSensitive: boolean;
  }

  export const emptyReplaceForm = (): ReplaceForm => ({
    field: 'title',
    find: '',
    replace: '',
    regex: false,
    caseSensitive: false,
  });

  /** Запрос к ядру; null — искать нечего (или своего столбца уже нет). */
  export function replaceSpec(form: ReplaceForm): ReplaceSpec | null {
    if (!form.find) return null;
    let field: ReplaceSpec['field'];
    if (form.field.startsWith('#')) {
      const column = customColumns.column(form.field);
      if (!column) return null;
      field = { custom: column.id };
    } else {
      field = form.field as ReplaceFieldKey;
    }
    return { field, find: form.find, replace: form.replace, regex: form.regex, caseSensitive: form.caseSensitive };
  }
</script>

<script lang="ts">
  import { api, type ReplacePreview } from '../api';
  import { errorText } from '../errors';
  import { t } from '../i18n';

  const PREVIEW_BOOKS = 25;
  const PREVIEW_DELAY_MS = 200;
  const BUILTIN: ReplaceFieldKey[] = ['title', 'authors', 'series', 'tags', 'publisher', 'language', 'description', 'isbn'];

  let { ids, form = $bindable() }: { ids: number[]; form: ReplaceForm } = $props();

  const fields = $derived([
    ...BUILTIN.map((key) => ({ key: key as ReplaceForm['field'], label: t.replace.fields[key] })),
    ...customColumns.list
      .filter((c) => c.kind === 'text' || c.kind === 'tags' || c.kind === 'comments')
      .map((c) => ({ key: `#${c.label}` as ReplaceForm['field'], label: c.name })),
  ]);

  let preview = $state<ReplacePreview[]>([]);
  let error = $state<string | null>(null);
  let seq = 0;

  // Предпросмотр — после короткой паузы в наборе; ответы на старые запросы отбрасываются.
  $effect(() => {
    const spec = replaceSpec(form);
    const current = ++seq;
    if (!spec) {
      preview = [];
      error = null;
      return;
    }
    const timer = setTimeout(() => {
      api
        .replacePreview(ids.slice(0, PREVIEW_BOOKS), spec)
        .then((rows) => {
          if (current !== seq) return;
          preview = rows;
          error = null;
        })
        .catch((err: unknown) => {
          if (current !== seq) return;
          preview = [];
          error = errorText(err);
        });
    }, PREVIEW_DELAY_MS);
    return () => clearTimeout(timer);
  });

  const changed = $derived(preview.filter((p) => p.before !== p.after).length);
</script>

<div class="replace">
  <label for="rp-field">{t.replace.field}</label>
  <select id="rp-field" class="field" bind:value={form.field}>
    {#each fields as f (f.key)}
      <option value={f.key}>{f.label}</option>
    {/each}
  </select>

  <label for="rp-find">{t.replace.find}</label>
  <!-- svelte-ignore a11y_autofocus -->
  <input id="rp-find" class="field mono" bind:value={form.find} spellcheck="false" autofocus />

  <label for="rp-replace">{t.replace.replace}</label>
  <div>
    <input id="rp-replace" class="field mono" bind:value={form.replace} spellcheck="false" />
    <div class="options">
      <label class="check"><input type="checkbox" bind:checked={form.regex} /> {t.replace.regex}</label>
      <label class="check"><input type="checkbox" bind:checked={form.caseSensitive} /> {t.replace.caseSensitive}</label>
    </div>
    {#if form.regex}<p class="hint">{t.replace.regexHint}</p>{/if}
  </div>
</div>

<div class="preview">
  <div class="preview-title">
    {#if error}
      <span class="error">{error}</span>
    {:else if !form.find}
      <span class="muted">{t.replace.empty}</span>
    {:else}
      <span>{t.replace.previewTitle(changed, preview.length, ids.length)}</span>
    {/if}
  </div>
  {#if preview.length > 0}
    <table>
      <thead>
        <tr><th>{t.replace.book}</th><th>{t.replace.before}</th><th>{t.replace.after}</th></tr>
      </thead>
      <tbody>
        {#each preview as row (row.id)}
          {@const same = row.before === row.after}
          <tr class:same>
            <td title={row.title}>{row.title}</td>
            <td title={row.before}>{row.before}</td>
            <td title={row.after}>{same ? t.replace.unchanged : row.after}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</div>

<style>
  .replace {
    display: grid;
    grid-template-columns: 124px minmax(0, 1fr);
    gap: 10px 12px;
    align-items: start;
    padding: 14px 16px 10px;
  }

  .replace > label {
    padding-top: 6px;
    color: var(--text-muted);
  }

  .mono {
    font-family: Consolas, 'Cascadia Mono', monospace;
  }

  .options {
    display: flex;
    gap: 16px;
    margin-top: 8px;
  }

  .check {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .hint {
    margin-top: 4px;
    font-size: 11px;
    color: var(--text-muted);
  }

  .preview {
    min-height: 0;
    padding: 0 16px 12px;
    overflow: auto;
  }

  .preview-title {
    margin-bottom: 6px;
    font-size: 12px;
  }

  .error {
    color: var(--icon-remove);
  }

  table {
    width: 100%;
    border-collapse: collapse;
    table-layout: fixed;
    font-size: 12px;
  }

  th {
    padding: 3px 6px;
    font-weight: 600;
    text-align: left;
    color: var(--text-muted);
  }

  td {
    padding: 3px 6px;
    overflow: hidden;
    border-top: 1px solid var(--border);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  td:last-child {
    color: var(--accent);
  }

  tr.same td:last-child {
    color: var(--text-muted);
  }
</style>
