<script lang="ts">
  import Pencil from '@lucide/svelte/icons/pencil';
  import Plus from '@lucide/svelte/icons/plus';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import { ask } from '@tauri-apps/plugin-dialog';
  import { onMount, tick } from 'svelte';
  import type { ColumnKind, CustomColumn } from '../api';
  import { errorText } from '../errors';
  import { t } from '../i18n';
  import { customColumns } from '../state/custom.svelte';
  import { ui } from '../state/ui.svelte';

  const KINDS: ColumnKind[] = ['text', 'tags', 'enum', 'comments', 'int', 'float', 'rating', 'date', 'bool'];
  const LABEL = /^\p{L}[\p{L}\p{N}_]*$/u;
  const MAX_LABEL = 32;

  interface Draft {
    /** null — новый столбец. */
    id: number | null;
    name: string;
    label: string;
    kind: ColumnKind;
    values: string;
  }

  let dialog: HTMLDialogElement;
  let nameInput: HTMLInputElement | undefined = $state();
  let draft = $state<Draft | null>(null);
  /** Имя для поиска правили руками — больше не выводим его из названия. */
  let labelTouched = false;
  let error = $state<string | null>(null);
  let busy = $state(false);

  onMount(() => dialog.showModal());

  /** Имя для поиска из названия: «Моя оценка» → «моя_оценка». */
  function labelFrom(name: string): string {
    return name
      .toLowerCase()
      .trim()
      .replace(/[^\p{L}\p{N}]+/gu, '_')
      .replace(/^[^\p{L}]+/u, '')
      .replace(/_+$/, '')
      .slice(0, MAX_LABEL);
  }

  async function open(next: Draft) {
    draft = next;
    labelTouched = next.id !== null;
    error = null;
    await tick();
    nameInput?.focus();
  }

  function add() {
    void open({ id: null, name: '', label: '', kind: 'text', values: '' });
  }

  function edit(c: CustomColumn) {
    void open({ id: c.id, name: c.name, label: c.label, kind: c.kind, values: c.values.join(', ') });
  }

  function onNameInput() {
    if (draft && !labelTouched) draft.label = labelFrom(draft.name);
  }

  async function save() {
    if (!draft || busy) return;
    const name = draft.name.replace(/\s+/g, ' ').trim();
    const label = draft.label.trim().replace(/^#/, '').toLowerCase();
    const values = draft.values
      .split(',')
      .map((v) => v.replace(/\s+/g, ' ').trim())
      .filter(Boolean);
    if (!name) return void (error = t.customColumns.invalidName);
    if (draft.id === null && (!LABEL.test(label) || [...label].length > MAX_LABEL)) {
      return void (error = t.customColumns.invalidLabel);
    }
    if (draft.kind === 'enum' && values.length === 0) return void (error = t.customColumns.invalidValues);
    busy = true;
    error = null;
    try {
      if (draft.id === null) await customColumns.create({ label, name, kind: draft.kind, values });
      else await customColumns.update(draft.id, name, values);
      draft = null;
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function remove(c: CustomColumn) {
    const confirmed = await ask(t.customColumns.removeConfirm(c.name), { title: t.customColumns.title, kind: 'warning' });
    if (!confirmed) return;
    try {
      await customColumns.remove(c.id);
    } catch (err) {
      error = errorText(err);
    }
  }
</script>

<dialog
  bind:this={dialog}
  class="modal"
  onclose={() => (ui.customColumnsOpen = false)}
  aria-labelledby="custom-columns-title"
>
  <form
    method="dialog"
    onsubmit={(e) => {
      e.preventDefault();
      if (draft) void save();
    }}
  >
    <header>
      <h2 id="custom-columns-title">{t.customColumns.title}</h2>
      <button
        type="button"
        class="icon-button"
        aria-label={t.customColumns.close}
        title={t.customColumns.close}
        onclick={() => dialog.close()}
      >
        <X size={16} />
      </button>
    </header>

    {#if draft}
      <div class="fields">
        <label for="cc-name">{t.customColumns.name}</label>
        <input
          id="cc-name"
          class="field"
          bind:this={nameInput}
          bind:value={draft.name}
          oninput={onNameInput}
          spellcheck="false"
        />

        <label for="cc-label">{t.customColumns.label}</label>
        <div>
          <div class="label-field">
            <span class="hash">#</span>
            <input
              id="cc-label"
              class="field"
              bind:value={draft.label}
              oninput={() => (labelTouched = true)}
              disabled={draft.id !== null}
              spellcheck="false"
            />
          </div>
          <p class="hint">
            {draft.id === null ? t.customColumns.labelHint(draft.label || '…') : t.customColumns.fixed}
          </p>
        </div>

        <label for="cc-kind">{t.customColumns.kind}</label>
        <select id="cc-kind" class="field" bind:value={draft.kind} disabled={draft.id !== null}>
          {#each KINDS as kind (kind)}
            <option value={kind}>{t.customColumns.kinds[kind]}</option>
          {/each}
        </select>

        {#if draft.kind === 'enum'}
          <label for="cc-values">{t.customColumns.values}</label>
          <div>
            <input id="cc-values" class="field" bind:value={draft.values} spellcheck="false" />
            <p class="hint">{t.customColumns.valuesHint}</p>
          </div>
        {/if}
      </div>
    {:else}
      <div class="list">
        {#if customColumns.list.length === 0}
          <p class="empty muted">{t.customColumns.empty}</p>
        {:else}
          <table>
            <thead>
              <tr>
                <th>{t.customColumns.name}</th>
                <th>{t.customColumns.label}</th>
                <th>{t.customColumns.kind}</th>
                <th></th>
              </tr>
            </thead>
            <tbody>
              {#each customColumns.list as column (column.id)}
                <tr>
                  <td class="name">{column.name}</td>
                  <td><code>#{column.label}</code></td>
                  <td class="muted">{t.customColumns.kinds[column.kind]}</td>
                  <td class="row-actions">
                    <button
                      type="button"
                      class="icon-button"
                      title={t.customColumns.edit}
                      aria-label={t.customColumns.edit}
                      onclick={() => edit(column)}
                    >
                      <Pencil size={14} />
                    </button>
                    <button
                      type="button"
                      class="icon-button"
                      title={t.customColumns.remove}
                      aria-label={t.customColumns.remove}
                      onclick={() => remove(column)}
                    >
                      <Trash2 size={14} />
                    </button>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      </div>
    {/if}

    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}

    <footer>
      {#if draft}
        <span></span>
        <div class="actions">
          <button type="button" class="button" onclick={() => ((draft = null), (error = null))}>{t.customColumns.back}</button>
          <button type="submit" class="button primary" disabled={busy}>{t.customColumns.save}</button>
        </div>
      {:else}
        <button type="button" class="button" onclick={add}>
          <Plus size={15} />
          {t.customColumns.add}
        </button>
        <button type="button" class="button" onclick={() => dialog.close()}>{t.customColumns.close}</button>
      {/if}
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(600px, calc(100vw - 32px));
  }

  .fields {
    display: grid;
    grid-template-columns: 124px minmax(0, 1fr);
    gap: 10px 12px;
    align-items: start;
    padding: 14px 16px 16px;
  }

  .fields > label {
    padding-top: 6px;
    color: var(--text-muted);
  }

  .label-field {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .hash {
    color: var(--text-muted);
    font-family: Consolas, 'Cascadia Mono', monospace;
  }

  .field:disabled {
    opacity: 0.6;
  }

  .hint {
    margin-top: 3px;
    font-size: 11px;
    color: var(--text-muted);
  }

  .list {
    min-height: 120px;
    max-height: min(420px, calc(100vh - 200px));
    padding: 8px 16px;
    overflow: auto;
  }

  .empty {
    padding: 16px 0;
    line-height: 1.5;
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th {
    padding: 4px 8px;
    font-size: 11px;
    font-weight: 600;
    text-align: left;
    color: var(--text-muted);
  }

  td {
    padding: 4px 8px;
    border-top: 1px solid var(--border);
  }

  td.name {
    font-weight: 600;
  }

  code {
    font-family: Consolas, 'Cascadia Mono', monospace;
    font-size: 12px;
  }

  .row-actions {
    width: 1%;
    white-space: nowrap;
    text-align: right;
  }

  .error {
    padding: 0 16px 10px;
    color: var(--icon-remove);
  }

  .actions {
    display: flex;
    gap: 8px;
  }
</style>
