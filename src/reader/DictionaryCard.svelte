<script lang="ts">
  import ArrowLeft from '@lucide/svelte/icons/arrow-left';
  import X from '@lucide/svelte/icons/x';
  import { t } from '../lib/i18n';
  import type { DictArticle } from './api';
  import { linkedWord, sanitize } from './sanitize';
  import { reader } from './state.svelte';

  /** Отступ карточки от слова и от краёв окна, px. */
  const GAP = 8;
  const WIDTH = 440;
  const MAX_HEIGHT = 520;
  /** Под словом меньше места — карточка над ним (если там просторнее). */
  const MIN_BELOW = 260;

  const strings = t.reader.dictionary;
  const dict = reader.dictionary;
  let input = $state<HTMLInputElement>();
  let value = $state('');

  $effect(() => {
    value = dict.query;
  });

  // Карточку вызвали клавишей без выделения — слово вводят сразу.
  $effect(() => {
    if (dict.anchor && !dict.query) input?.focus();
  });

  /** Под словом или над ним; край у слова не двигается, когда меняется высота карточки. */
  const place = $derived.by(() => {
    const anchor = dict.anchor;
    if (!anchor) return null;
    const width = Math.min(WIDTH, innerWidth - 2 * GAP);
    const left = Math.max(GAP, Math.min((anchor.left + anchor.right - width) / 2, innerWidth - width - GAP));
    const below = innerHeight - anchor.bottom - 2 * GAP;
    const above = anchor.top - 2 * GAP;
    if (below >= MIN_BELOW || below >= above) {
      const top = Math.min(anchor.bottom + GAP, innerHeight - GAP - 120);
      return { left, width, top, bottom: null, maxHeight: Math.min(MAX_HEIGHT, innerHeight - top - GAP) };
    }
    return { left, width, top: null, bottom: innerHeight - anchor.top + GAP, maxHeight: Math.min(MAX_HEIGHT, above) };
  });

  /** Статьи одного словаря — под одним заголовком; HTML очищен один раз на ответ. */
  const groups = $derived.by(() => {
    const out: { name: string; articles: (DictArticle & { safe: string })[] }[] = [];
    let last: string | null = null;
    for (const article of dict.result?.articles ?? []) {
      if (article.dict !== last) {
        out.push({ name: article.dictName, articles: [] });
        last = article.dict;
      }
      out[out.length - 1].articles.push({ ...article, safe: sanitize(article.html) });
    }
    return out;
  });

  function onArticleClick(e: MouseEvent) {
    const link = (e.target as Element | null)?.closest?.('a');
    if (!link) return;
    e.preventDefault();
    const word = linkedWord(link.getAttribute('href'));
    if (word) void dict.lookup(word);
  }

  function submit(e: SubmitEvent) {
    e.preventDefault();
    void dict.lookup(value);
  }
</script>

{#if dict.anchor && place}
  <div
    class="dictionary-card"
    role="dialog"
    aria-label={strings.label}
    style:left="{place.left}px"
    style:width="{place.width}px"
    style:top={place.top === null ? null : `${place.top}px`}
    style:bottom={place.bottom === null ? null : `${place.bottom}px`}
    style:max-height="{place.maxHeight}px"
  >
    <form class="head" onsubmit={submit}>
      <button
        type="button"
        class="icon-button"
        disabled={dict.history.length === 0}
        title={strings.back}
        aria-label={strings.back}
        onclick={() => dict.back()}
      >
        <ArrowLeft size={16} />
      </button>
      <input
        bind:this={input}
        bind:value
        class="word"
        spellcheck="false"
        autocomplete="off"
        placeholder={strings.placeholder}
        aria-label={strings.word}
      />
      <button type="button" class="icon-button" title={strings.close} aria-label={strings.close} onclick={() => dict.close()}>
        <X size={16} />
      </button>
    </form>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (ссылки статей — обычные <a>: Enter на них — тот же click) -->
    <div class="body" onclick={onArticleClick}>
      {#if dict.error}
        <p class="note error">{dict.error}</p>
      {:else if dict.result}
        {@const result = dict.result}
        {#if groups.length}
          {#each groups as group, g (g)}
            <section>
              <h3 class="source">{group.name}</h3>
              {#each group.articles as article, i (i)}
                <article>
                  <div class="headword">{article.headword}</div>
                  <div class="article">{@html article.safe}</div>
                </article>
              {/each}
            </section>
          {/each}
        {:else if result.dictionaries === 0}
          <p class="note">{result.indexing ? strings.indexing : strings.noDictionaries}</p>
        {:else}
          <p class="note">{strings.notFound(result.query)}</p>
          {#if result.words.length}
            <p class="label">{strings.words}</p>
            <div class="chips">
              {#each result.words as word (word)}
                <button type="button" class="chip" onclick={() => dict.lookup(word)}>{word}</button>
              {/each}
            </div>
          {/if}
          {#if result.suggestions.length}
            <p class="label">{strings.suggestions}</p>
            <div class="chips">
              {#each result.suggestions as word (word)}
                <button type="button" class="chip" onclick={() => dict.lookup(word)}>{word}</button>
              {/each}
            </div>
          {/if}
          {#if result.indexing}
            <p class="note muted">{strings.indexing}</p>
          {/if}
        {/if}
      {:else if !dict.query}
        <p class="note muted">{strings.hint}</p>
      {/if}
    </div>
  </div>
{/if}

<style>
  .dictionary-card {
    position: fixed;
    z-index: 36;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid var(--border-strong);
    border-radius: 8px;
    background: var(--panel);
    color: var(--text);
    box-shadow: var(--shadow);
  }

  .head {
    display: flex;
    flex: none;
    align-items: center;
    gap: 4px;
    padding: 6px;
    border-bottom: 1px solid var(--border);
  }

  .icon-button {
    width: 28px;
    height: 28px;
  }

  .word {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0 8px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--text);
    font-size: 14px;
    font-weight: 600;
  }

  .body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 8px 12px 12px;
    font-size: 14px;
    line-height: 1.45;
    user-select: text;
    overflow-wrap: anywhere;
  }

  .source {
    margin: 12px 0 4px;
    color: var(--text-muted);
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  section:first-child .source {
    margin-top: 0;
  }

  article + article {
    margin-top: 8px;
  }

  .headword {
    margin-bottom: 2px;
    font-size: 15px;
    font-weight: 700;
  }

  .article :global(p) {
    margin: 0.3em 0;
  }

  .article :global(.m1) {
    padding-left: 1em;
  }

  .article :global(.m2) {
    padding-left: 2em;
  }

  .article :global(.m3) {
    padding-left: 3em;
  }

  .article :global(:is(.m4, .m5, .m6, .m7, .m8, .m9)) {
    padding-left: 4em;
  }

  .article :global(:is(.ex, .com, .opt)) {
    color: var(--text-muted);
  }

  .article :global(.p) {
    color: var(--accent);
    font-style: italic;
  }

  .article :global(.c) {
    color: var(--accent);
  }

  .article :global(.t) {
    color: var(--text-muted);
    font-family: 'Segoe UI', 'Lucida Sans Unicode', 'Arial Unicode MS', sans-serif;
  }

  .article :global(.sub) {
    margin-top: 6px;
  }

  .article :global(a[href]) {
    color: var(--accent);
    text-decoration: none;
    cursor: pointer;
  }

  .article :global(a[href]:hover) {
    text-decoration: underline;
  }

  .article :global(.url) {
    text-decoration: underline;
  }

  .article :global(table) {
    border-collapse: collapse;
  }

  .article :global(:is(td, th)) {
    padding: 2px 6px;
    vertical-align: top;
  }

  .note {
    margin: 4px 0;
  }

  .muted {
    color: var(--text-muted);
  }

  .error {
    color: var(--icon-remove);
  }

  .label {
    margin: 10px 0 4px;
    color: var(--text-muted);
    font-size: 12px;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .chip {
    padding: 2px 10px;
    border: 1px solid var(--border-strong);
    border-radius: 12px;
    background: var(--surface);
    color: var(--text);
    font-size: 13px;
  }

  .chip:hover {
    background: var(--hover);
  }
</style>
