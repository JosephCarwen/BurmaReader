<script lang="ts">
  import BookOpen from '@lucide/svelte/icons/book-open';
  import { actions } from '../actions';
  import { fmt, t } from '../i18n';
  import { library } from '../state/library.svelte';
  import CoverPlaceholder from './CoverPlaceholder.svelte';

  const book = $derived(library.currentBook);
  const others = $derived(book && library.selected.has(book.id) ? library.selected.size - 1 : library.selected.size);

  const quote = (s: string) => (/\s/.test(s) ? `"${s}"` : s);
  const search = (prefix: string, value: string) => (library.query = prefix + quote(value));
</script>

<section class="details" aria-label={t.details.label}>
  {#if book}
    <div class="scroll">
      <div class="cover">
        <CoverPlaceholder {book} />
      </div>

      <h2 class="title">{book.title}</h2>
      <div class="authors">
        {#each book.authors as author, i (author)}
          {#if i > 0},{' '}{/if}<button class="link" onclick={() => search('author:', author)}>{author}</button>
        {/each}
      </div>

      <button class="button primary read" onclick={actions.read}>
        <BookOpen size={16} />
        {t.details.read}
      </button>

      {#if others > 0}
        <p class="muted others">{t.details.alsoSelected(others)}</p>
      {/if}

      <dl class="meta">
        {#if book.series}
          <dt>{t.details.series}</dt>
          <dd>
            <button class="link" onclick={() => search('series:', book.series!)}>{book.series}</button>
            [{book.seriesIndex}]
          </dd>
        {/if}
        <dt>{t.details.tags}</dt>
        <dd class="chips">
          {#each book.tags as tag (tag)}
            <button class="chip" onclick={() => search('tag:', tag)}>{tag}</button>
          {/each}
        </dd>
        <dt>{t.details.formats}</dt>
        <dd class="chips">
          {#each book.formats as format (format)}
            <span class="chip format">{format}</span>
          {/each}
        </dd>
        {#if book.rating}
          <dt>{t.details.rating}</dt>
          <dd class="stars">{fmt.stars(book.rating)}</dd>
        {/if}
        <dt>{t.details.size}</dt>
        <dd>{fmt.size(book.sizeBytes)}</dd>
        <dt>{t.details.added}</dt>
        <dd>{fmt.date(book.added)}</dd>
      </dl>

      <h3 class="panel-title section">{t.details.description}</h3>
      <p class="description">{book.description}</p>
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
    font-weight: 600;
    font-size: 11px;
  }

  .stars {
    color: var(--star);
    letter-spacing: 1px;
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
