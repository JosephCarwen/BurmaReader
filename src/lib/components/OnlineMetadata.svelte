<script lang="ts">
  import Search from '@lucide/svelte/icons/search';
  import X from '@lucide/svelte/icons/x';
  import { onMount } from 'svelte';
  import {
    api,
    onlineCoverUrl,
    type OnlineCandidate,
    type OnlineEvent,
    type OnlineQuery,
    type OnlineSource,
  } from '../api';
  import { errorText } from '../errors';
  import { fmt, t } from '../i18n';
  import {
    hasValue,
    loadChoice,
    ONLINE_FIELDS,
    pickValues,
    saveChoice,
    type OnlineField,
    type OnlineValues,
  } from '../online';

  /** Окно поиска метаданных в интернете: результаты источников по мере ответа, выбор полей и обложки. */
  let {
    bookId,
    initial,
    onapply,
    onclose,
  }: {
    bookId: number;
    /** Поля редактора: с ними поиск начинается сразу. */
    initial: OnlineQuery;
    /** Отмеченные значения и новая версия обложки (null — обложку не меняли). */
    onapply: (values: OnlineValues, cover: number | null) => void;
    onclose: () => void;
  } = $props();

  interface Answer {
    source: OnlineSource;
    /** Название своего каталога OPDS. */
    name: string | null;
    candidates: OnlineCandidate[];
    error: string | null;
  }

  const s = t.online;

  let dialog: HTMLDialogElement;
  let results: HTMLElement;
  // svelte-ignore state_referenced_locally (поля поиска — начальные значения из редактора)
  let title = $state(initial.title);
  // svelte-ignore state_referenced_locally
  let author = $state(initial.authors.join(' & '));
  // svelte-ignore state_referenced_locally
  let isbn = $state(initial.isbn ?? '');
  let search = $state<number | null>(null);
  let sources = $state<OnlineSource[]>([]);
  /** Ответившие источники в порядке ответа: показанные строки не сдвигаются. */
  let answers = $state<Answer[]>([]);
  let done = $state(false);
  let error = $state<string | null>(null);
  let selectedKey = $state<number | null>(null);
  /** Книгу выбрал пользователь: самая похожая больше не выбирается сама. */
  let touched = false;
  let coverKey = $state<number | null>(null);
  /** Обложку выбрали из полосы обложек: при выборе другой книги она остаётся. */
  let coverPicked = $state(false);
  let broken = $state<Record<number, boolean>>({});
  let coverSize = $state<{ w: number; h: number } | null>(null);
  let choice = $state(loadChoice());
  let applying = $state(false);
  /** Номер текущего поиска во фронтенде: ответы прежних поисков не показываются. */
  let token = 0;

  const all = $derived(answers.flatMap((a) => a.candidates));
  const candidate = $derived(all.find((c) => c.key === selectedKey) ?? null);
  const pending = $derived(done ? [] : sources.filter((source) => !answers.some((a) => a.source === source)));
  const covers = $derived(all.filter((c) => c.hasCover && !broken[c.key]));

  onMount(() => {
    dialog.showModal();
    void run();
  });

  function sourceName(source: OnlineSource, name: string | null): string {
    return source === 'opds' && name ? name : s.sources[source];
  }

  function sourceOf(key: number): string {
    const answer = answers.find((a) => a.candidates.some((c) => c.key === key));
    return answer ? sourceName(answer.source, answer.name) : '';
  }

  async function run() {
    const clean = (v: string) => v.replace(/\s+/g, ' ').trim();
    const query: OnlineQuery = {
      title: clean(title),
      authors: author.split('&').map(clean).filter(Boolean),
      isbn: clean(isbn) || null,
    };
    if (!query.title && !query.isbn) {
      error = s.emptyQuery;
      return;
    }
    if (search !== null) void api.onlineClose(search);
    const my = ++token;
    search = null;
    sources = [];
    answers = [];
    done = false;
    error = null;
    selectedKey = null;
    touched = false;
    coverKey = null;
    coverPicked = false;
    broken = {};
    coverSize = null;
    try {
      const started = await api.onlineSearch(query, (event) => {
        if (my === token) onEvent(event);
      });
      if (my !== token) {
        void api.onlineClose(started.id);
        return;
      }
      search = started.id;
      sources = started.sources;
      if (started.sources.length === 0) error = s.noSources;
    } catch (err) {
      if (my === token) {
        error = errorText(err);
        done = true;
      }
    }
  }

  function onEvent(event: OnlineEvent) {
    if (event.kind === 'done') {
      done = true;
      return;
    }
    const answer: Answer =
      event.kind === 'found'
        ? { source: event.source, name: event.name, candidates: event.candidates, error: null }
        : { source: event.source, name: null, candidates: [], error: errorText(event.error) };
    answers = [...answers, answer];
    // Пока пользователь не выбрал сам — выбрана самая похожая из ответивших.
    if (!touched) {
      const best = all.reduce<OnlineCandidate | null>((b, c) => (b === null || c.score > b.score ? c : b), null);
      if (best && best.key !== selectedKey) select(best, false);
    }
  }

  function select(c: OnlineCandidate, byUser: boolean) {
    selectedKey = c.key;
    if (byUser) touched = true;
    if (!coverPicked) setCover(c.hasCover && !broken[c.key] ? c.key : null);
  }

  function setCover(key: number | null) {
    if (key === coverKey) return;
    coverKey = key;
    coverSize = null;
  }

  function pickCover(key: number) {
    coverPicked = true;
    choice.cover = true;
    setCover(key);
  }

  function measure(e: Event) {
    const image = e.currentTarget as HTMLImageElement;
    coverSize = { w: image.naturalWidth, h: image.naturalHeight };
  }

  function markBroken(key: number) {
    broken = { ...broken, [key]: true };
    if (coverKey === key) setCover(null);
  }

  function onQueryKey(e: KeyboardEvent) {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    void run();
  }

  /** Стрелки в списке результатов. */
  function onResultKey(e: KeyboardEvent) {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    const i = all.findIndex((c) => c.key === selectedKey);
    const next = all[Math.max(0, Math.min(all.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1)))];
    if (!next) return;
    select(next, true);
    results.querySelector<HTMLElement>(`[data-key="${next.key}"]`)?.focus();
  }

  function meta(c: OnlineCandidate): string {
    return [c.authors.join(', '), c.published?.slice(0, 4), c.publisher].filter(Boolean).join(' · ');
  }

  function fieldValue(c: OnlineCandidate, field: OnlineField): string {
    switch (field) {
      case 'authors':
        return c.authors.join(', ');
      case 'tags':
        return c.tags.join(', ');
      case 'series':
        return c.seriesIndex === null ? (c.series ?? '') : `${c.series} [${fmt.number(c.seriesIndex)}]`;
      case 'language':
        return fmt.language(c.language);
      default:
        return c[field] ?? '';
    }
  }

  async function apply() {
    const c = candidate;
    if (!c || applying) return;
    let version: number | null = null;
    if (choice.cover && coverKey !== null && search !== null && !broken[coverKey]) {
      applying = true;
      try {
        version = await api.onlineApplyCover(bookId, search, coverKey);
      } catch (err) {
        error = errorText(err);
        return;
      } finally {
        applying = false;
      }
    }
    saveChoice(choice);
    onapply(pickValues(c, choice), version);
    dialog.close();
  }

  function closed() {
    token++;
    if (search !== null) void api.onlineClose(search);
    onclose();
  }
</script>

<!-- Вставка картинки здесь не должна попасть в обложку редактора под окном. -->
<dialog
  bind:this={dialog}
  class="modal"
  onclose={closed}
  onpaste={(e) => e.stopPropagation()}
  aria-labelledby="online-title"
>
  <form
    method="dialog"
    onsubmit={(e) => {
      e.preventDefault();
      void apply();
    }}
  >
    <header>
      <h2 id="online-title">{s.title}</h2>
      <button type="button" class="icon-button" aria-label={s.close} title={s.close} onclick={() => dialog.close()}>
        <X size={16} />
      </button>
    </header>

    <div class="query">
      <input
        class="field"
        bind:value={title}
        placeholder={s.queryTitle}
        aria-label={s.queryTitle}
        spellcheck="false"
        onkeydown={onQueryKey}
      />
      <input
        class="field"
        bind:value={author}
        placeholder={s.queryAuthor}
        aria-label={s.queryAuthor}
        spellcheck="false"
        onkeydown={onQueryKey}
      />
      <input
        class="field"
        bind:value={isbn}
        placeholder={s.queryIsbn}
        aria-label={s.queryIsbn}
        spellcheck="false"
        onkeydown={onQueryKey}
      />
      <button type="button" class="button" onclick={() => void run()}>
        <Search size={15} />
        {s.search}
      </button>
    </div>

    <div class="body">
      <div class="results" bind:this={results}>
        {#each answers as answer (answer.source)}
          <h3 class="source">
            <span class="source-name">{sourceName(answer.source, answer.name)}</span>
            {#if answer.candidates.length > 0}<span class="count">{answer.candidates.length}</span>{/if}
          </h3>
          {#if answer.error}
            <p class="note error">{answer.error}</p>
          {:else if answer.candidates.length === 0}
            <p class="note muted">{s.nothing}</p>
          {/if}
          {#each answer.candidates as c (c.key)}
            <button
              type="button"
              class="result"
              class:selected={c.key === selectedKey}
              aria-pressed={c.key === selectedKey}
              data-key={c.key}
              onclick={() => select(c, true)}
              ondblclick={() => {
                select(c, true);
                void apply();
              }}
              onkeydown={onResultKey}
            >
              <span class="result-title">{c.title}</span>
              <span class="result-meta">{meta(c)}</span>
            </button>
          {/each}
        {/each}
        {#each pending as source (source)}
          <p class="note muted pending">{s.sources[source]} — {s.searching}</p>
        {/each}
      </div>

      <div class="details">
        {#if candidate && search !== null}
          <div class="top">
            <div class="cover-column">
              <div class="cover-box">
                {#if coverKey !== null}
                  {#key coverKey}
                    <img
                      src={onlineCoverUrl(search, coverKey)}
                      alt=""
                      onload={measure}
                      onerror={() => coverKey !== null && markBroken(coverKey)}
                    />
                  {/key}
                {:else}
                  <span class="muted no-cover">{s.noCover}</span>
                {/if}
              </div>
              <label class="check">
                <input type="checkbox" bind:checked={choice.cover} disabled={coverKey === null} />
                {s.fields.cover}
              </label>
              {#if coverSize}
                <span class="muted small">{s.coverSize(coverSize.w, coverSize.h)}</span>
              {/if}
              {#if coverKey !== null && coverKey !== candidate.key}
                <span class="muted small">{s.coverFrom(sourceOf(coverKey))}</span>
              {/if}
            </div>
            <div class="rows">
              {#each ONLINE_FIELDS as field (field)}
                {#if field !== 'description' && hasValue(candidate, field)}
                  <label class="row">
                    <input type="checkbox" bind:checked={choice[field]} />
                    <span class="name">{s.fields[field]}</span>
                    <span class="value" class:main={field === 'title'}>
                      {fieldValue(candidate, field)}
                      {#if field === 'tags'}<span class="muted small">({s.tagsHint})</span>{/if}
                    </span>
                  </label>
                {/if}
              {/each}
            </div>
          </div>
          {#if candidate.description}
            <label class="row description-row">
              <input type="checkbox" bind:checked={choice.description} />
              <span class="name">{s.fields.description}</span>
            </label>
            <p class="description">{candidate.description}</p>
          {/if}
          {#if covers.length > 1}
            <h3 class="source strip-title">{s.covers}</h3>
            <div class="strip">
              {#each covers as c (c.key)}
                <button
                  type="button"
                  class="thumb"
                  class:chosen={c.key === coverKey}
                  title={`${c.title} — ${sourceOf(c.key)}`}
                  aria-label={`${s.fields.cover}: ${c.title} — ${sourceOf(c.key)}`}
                  aria-pressed={c.key === coverKey}
                  onclick={() => pickCover(c.key)}
                >
                  <img src={onlineCoverUrl(search, c.key)} alt="" loading="lazy" onerror={() => markBroken(c.key)} />
                </button>
              {/each}
            </div>
          {/if}
        {:else}
          <p class="placeholder muted">{error ?? (done ? s.notFound : s.waiting)}</p>
        {/if}
      </div>
    </div>

    {#if error && candidate}
      <p class="error" role="alert">{error}</p>
    {/if}

    <footer>
      <p class="muted hint">{s.hint}</p>
      <div class="actions">
        <button type="button" class="button" onclick={() => dialog.close()}>{s.cancel}</button>
        <button type="submit" class="button primary" disabled={!candidate || applying}>{s.apply}</button>
      </div>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(1020px, calc(100vw - 32px));
    height: min(700px, calc(100vh - 32px));
  }

  form {
    height: 100%;
  }

  .query {
    display: grid;
    grid-template-columns: minmax(0, 2fr) minmax(0, 1.4fr) 150px auto;
    gap: 8px;
    flex: none;
    padding: 10px 16px;
    border-bottom: 1px solid var(--border);
  }

  .query .button {
    gap: 6px;
  }

  .body {
    display: grid;
    grid-template-columns: 320px minmax(0, 1fr);
    flex: 1;
    min-height: 0;
  }

  .results {
    overflow: auto;
    padding: 4px 0 8px;
    border-right: 1px solid var(--border);
    background: var(--panel);
  }

  .source {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 10px 14px 4px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  .source-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .count {
    flex: none;
    padding: 0 6px;
    border-radius: 8px;
    background: var(--chip-bg);
    letter-spacing: 0;
  }

  .result {
    display: flex;
    flex-direction: column;
    gap: 1px;
    width: 100%;
    padding: 6px 14px;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .result:hover {
    background: var(--hover);
  }

  .result.selected {
    background: var(--selected);
    color: var(--selected-text);
  }

  .result-title,
  .result-meta {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .result-title {
    font-weight: 600;
  }

  .result-meta {
    font-size: 12px;
    color: var(--text-muted);
  }

  .result.selected .result-meta {
    color: inherit;
    opacity: 0.8;
  }

  .note {
    padding: 2px 14px 6px;
    font-size: 12px;
  }

  .error {
    color: var(--icon-remove);
  }

  p.error {
    padding: 0 16px 10px;
  }

  .note.error {
    padding: 2px 14px 6px;
  }

  .details {
    overflow: auto;
    padding: 16px;
  }

  .top {
    display: grid;
    grid-template-columns: 150px minmax(0, 1fr);
    gap: 16px;
  }

  .cover-column {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .cover-box {
    display: grid;
    place-items: center;
    width: 150px;
    aspect-ratio: 2 / 3;
    overflow: hidden;
    border-radius: 4px;
    background: var(--surface-alt);
  }

  .cover-box img {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .no-cover {
    padding: 8px;
    font-size: 12px;
    text-align: center;
  }

  .check {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .small {
    font-size: 11px;
  }

  .rows {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }

  .row {
    display: grid;
    grid-template-columns: 16px 84px minmax(0, 1fr);
    gap: 6px;
    align-items: baseline;
    cursor: pointer;
  }

  .row input {
    margin: 0;
    transform: translateY(2px);
  }

  .name {
    color: var(--text-muted);
  }

  .value {
    overflow-wrap: anywhere;
  }

  .value.main {
    font-size: 15px;
    font-weight: 600;
  }

  .description-row {
    margin-top: 14px;
  }

  .description {
    margin: 4px 0 0 22px;
    line-height: 1.5;
    white-space: pre-wrap;
  }

  .strip-title {
    margin-top: 14px;
    padding: 0 0 6px;
  }

  .strip {
    display: flex;
    gap: 8px;
    overflow-x: auto;
    padding-bottom: 6px;
  }

  .thumb {
    flex: none;
    width: 64px;
    aspect-ratio: 2 / 3;
    padding: 0;
    overflow: hidden;
    border: 2px solid transparent;
    border-radius: 4px;
    background: var(--surface-alt);
    cursor: pointer;
  }

  .thumb.chosen {
    border-color: var(--accent);
  }

  .thumb img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .placeholder {
    padding: 32px 16px;
    text-align: center;
  }

  footer .hint {
    flex: 1;
    min-width: 0;
    font-size: 12px;
  }

  .actions {
    display: flex;
    flex: none;
    gap: 8px;
  }
</style>
