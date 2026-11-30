<script lang="ts">
  import { coverUrl } from '../api';
  import CoverPlaceholder from './CoverPlaceholder.svelte';

  let {
    id,
    version,
    title,
    author,
  }: { id: number; version: number | null; title: string; author: string } = $props();

  let failedUrl = $state<string | null>(null);
  const url = $derived(version === null ? null : coverUrl(id, version));
</script>

{#if url && failedUrl !== url}
  <div class="cover">
    <img src={url} alt="" decoding="async" draggable="false" onerror={() => (failedUrl = url)} />
  </div>
{:else}
  <CoverPlaceholder {id} {title} {author} />
{/if}

<style>
  .cover {
    width: 100%;
    aspect-ratio: 2 / 3;
    overflow: hidden;
    border-radius: 3px;
    background: var(--surface-alt);
    box-shadow: 0 1px 4px rgb(0 0 0 / 0.3);
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
