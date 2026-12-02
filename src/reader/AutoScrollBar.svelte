<script lang="ts">
  import Minus from '@lucide/svelte/icons/minus';
  import Pause from '@lucide/svelte/icons/pause';
  import Play from '@lucide/svelte/icons/play';
  import Plus from '@lucide/svelte/icons/plus';
  import X from '@lucide/svelte/icons/x';
  import { t } from '../lib/i18n';
  import { withKey } from './input';
  import { settings } from './settings.svelte';
  import { reader } from './state.svelte';

  const strings = t.reader.autoScroll;
  const auto = reader.auto;
  const value = $derived(auto.smooth ? strings.lines(settings.values.autoScrollLines) : strings.seconds(settings.values.autoTurnSeconds));
  const playTitle = $derived(auto.paused ? strings.resume : strings.pause);
</script>

<!-- Панель скорости автопрокрутки: видна на паузе и несколько секунд после запуска и изменения скорости. -->
{#if auto.active}
  <div
    class="auto-scroll"
    class:shown={auto.paused || auto.hint}
    role="toolbar"
    tabindex="-1"
    aria-label={auto.smooth ? strings.scroll : strings.turn}
    onmouseenter={() => auto.hover(true)}
    onmouseleave={() => auto.hover(false)}
  >
    <button class="icon-button" title={playTitle} aria-label={playTitle} onclick={() => auto.togglePause()}>
      {#if auto.paused}<Play size={16} />{:else}<Pause size={16} />{/if}
    </button>
    <button class="icon-button" title={withKey(strings.slower, 'autoScrollSlower')} aria-label={strings.slower} onclick={() => auto.change(-1)}>
      <Minus size={16} />
    </button>
    <span class="value">{value}</span>
    <button class="icon-button" title={withKey(strings.faster, 'autoScrollFaster')} aria-label={strings.faster} onclick={() => auto.change(1)}>
      <Plus size={16} />
    </button>
    <button class="icon-button" title={strings.stop} aria-label={strings.stop} onclick={() => auto.stop()}>
      <X size={16} />
    </button>
  </div>
{/if}

<style>
  .auto-scroll {
    position: absolute;
    bottom: 16px;
    left: 50%;
    z-index: 25;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 3px 6px;
    border: 1px solid var(--border-strong);
    border-radius: 20px;
    background: var(--panel);
    box-shadow: var(--shadow);
    opacity: 0;
    pointer-events: none;
    transform: translateX(-50%);
    transition: opacity 0.2s;
  }

  .auto-scroll.shown {
    opacity: 1;
    pointer-events: auto;
  }

  .value {
    min-width: 9.5em;
    padding: 0 4px;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    text-align: center;
    white-space: nowrap;
  }
</style>
