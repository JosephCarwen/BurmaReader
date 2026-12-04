<script lang="ts">
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import ChevronUp from '@lucide/svelte/icons/chevron-up';
  import X from '@lucide/svelte/icons/x';
  import { onMount, tick } from 'svelte';
  import { t } from '../lib/i18n';
  import { reader } from './state.svelte';

  const strings = t.reader.search;
  const search = reader.search;
  /** Шаг строк списка, px: две строки отрывка и строка главы (см. стили .hit). */
  const ROW = 68;
  const OVERSCAN = 6;

  let text = $state(search.query);
  let input = $state<HTMLInputElement>();
  let list = $state<HTMLElement>();
  let scrollTop = $state(0);
  let height = $state(0);

  // Список виртуальный: совпадений бывают тысячи.
  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW) - OVERSCAN));
  const last = $derived(Math.min(search.hits.length, Math.ceil((scrollTop + height) / ROW) + OVERSCAN));

  const status = $derived.by(() => {
    const count = search.hits.length;
    if (search.running) return strings.searching(t.reader.percent(search.progress)) + (count ? ` · ${strings.found(count)}` : '');
    if (!search.query) return strings.hint;
    if (search.noText) return strings.noText;
    if (count === 0) return strings.nothing;
    return search.truncated ? strings.truncated(count) : strings.found(count);
  });

  onMount(() => {
    search.show();
    return () => search.hide();
  });

  // Поиск начали не из строки (меню страницы «Найти в книге») — его текст в строке.
  $effect(() => {
    if (search.query) text = search.query;
  });

  // Открытие вкладки и Ctrl+F — фокус в строку поиска, текст выделен.
  $effect(() => {
    void reader.searchFocus;
    void tick().then(() => {
      input?.focus();
      input?.select();
    });
  });

  // Текущее совпадение — в видимой части списка.
  $effect(() => {
    const i = search.current;
    if (i < 0 || !list) return;
    const top = i * ROW;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (top + ROW > list.scrollTop + list.clientHeight) list.scrollTop = top + ROW - list.clientHeight;
  });

  /** Enter: новый запрос — искать (и перейти к ближайшему), тот же — следующее совпадение. */
  function submit(dir: 1 | -1) {
    if (!text.trim()) search.clear();
    else if (text !== search.query) void search.start(text);
    else search.step(dir);
  }

  function clear() {
    text = '';
    search.clear();
    input?.focus();
  }

  // Esc закрывает панель (onKey в input.ts): найденное остаётся, F3 листает его дальше.
  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' || e.key === 'F3') {
      e.preventDefault();
      submit(e.shiftKey ? -1 : 1);
    } else if ((e.ctrlKey || e.metaKey) && e.code === 'KeyF') {
      e.preventDefault();
      input?.select();
    }
  }

  const meta = (chapter: string | null, fraction: number) => [chapter, t.reader.percent(fraction)].filter(Boolean).join(' · ');
</script>

<div class="search">
  {#if !search.available}
    <p class="empty muted">{strings.unavailable}</p>
  {:else}
    <div class="bar">
      <div class="field">
        <input bind:this={input} bind:value={text} type="text" spellcheck="false" placeholder={strings.placeholder} aria-label={strings.title} {onkeydown} />
        {#if text}
          <button class="icon-button clear" title={strings.clear} aria-label={strings.clear} onclick={clear}><X size={14} /></button>
        {/if}
      </div>
      <button class="icon-button" title="{strings.prev} (Shift+Enter)" aria-label={strings.prev} disabled={!search.hits.length} onclick={() => search.step(-1)}>
        <ChevronUp size={16} />
      </button>
      <button class="icon-button" title="{strings.next} (Enter)" aria-label={strings.next} disabled={!search.hits.length} onclick={() => search.step(1)}>
        <ChevronDown size={16} />
      </button>
    </div>
    <div class="status muted">
      <span class="text" class:hint={!search.query} title={status}>{status}</span>
      {#if search.current >= 0}
        <span class="position">{strings.position(search.current + 1, search.hits.length)}</span>
      {/if}
    </div>
    <div class="progress" class:running={search.running}>
      <div style:width="{search.progress * 100}%"></div>
    </div>
    <div class="list" bind:this={list} bind:clientHeight={height} onscroll={() => (scrollTop = list?.scrollTop ?? 0)}>
      <div class="rows" style:height="{search.hits.length * ROW}px">
        {#each search.hits.slice(first, last) as hit, k (first + k)}
          {@const i = first + k}
          <button class="hit" class:current={i === search.current} style:top="{i * ROW}px" onclick={() => search.go(i)}>
            <span class="excerpt">{hit.excerpt.pre}<mark>{hit.excerpt.match}</mark>{hit.excerpt.post}</span>
            <span class="meta muted">{meta(hit.chapter, hit.fraction)}</span>
          </button>
        {/each}
      </div>
    </div>
  {/if}
</div>

<style>
  .search {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
  }

  .empty {
    padding: 12px;
    line-height: 1.5;
  }

  .bar {
    display: flex;
    flex: none;
    align-items: center;
    gap: 2px;
    padding: 2px 8px 4px;
  }

  .field {
    position: relative;
    flex: 1;
    min-width: 0;
  }

  .field input {
    width: 100%;
    height: 30px;
    padding: 0 26px 0 8px;
  }

  .clear {
    position: absolute;
    top: 3px;
    right: 3px;
    width: 24px;
    height: 24px;
  }

  .status {
    display: flex;
    flex: none;
    gap: 8px;
    justify-content: space-between;
    padding: 0 12px 4px;
    font-size: 11px;
    line-height: 1.4;
  }

  .status .text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Подсказка (пока ничего не искали) — в несколько строк. */
  .status .text.hint {
    white-space: normal;
  }

  .position {
    flex: none;
  }

  .progress {
    flex: none;
    height: 2px;
    margin: 0 8px 4px;
    visibility: hidden;
  }

  .progress.running {
    visibility: visible;
  }

  .progress div {
    height: 100%;
    background: var(--accent);
  }

  .list {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 0 6px 6px;
  }

  .rows {
    position: relative;
  }

  .hit {
    position: absolute;
    right: 0;
    left: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
    height: 66px;
    padding: 6px 8px;
    overflow: hidden;
    border: none;
    border-radius: 6px;
    background: none;
    text-align: left;
  }

  .hit:hover {
    background: var(--hover);
  }

  .hit.current {
    background: var(--selected);
  }

  .excerpt {
    display: -webkit-box;
    overflow: hidden;
    overflow-wrap: anywhere;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    line-height: 18px;
  }

  mark {
    border-radius: 2px;
    background: rgb(255 150 50 / 0.45);
    color: inherit;
  }

  .meta {
    overflow: hidden;
    font-size: 11px;
    line-height: 14px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
