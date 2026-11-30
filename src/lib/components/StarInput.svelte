<script lang="ts">
  import { fmt, t } from '../i18n';

  let { value = $bindable(), id }: { value: number; id?: string } = $props();
  let hover = $state(0);
</script>

<div class="stars" {id} role="radiogroup" aria-label={t.editor.fields.rating}>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <span class="row" onmouseleave={() => (hover = 0)}>
    {#each [1, 2, 3, 4, 5] as n (n)}
      <button
        type="button"
        role="radio"
        aria-checked={value === n}
        aria-label={fmt.stars(n)}
        title={fmt.stars(n)}
        class:on={(hover || value) >= n}
        onmouseenter={() => (hover = n)}
        onclick={() => (value = value === n ? 0 : n)}
      >
        ★
      </button>
    {/each}
  </span>
  <button type="button" class="clear" role="radio" aria-checked={value === 0} disabled={value === 0} onclick={() => (value = 0)}>
    {t.editor.ratingClear}
  </button>
</div>

<style>
  .stars {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 30px;
  }

  .row {
    display: inline-flex;
  }

  .row button {
    width: 24px;
    height: 26px;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--border-strong);
    font-size: 19px;
    line-height: 1;
  }

  .row button.on {
    color: var(--star);
  }

  .clear {
    padding: 0;
    border: none;
    background: transparent;
    color: var(--accent);
    font-size: 12px;
  }

  .clear:disabled {
    color: var(--text-muted);
  }
</style>
