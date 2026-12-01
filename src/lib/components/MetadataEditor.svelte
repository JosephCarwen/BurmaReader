<script lang="ts">
  import ChevronLeft from '@lucide/svelte/icons/chevron-left';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import ImagePlus from '@lucide/svelte/icons/image-plus';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import { open as openFile } from '@tauri-apps/plugin-dialog';
  import { onMount } from 'svelte';
  import { api, type BookChanges, type BookDetails, type CustomColumn } from '../api';
  import { errorText } from '../errors';
  import { fmt, t } from '../i18n';
  import { customColumns, customFieldText, parseCustomField } from '../state/custom.svelte';
  import { filters } from '../state/filters.svelte';
  import { library } from '../state/library.svelte';
  import { ui } from '../state/ui.svelte';
  import Cover from './Cover.svelte';
  import CustomFieldInput from './CustomFieldInput.svelte';
  import StarInput from './StarInput.svelte';
  import SuggestInput from './SuggestInput.svelte';

  /** id — книга; index — её строка в списке (для «Предыдущая» и «Следующая»), если известна. */
  let { id: firstId, index: firstIndex }: { id: number; index: number | null } = $props();

  interface Form {
    title: string;
    authors: string;
    series: string;
    seriesIndex: string;
    rating: number;
    tags: string;
    publisher: string;
    language: string;
    published: string;
    isbn: string;
    description: string;
    /** Свои столбцы: id → значение поля (у оценки — число звёзд, у «да/нет» — yes/no). */
    custom: Record<number, string>;
  }

  const LANGUAGES = ['ru', 'en', 'uk', 'be', 'de', 'fr', 'es', 'it', 'pl', 'cs', 'ja', 'zh'];
  const COVER_EXTENSIONS = ['jpg', 'jpeg', 'png', 'webp', 'gif', 'bmp'];

  const empty = (): Form => ({
    title: '',
    authors: '',
    series: '',
    seriesIndex: '',
    rating: 0,
    tags: '',
    publisher: '',
    language: '',
    published: '',
    isbn: '',
    description: '',
    custom: {},
  });

  let dialog: HTMLDialogElement;
  // svelte-ignore state_referenced_locally (начальные значения; дальше меняются переходами)
  let id = $state(firstId);
  // svelte-ignore state_referenced_locally
  let index = $state(firstIndex);
  let book = $state<BookDetails | null>(null);
  let form = $state<Form>(empty());
  let saved: Form = empty();
  let cover = $state<number | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);

  const clean = (s: string) => s.replace(/\s+/g, ' ').trim();
  const list = (s: string, separator: string) => s.split(separator).map(clean).filter(Boolean);
  const formatIndex = (n: number) => String(Math.round(n * 100) / 100);

  function toForm(b: BookDetails): Form {
    return {
      title: b.title,
      authors: b.authors.join(' & '),
      series: b.series ?? '',
      seriesIndex: b.seriesIndex === null ? '' : formatIndex(b.seriesIndex),
      rating: b.rating,
      tags: b.tags.join(', '),
      publisher: b.publisher ?? '',
      language: b.language ?? '',
      published: b.published ?? '',
      isbn: b.isbn ?? '',
      description: b.description ?? '',
      custom: Object.fromEntries(customColumns.list.map((c) => [c.id, customFieldText(c, b.custom[c.label])])),
    };
  }

  /** Изменилось ли поле своего столбца (у тегов — без учёта пробелов вокруг запятых). */
  function customChanged(c: CustomColumn, now: string, before: string): boolean {
    if (c.kind === 'tags') return list(now, ',').join(', ') !== list(before, ',').join(', ');
    return now.trim() !== before.trim();
  }

  async function load(bookId: number) {
    const details = await api.bookDetails(bookId);
    id = bookId;
    book = details;
    cover = details.cover;
    saved = toForm(details);
    form = { ...saved, custom: { ...saved.custom } };
    error = null;
  }

  onMount(() => {
    // Окно показывается уже с данными книги (они приходят за миллисекунды).
    load(firstId)
      .catch((err) => (error = errorText(err)))
      .finally(() => dialog.showModal());
  });

  /** Изменённые поля или текст ошибки проверки. */
  function changes(): BookChanges | string {
    const c: BookChanges = {};
    const title = clean(form.title);
    if (!title) return t.editor.invalid.title;
    if (title !== clean(saved.title)) c.title = title;

    const authors = list(form.authors, '&');
    if (authors.length === 0) return t.editor.invalid.authors;
    if (authors.join(' & ') !== list(saved.authors, '&').join(' & ')) c.authors = authors;

    const series = clean(form.series);
    if (series !== clean(saved.series)) c.series = series || null;
    const indexText = form.seriesIndex.trim().replace(',', '.');
    if (indexText !== saved.seriesIndex) {
      const n = Number(indexText);
      if (indexText && (!Number.isFinite(n) || n < 0)) return t.editor.invalid.seriesIndex;
      c.seriesIndex = indexText ? n : null;
    }

    if (form.rating !== saved.rating) c.rating = form.rating;
    const tags = list(form.tags, ',');
    if (tags.join(', ') !== list(saved.tags, ',').join(', ')) c.tags = tags;
    for (const key of ['publisher', 'language', 'published', 'isbn'] as const) {
      const value = clean(form[key]);
      if (value !== clean(saved[key])) c[key] = value || null;
    }
    const description = form.description.trim();
    if (description !== saved.description.trim()) c.description = description || null;
    for (const column of customColumns.list) {
      const now = form.custom[column.id] ?? '';
      if (!customChanged(column, now, saved.custom[column.id] ?? '')) continue;
      const value = parseCustomField(column, now);
      if (typeof value === 'string') return value;
      (c.custom ??= {})[column.id] = value.value;
    }
    return c;
  }

  /** Сохраняет изменения; false — если не вышло (ошибка показана в окне). */
  async function save(): Promise<boolean> {
    const c = changes();
    if (typeof c === 'string') {
      error = c;
      return false;
    }
    if (Object.keys(c).length === 0) return true;
    busy = true;
    try {
      const result = await api.updateBook(id, c);
      if (result.notMoved > 0) ui.notify(t.editor.notMoved(result.notMoved), 6000);
      saved = $state.snapshot(form);
      return true;
    } catch (err) {
      error = errorText(err);
      return false;
    } finally {
      busy = false;
    }
  }

  async function saveAndClose() {
    if (!busy && (await save())) dialog.close();
  }

  /** Предыдущая или следующая книга списка; текущая перед переходом сохраняется. */
  async function go(step: -1 | 1) {
    if (index === null || busy) return;
    const target = index + step;
    if (target < 0 || target >= library.total || !(await save())) return;
    try {
      const [next] = await api.bookIds(library.apiSort, library.appliedQuery, target, 1);
      if (next === undefined) return;
      await load(next);
      index = target;
      void library.selectOnly(target);
    } catch (err) {
      error = errorText(err);
    }
  }

  async function chooseCover() {
    const path = await openFile({
      multiple: false,
      directory: false,
      title: t.editor.cover,
      filters: [{ name: t.editor.coverFilter, extensions: COVER_EXTENSIONS }],
    });
    if (typeof path !== 'string') return;
    try {
      cover = await api.setCover(id, path);
    } catch (err) {
      error = errorText(err);
    }
  }

  async function removeCover() {
    try {
      await api.removeCover(id);
      cover = null;
    } catch (err) {
      error = errorText(err);
    }
  }

  function onDescriptionKeydown(e: KeyboardEvent) {
    // В описании Enter — новая строка, Ctrl+Enter — сохранить (в остальных полях хватает Enter).
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void saveAndClose();
    }
  }
</script>

<dialog bind:this={dialog} class="modal" onclose={() => (ui.editor = null)} aria-labelledby="editor-title">
  <form
    method="dialog"
    onsubmit={(e) => {
      e.preventDefault();
      void saveAndClose();
    }}
  >
    <header>
      <h2 id="editor-title">{t.editor.title}{book ? ` — ${book.title}` : ''}</h2>
      <button type="button" class="icon-button" aria-label={t.editor.close} title={t.editor.close} onclick={() => dialog.close()}>
        <X size={16} />
      </button>
    </header>

    <div class="body">
      <aside class="cover-column">
        <div class="cover">
          {#if book}
            {#key `${id}:${cover}`}
              <Cover {id} version={cover} title={form.title} author={form.authors} />
            {/key}
          {/if}
        </div>
        <button type="button" class="button small" disabled={!book} onclick={chooseCover}>
          <ImagePlus size={15} />
          {t.editor.coverChoose}
        </button>
        <button type="button" class="button small" disabled={!book || cover === null} onclick={removeCover}>
          <Trash2 size={15} />
          {t.editor.coverRemove}
        </button>
        <p class="hint">{t.editor.coverHint}</p>
      </aside>

      <div class="fields">
        <label for="ed-title">{t.editor.fields.title}</label>
        <input id="ed-title" class="field" bind:value={form.title} spellcheck="false" />

        <label for="ed-authors">{t.editor.fields.authors}</label>
        <div>
          <SuggestInput id="ed-authors" bind:value={form.authors} options={filters.names.authors} separator="&" />
          <p class="hint">{t.editor.authorsHint}</p>
        </div>

        <label for="ed-series">{t.editor.fields.series}</label>
        <div class="pair">
          <div class="grow">
            <SuggestInput id="ed-series" bind:value={form.series} options={filters.names.series} />
          </div>
          <label for="ed-index" class="inline">{t.editor.fields.seriesIndex}</label>
          <input id="ed-index" class="field short" inputmode="decimal" bind:value={form.seriesIndex} />
        </div>

        <span class="label">{t.editor.fields.rating}</span>
        <StarInput bind:value={form.rating} />

        <label for="ed-tags">{t.editor.fields.tags}</label>
        <div>
          <SuggestInput id="ed-tags" bind:value={form.tags} options={filters.names.tags} separator="," />
          <p class="hint">{t.editor.tagsHint}</p>
        </div>

        <label for="ed-publisher">{t.editor.fields.publisher}</label>
        <input id="ed-publisher" class="field" bind:value={form.publisher} spellcheck="false" />

        <label for="ed-language">{t.editor.fields.language}</label>
        <div class="pair">
          <input id="ed-language" class="field short" list="ed-languages" bind:value={form.language} spellcheck="false" />
          <label for="ed-published" class="inline">{t.editor.fields.published}</label>
          <input id="ed-published" class="field date" placeholder={t.editor.publishedHint} bind:value={form.published} />
        </div>

        <label for="ed-isbn">{t.editor.fields.isbn}</label>
        <input id="ed-isbn" class="field" bind:value={form.isbn} spellcheck="false" />

        <label for="ed-description">{t.editor.fields.description}</label>
        <textarea
          id="ed-description"
          class="field"
          rows="7"
          bind:value={form.description}
          onkeydown={onDescriptionKeydown}
        ></textarea>

        {#each customColumns.list as column (column.id)}
          {@const fieldId = `ed-custom-${column.id}`}
          {#if column.kind === 'rating'}
            <span class="label">{column.name}</span>
          {:else}
            <label for={fieldId}>{column.name}</label>
          {/if}
          <div>
            <CustomFieldInput {column} id={fieldId} bind:value={form.custom[column.id]} />
            {#if column.kind === 'tags'}<p class="hint">{t.editor.tagsHint}</p>{/if}
          </div>
        {/each}
      </div>
    </div>

    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}

    <footer>
      <div class="nav" title={t.editor.navHint}>
        <button type="button" class="button" disabled={busy || index === null || index <= 0} onclick={() => go(-1)}>
          <ChevronLeft size={16} />
          {t.editor.previous}
        </button>
        <button
          type="button"
          class="button"
          disabled={busy || index === null || index >= library.total - 1}
          onclick={() => go(1)}
        >
          {t.editor.next}
          <ChevronRight size={16} />
        </button>
      </div>
      <div class="actions">
        <button type="button" class="button" onclick={() => dialog.close()}>{t.editor.cancel}</button>
        <button type="submit" class="button primary" disabled={busy || !book}>{t.editor.save}</button>
      </div>
    </footer>
  </form>

  <datalist id="ed-languages">
    {#each LANGUAGES as code (code)}
      <option value={code}>{fmt.language(code)}</option>
    {/each}
  </datalist>
</dialog>

<style>
  dialog {
    width: min(820px, calc(100vw - 32px));
  }

  .body {
    display: grid;
    grid-template-columns: 168px minmax(0, 1fr);
    gap: 20px;
    min-height: 0;
    padding: 16px;
    overflow: auto;
  }

  .cover-column {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .cover {
    width: 168px;
    aspect-ratio: 2 / 3;
    overflow: hidden;
    border-radius: 4px;
    background: var(--surface-alt);
  }

  .button.small {
    justify-content: flex-start;
    height: 28px;
    padding: 0 10px;
    font-size: 12px;
  }

  .fields {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    gap: 8px 12px;
    align-items: start;
  }

  .fields > label,
  .label {
    padding-top: 6px;
    color: var(--text-muted);
  }

  .pair {
    display: flex;
    gap: 8px;
    align-items: center;
  }

  .grow {
    flex: 1;
    min-width: 0;
  }

  .date {
    flex: none;
    width: 140px;
  }

  .inline {
    flex: none;
    color: var(--text-muted);
  }

  .short {
    flex: none;
    width: 72px;
  }

  .hint {
    margin-top: 3px;
    font-size: 11px;
    color: var(--text-muted);
  }

  .error {
    padding: 0 16px 10px;
    color: var(--icon-remove);
  }

  .nav,
  .actions {
    display: flex;
    gap: 8px;
  }
</style>
