<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { fmt, t } from '../lib/i18n';
  import type { Bookmark } from './api';
  import { keyLabel } from './controls';
  import { isLost, isPending } from './imported';
  import { settings } from './settings.svelte';
  import { reader } from './state.svelte';

  const bookmarkKey = $derived(settings.values.keys.bookmark[0]);
  /** Место в книге; у перенесённых из MoonReader — пока ищется или не нашлось. */
  const place = (b: Bookmark) =>
    isPending(b.position) ? t.reader.imported.pending : isLost(b.position) ? t.reader.imported.lost : t.reader.percent(b.percent);
</script>

{#if reader.bookmarks.length === 0}
  <p class="empty muted">{t.reader.noBookmarks(bookmarkKey ? keyLabel(bookmarkKey) : null)}</p>
{:else}
  <ul class="list">
    {#each reader.bookmarks as bookmark (bookmark.id)}
      {@const current = reader.pageBookmarks.includes(bookmark)}
      <li class="item" class:current>
        <button class="open" onclick={() => reader.goToBookmark(bookmark)}>
          <span class="head">
            <span class="label">{bookmark.label ?? t.reader.bookmarks}</span>
            <span class="percent muted">{place(bookmark)}</span>
          </span>
          {#if bookmark.excerpt}
            <span class="excerpt muted">{bookmark.excerpt}</span>
          {/if}
          <span class="date muted">{fmt.unixDate(bookmark.createdAt)}</span>
        </button>
        <button
          class="icon-button remove"
          title={t.reader.deleteBookmark}
          aria-label={t.reader.deleteBookmark}
          onclick={() => reader.removeBookmark(bookmark as Bookmark)}
        >
          <X size={14} />
        </button>
      </li>
    {/each}
  </ul>
{/if}

<style>
  .empty {
    padding: 12px;
    line-height: 1.5;
  }

  .list {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .item {
    position: relative;
    display: flex;
    align-items: flex-start;
    border-radius: 6px;
  }

  .item:hover {
    background: var(--hover);
  }

  .item.current {
    background: var(--selected);
    color: var(--selected-text);
  }

  .open {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    padding: 6px 4px 6px 8px;
    border: none;
    background: none;
    text-align: left;
  }

  .head {
    display: flex;
    gap: 8px;
    justify-content: space-between;
  }

  .label {
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .percent {
    flex: none;
    font-size: 12px;
  }

  .excerpt {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    font-size: 12px;
    line-height: 1.4;
  }

  .date {
    font-size: 11px;
  }

  .remove {
    flex: none;
    margin: 4px 4px 0 0;
    opacity: 0;
  }

  .item:hover .remove,
  .remove:focus-visible {
    opacity: 1;
  }

  .current .muted {
    color: inherit;
    opacity: 0.8;
  }
</style>
