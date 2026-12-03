<script lang="ts">
  import ChevronLeft from '@lucide/svelte/icons/chevron-left';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import ClipboardPaste from '@lucide/svelte/icons/clipboard-paste';
  import Crop from '@lucide/svelte/icons/crop';
  import FilePlus from '@lucide/svelte/icons/file-plus';
  import FileText from '@lucide/svelte/icons/file-text';
  import Globe from '@lucide/svelte/icons/globe';
  import ImagePlus from '@lucide/svelte/icons/image-plus';
  import Sparkles from '@lucide/svelte/icons/sparkles';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import { ask, open as openFile } from '@tauri-apps/plugin-dialog';
  import { onMount } from 'svelte';
  import {
    api,
    READ_STATUSES,
    type BookChanges,
    type BookDetails,
    type CustomColumn,
    type FormatInfo,
    type OnlineQuery,
    type ReadStatus,
  } from '../api';
  import { generateCover } from '../coverArt';
  import { errorText } from '../errors';
  import { fmt, t } from '../i18n';
  import { customColumns, customFieldText, parseCustomField } from '../state/custom.svelte';
  import { filters } from '../state/filters.svelte';
  import { library } from '../state/library.svelte';
  import { mergeTags, type OnlineValues } from '../online';
  import { ui } from '../state/ui.svelte';
  import Cover from './Cover.svelte';
  import CustomFieldInput from './CustomFieldInput.svelte';
  import OnlineMetadata from './OnlineMetadata.svelte';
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
    status: ReadStatus;
    shelves: string;
    /** Свои столбцы: id → значение поля (у оценки — число звёзд, у «да/нет» — yes/no). */
    custom: Record<number, string>;
  }

  const LANGUAGES = ['ru', 'en', 'uk', 'be', 'de', 'fr', 'es', 'it', 'pl', 'cs', 'ja', 'zh'];
  const COVER_EXTENSIONS = ['jpg', 'jpeg', 'png', 'webp', 'gif', 'bmp'];
  const BOOK_EXTENSIONS = ['epub', 'fb2', 'fbz', 'zip', 'pdf', 'mobi', 'azw3', 'azw', 'prc', 'cbz'];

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
    status: 'none',
    shelves: '',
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
  let formats = $state<FormatInfo[]>([]);
  /** Идёт работа с обложкой или файлами. */
  let fileBusy = $state(false);
  let error = $state<string | null>(null);
  let busy = $state(false);
  /** Открыто окно поиска в интернете: с чем оно открыто. */
  let online = $state<OnlineQuery | null>(null);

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
      status: b.status,
      shelves: b.shelves.join(', '),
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
    formats = details.formats;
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
    if (form.status !== saved.status) c.status = form.status;
    const shelves = list(form.shelves, ',');
    if (shelves.join(', ') !== list(saved.shelves, ',').join(', ')) c.shelves = shelves;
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

  /** Обложка или файлы меняются сразу, без «Сохранить». */
  async function fileAction(run: () => Promise<void>) {
    if (fileBusy) return;
    fileBusy = true;
    error = null;
    try {
      await run();
    } catch (err) {
      error = errorText(err);
    } finally {
      fileBusy = false;
    }
  }

  const coverFromBook = () => fileAction(async () => void (cover = await api.coverFromBook(id)));

  const trimCover = () =>
    fileAction(async () => {
      const version = await api.trimCover(id);
      if (version === null) ui.notify(t.editor.coverNothingToTrim);
      else cover = version;
    });

  const createCover = () =>
    fileAction(async () => {
      const bytes = await generateCover(clean(form.title) || (book?.title ?? ''), list(form.authors, '&').join(', '));
      cover = await api.setCoverBytes(id, bytes);
    });

  async function setCoverImage(image: Blob) {
    await fileAction(async () => void (cover = await api.setCoverBytes(id, new Uint8Array(await image.arrayBuffer()))));
  }

  /** Картинка из буфера обмена (кнопка); если доступа нет — подсказка про Ctrl+V. */
  async function pasteCover() {
    try {
      for (const item of await navigator.clipboard.read()) {
        const type = item.types.find((t) => t.startsWith('image/'));
        if (type) return setCoverImage(await item.getType(type));
      }
      ui.notify(t.editor.coverClipboardEmpty);
    } catch {
      ui.notify(t.editor.coverPasteHint);
    }
  }

  /** Ctrl+V вне полей ввода ставит обложку из картинки в буфере. */
  function onPaste(e: ClipboardEvent) {
    const target = e.target as HTMLElement;
    if (target.closest('input, textarea, select')) return;
    const image = [...(e.clipboardData?.files ?? [])].find((file) => file.type.startsWith('image/'));
    if (!image) return;
    e.preventDefault();
    void setCoverImage(image);
  }

  async function addFormat() {
    const path = await openFile({
      multiple: false,
      directory: false,
      title: t.editor.formatAdd,
      filters: [{ name: t.editor.formatFilter, extensions: BOOK_EXTENSIONS }],
    });
    if (typeof path !== 'string') return;
    await fileAction(async () => {
      const info = await api.addFormat(id, path);
      formats = [...formats.filter((f) => f.format !== info.format), info].sort((a, b) => a.format.localeCompare(b.format));
      // Книга без обложки получает её из нового файла.
      if (cover === null) cover = (await api.bookDetails(id)).cover;
    });
  }

  async function removeFormat(format: FormatInfo) {
    const label = fmt.formatLabel(format.format);
    const confirmed = await ask(t.editor.formatRemoveConfirm(label), { title: t.editor.formats, kind: 'warning' });
    if (!confirmed) return;
    await fileAction(async () => {
      await api.removeFormat(id, format.format);
      formats = formats.filter((f) => f.format !== format.format);
    });
  }

  async function removeCover() {
    try {
      await api.removeCover(id);
      cover = null;
    } catch (err) {
      error = errorText(err);
    }
  }

  function openOnline() {
    online = { title: clean(form.title), authors: list(form.authors, '&'), isbn: clean(form.isbn) || null };
  }

  /** Отмеченные в окне поиска значения попадают в поля: сохраняет их, как обычно, «Сохранить». */
  function applyOnline(values: OnlineValues, version: number | null) {
    if (version !== null) cover = version;
    if (values.title) form.title = values.title;
    if (values.authors) form.authors = values.authors.join(' & ');
    if (values.series) {
      // Номер в серии источники знают не всегда: у той же серии свой номер остаётся.
      if (values.seriesIndex != null) form.seriesIndex = formatIndex(values.seriesIndex);
      else if (clean(form.series).toLocaleLowerCase() !== values.series.toLocaleLowerCase()) form.seriesIndex = '';
      form.series = values.series;
    }
    if (values.tags) form.tags = mergeTags(form.tags, values.tags);
    for (const key of ['publisher', 'published', 'language', 'isbn', 'description'] as const) {
      const value = values[key];
      if (value) form[key] = value;
    }
    error = null;
    if (Object.keys(values).length > 0) ui.notify(t.online.applied);
  }

  function onDescriptionKeydown(e: KeyboardEvent) {
    // В описании Enter — новая строка, Ctrl+Enter — сохранить (в остальных полях хватает Enter).
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void saveAndClose();
    }
  }
</script>

<dialog
  bind:this={dialog}
  class="modal"
  onclose={() => (ui.editor = null)}
  onpaste={onPaste}
  aria-labelledby="editor-title"
>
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
        <button type="button" class="button small" disabled={!book || fileBusy} onclick={chooseCover}>
          <ImagePlus size={15} />
          {t.editor.coverChoose}
        </button>
        <button type="button" class="button small" disabled={!book || fileBusy} onclick={pasteCover} title={t.editor.coverPasteHint}>
          <ClipboardPaste size={15} />
          {t.editor.coverPaste}
        </button>
        <button type="button" class="button small" disabled={!book || fileBusy || formats.length === 0} onclick={coverFromBook}>
          <FileText size={15} />
          {t.editor.coverFromBook}
        </button>
        <button type="button" class="button small" disabled={!book || fileBusy} onclick={createCover}>
          <Sparkles size={15} />
          {t.editor.coverGenerate}
        </button>
        <button type="button" class="button small" disabled={!book || fileBusy || cover === null} onclick={trimCover}>
          <Crop size={15} />
          {t.editor.coverTrim}
        </button>
        <button type="button" class="button small" disabled={!book || fileBusy || cover === null} onclick={removeCover}>
          <Trash2 size={15} />
          {t.editor.coverRemove}
        </button>
        <p class="hint">{t.editor.coverHint}</p>

        <h3 class="formats-title">{t.editor.formats}</h3>
        <ul class="formats">
          {#each formats as f (f.format)}
            <li>
              <span title={f.fileName}>{fmt.formatLabel(f.format)} · {fmt.size(f.size)}</span>
              <button
                type="button"
                class="icon-button"
                disabled={fileBusy}
                title={t.editor.formatRemove(fmt.formatLabel(f.format))}
                aria-label={t.editor.formatRemove(fmt.formatLabel(f.format))}
                onclick={() => removeFormat(f)}
              >
                <X size={13} />
              </button>
            </li>
          {/each}
        </ul>
        <button type="button" class="button small" disabled={!book || fileBusy} onclick={addFormat}>
          <FilePlus size={15} />
          {t.editor.formatAdd}
        </button>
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

        <label for="ed-status">{t.editor.fields.status}</label>
        <div>
          <select id="ed-status" class="field status" bind:value={form.status}>
            {#each READ_STATUSES as status (status)}
              <option value={status}>{t.readStatus[status]}</option>
            {/each}
          </select>
        </div>

        <label for="ed-shelves">{t.editor.fields.shelves}</label>
        <div>
          <SuggestInput id="ed-shelves" bind:value={form.shelves} options={filters.names.shelves} separator="," />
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
      <button type="button" class="button" disabled={!book || busy} title={t.online.openHint} onclick={openOnline}>
        <Globe size={15} />
        {t.online.open}
      </button>
      <div class="actions">
        <button type="button" class="button" onclick={() => dialog.close()}>{t.editor.cancel}</button>
        <button type="submit" class="button primary" disabled={busy || !book}>{t.editor.save}</button>
      </div>
    </footer>
  </form>

  <!-- Вне формы редактора: отправка формы окна поиска не должна сохранять книгу. -->
  {#if online}
    <OnlineMetadata bookId={id} initial={online} onapply={applyOnline} onclose={() => (online = null)} />
  {/if}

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

  select.status {
    width: auto;
    min-width: 12em;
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

  .formats-title {
    margin-top: 10px;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .formats {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .formats li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: 12px;
  }

  .formats .icon-button {
    height: 22px;
    min-width: 22px;
  }
</style>
