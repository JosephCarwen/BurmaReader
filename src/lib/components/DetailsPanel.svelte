<script lang="ts">
  import BookOpen from '@lucide/svelte/icons/book-open';
  import { actions } from '../actions';
  import { onMount } from 'svelte';
  import { api, events, READ_STATUSES, type BookDetails, type ReadStatus } from '../api';
  import { errorText } from '../errors';
  import { fmt, t } from '../i18n';
  import { customColumns, formatCustom } from '../state/custom.svelte';
  import { library } from '../state/library.svelte';
  import { ui } from '../state/ui.svelte';
  import { bookRemainingMs, isPaged, speedText } from '../reading';
  import { exact } from '../text';
  import Cover from './Cover.svelte';

  let book = $state<BookDetails | null>(null);
  /** Растёт, когда окно читалки сохраняет чтение текущей книги. */
  let readingVersion = $state(0);

  onMount(() => {
    const unlisten = events.onReadingChanged((id) => {
      if (id === library.currentId) readingVersion++;
    });
    return () => void unlisten.then((stop) => stop());
  });

  $effect(() => {
    const id = library.currentId;
    void library.dataVersion;
    void readingVersion;
    if (id === null) {
      book = null;
      return;
    }
    let cancelled = false;
    api
      .bookDetails(id)
      .then((details) => {
        if (!cancelled) book = details;
      })
      .catch(() => {
        if (!cancelled) book = null;
      });
    return () => {
      cancelled = true;
    };
  });

  const others = $derived(book && library.selected.has(book.id) ? library.selected.size - 1 : library.selected.size);

  const search = (prefix: string, value: string) => void library.search(prefix + exact(value));

  function setStatus(id: number, status: ReadStatus) {
    api.updateBook(id, { status }).catch((err: unknown) => {
      ui.notify(errorText(err));
      readingVersion++;
    });
  }
</script>

<section class="details" aria-label={t.details.label}>
  {#if book}
    <div class="scroll">
      <div class="cover">
        <Cover id={book.id} version={book.cover} title={book.title} author={book.authors.join(', ')} />
      </div>

      <h2 class="title">{book.title}</h2>
      <div class="authors">
        {#each book.authors as author, i (author)}
          {#if i > 0},{' '}{/if}<button class="link" onclick={() => search('author:', author)}>{author}</button>
        {/each}
      </div>

      <button class="button primary read" onclick={() => book && actions.readBook(book.id)}>
        <BookOpen size={16} />
        {t.details.read}
      </button>

      {#if others > 0}
        <p class="muted others">{t.details.alsoSelected(others)}</p>
      {/if}

      <dl class="meta">
        {#if book.series}
          {@const series = book.series}
          <dt>{t.details.series}</dt>
          <dd>
            <button class="link" onclick={() => search('series:', series)}>{series}</button>
            {#if book.seriesIndex !== null}[{book.seriesIndex}]{/if}
          </dd>
        {/if}
        {#if book.tags.length}
          <dt>{t.details.tags}</dt>
          <dd class="chips">
            {#each book.tags as tag (tag)}
              <button class="chip" onclick={() => search('tag:', tag)}>{tag}</button>
            {/each}
          </dd>
        {/if}
        {#if book.shelves.length}
          <dt>{t.details.shelves}</dt>
          <dd class="chips">
            {#each book.shelves as shelf (shelf)}
              <button class="chip" onclick={() => search('shelf:', shelf)}>{shelf}</button>
            {/each}
          </dd>
        {/if}
        <dt>{t.details.status}</dt>
        <dd>
          {#key book}
            {@const id = book.id}
            <select
              class="status"
              class:none={book.status === 'none'}
              value={book.status}
              aria-label={t.details.status}
              onchange={(e) => setStatus(id, e.currentTarget.value as ReadStatus)}
            >
              {#each READ_STATUSES as status (status)}
                <option value={status}>{t.readStatus[status]}</option>
              {/each}
            </select>
          {/key}
        </dd>
        <dt>{t.details.formats}</dt>
        <dd class="chips">
          {#each book.formats as f (f.format)}
            {@const id = book.id}
            <button class="chip format" title={t.details.readFormat(fmt.formatLabel(f.format), f.fileName)} onclick={() => actions.readBook(id, f.format)}>
              {fmt.formatLabel(f.format)} · {fmt.size(f.size)}
            </button>
          {/each}
        </dd>
        {#if book.rating}
          <dt>{t.details.rating}</dt>
          <dd class="stars">{fmt.stars(book.rating)}</dd>
        {/if}
        {#if book.published}
          <dt>{t.details.published}</dt>
          <dd>{fmt.published(book.published)}</dd>
        {/if}
        {#if book.publisher}
          <dt>{t.details.publisher}</dt>
          <dd>{book.publisher}</dd>
        {/if}
        {#if book.language}
          <dt>{t.details.language}</dt>
          <dd>{fmt.language(book.language)}</dd>
        {/if}
        {#if book.isbn}
          <dt>{t.details.isbn}</dt>
          <dd class="selectable">{book.isbn}</dd>
        {/if}
        <dt>{t.details.added}</dt>
        <dd>{fmt.unixDate(book.addedAt)}</dd>
        {#if book.reading}
          {@const r = book.reading}
          {@const left = bookRemainingMs(r)}
          {@const speed = speedText(r.chars, r.pages, r.formatMs, isPaged(r.format))}
          <dt>{t.details.reading}</dt>
          <dd>
            {#if r.sessions > 0}
              {t.details.readingTime(fmt.duration(r.ms), r.sessions)}<br />
            {/if}
            {r.finished ? t.details.finished : t.details.readProgress(t.reader.percent(r.percent))}
            {#if left !== null}· {t.details.remaining(fmt.duration(left))}{/if}
          </dd>
          {#if speed}
            <dt>{t.details.speed}</dt>
            <dd>{speed}</dd>
          {/if}
          {#if r.lastRead}
            <dt>{t.details.lastRead}</dt>
            <dd>{fmt.unixDate(r.lastRead)}</dd>
          {/if}
        {/if}
        {#each customColumns.list as column (column.id)}
          {@const value = book.custom[column.label]}
          {#if value !== undefined && value !== null && column.kind !== 'comments'}
            {@const prefix = `#${column.label}:`}
            <dt>{column.name}</dt>
            {#if column.kind === 'tags' && Array.isArray(value)}
              <dd class="chips">
                {#each value as item (item)}
                  <button class="chip" onclick={() => search(prefix, item)}>{item}</button>
                {/each}
              </dd>
            {:else if column.kind === 'text' || column.kind === 'enum'}
              <dd><button class="link" onclick={() => search(prefix, String(value))}>{value}</button></dd>
            {:else}
              <dd class:stars={column.kind === 'rating'}>{formatCustom(column.kind, value)}</dd>
            {/if}
          {/if}
        {/each}
      </dl>

      {#if book.description}
        <h3 class="panel-title section">{t.details.description}</h3>
        <p class="description">{book.description}</p>
      {/if}
      {#each customColumns.list.filter((c) => c.kind === 'comments') as column (column.id)}
        {@const value = book.custom[column.label]}
        {#if typeof value === 'string' && value}
          <h3 class="panel-title section">{column.name}</h3>
          <p class="description">{value}</p>
        {/if}
      {/each}
    </div>
  {:else}
    <div class="empty muted">{t.details.empty}</div>
  {/if}
</section>

<style>
  .details {
    height: 100%;
  }

  .scroll {
    height: 100%;
    overflow: auto;
    padding: 14px 14px 20px;
  }

  .cover {
    width: min(180px, 70%);
    margin: 0 auto 14px;
  }

  .title {
    font-size: 16px;
    font-weight: 600;
    line-height: 1.3;
    user-select: text;
  }

  .authors {
    margin-top: 2px;
    color: var(--text-muted);
  }

  .read {
    width: 100%;
    margin-top: 12px;
  }

  .others {
    margin-top: 8px;
    font-size: 12px;
  }

  .meta {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 6px 12px;
    margin-top: 14px;
  }

  dt {
    color: var(--text-muted);
  }

  dd {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .selectable {
    user-select: text;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .chip {
    padding: 0 7px;
    border: none;
    border-radius: 10px;
    background: var(--chip-bg);
    font-size: 12px;
    line-height: 20px;
  }

  button.chip:hover {
    background: var(--selected);
    color: var(--selected-text);
  }

  .format {
    font-size: 11px;
  }

  .stars {
    color: var(--star);
    letter-spacing: 1px;
  }

  /* Статус чтения: выглядит как текст, рамка — при наведении. */
  .status {
    max-width: 100%;
    margin: -2px 0 -2px -5px;
    padding: 1px 4px;
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: transparent;
    color: inherit;
    font: inherit;
  }

  .status:hover,
  .status:focus-visible {
    border-color: var(--border-strong);
  }

  .status.none {
    color: var(--text-muted);
  }

  .status option {
    background: var(--surface);
    color: var(--text);
  }

  .link {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    text-align: left;
  }

  .link:hover {
    text-decoration: underline;
  }

  .section {
    margin-top: 16px;
    padding: 0 0 4px;
  }

  .description {
    line-height: 1.5;
    white-space: pre-line;
    user-select: text;
  }

  .empty {
    display: grid;
    place-items: center;
    height: 100%;
    padding: 24px;
    text-align: center;
  }
</style>
