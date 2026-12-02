<script lang="ts">
  import Minus from '@lucide/svelte/icons/minus';
  import Pause from '@lucide/svelte/icons/pause';
  import Play from '@lucide/svelte/icons/play';
  import Plus from '@lucide/svelte/icons/plus';
  import SkipBack from '@lucide/svelte/icons/skip-back';
  import SkipForward from '@lucide/svelte/icons/skip-forward';
  import X from '@lucide/svelte/icons/x';
  import { t } from '../lib/i18n';
  import { withKey } from './input';
  import { settings } from './settings.svelte';
  import { reader } from './state.svelte';

  const strings = t.reader.speech;
  const speech = reader.speech;
  const playTitle = $derived(speech.paused ? strings.resume : strings.pause);
</script>

<!-- Панель чтения вслух: видна, пока читается (и на паузе); сообщение — если голосов нет. -->
{#if speech.active}
  <div class="read-aloud" role="toolbar" aria-label={strings.title}>
    <button class="icon-button" title={withKey(strings.prev, 'readAloudPrev')} aria-label={strings.prev} onclick={() => speech.prev()}>
      <SkipBack size={16} />
    </button>
    <button class="icon-button" title={withKey(playTitle, 'readAloud')} aria-label={playTitle} onclick={() => speech.togglePause()}>
      {#if speech.paused}<Play size={16} />{:else}<Pause size={16} />{/if}
    </button>
    <button class="icon-button" title={withKey(strings.next, 'readAloudNext')} aria-label={strings.next} onclick={() => speech.next()}>
      <SkipForward size={16} />
    </button>
    <span class="separator"></span>
    <button class="icon-button" title={strings.slower} aria-label={strings.slower} onclick={() => speech.changeRate(-1)}>
      <Minus size={16} />
    </button>
    <span class="value">{strings.rate(settings.values.ttsRate)}</span>
    <button class="icon-button" title={strings.faster} aria-label={strings.faster} onclick={() => speech.changeRate(1)}>
      <Plus size={16} />
    </button>
    <button class="icon-button" title={strings.stop} aria-label={strings.stop} onclick={() => speech.close()}>
      <X size={16} />
    </button>
  </div>
{:else if speech.error}
  <div class="read-aloud message" role="alert">
    <span>{speech.error}</span>
    <button class="icon-button" title={strings.close} aria-label={strings.close} onclick={() => speech.close()}>
      <X size={16} />
    </button>
  </div>
{/if}

<style>
  .read-aloud {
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
    transform: translateX(-50%);
  }

  .message {
    gap: 8px;
    width: max-content;
    max-width: min(520px, calc(100% - 32px));
    padding-left: 14px;
    border-radius: 12px;
    font-size: 13px;
  }

  .separator {
    width: 1px;
    height: 18px;
    margin: 0 4px;
    background: var(--border);
  }

  .value {
    min-width: 3em;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    text-align: center;
  }
</style>
