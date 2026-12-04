<script lang="ts">
  import ArrowRight from '@lucide/svelte/icons/arrow-right';
  import X from '@lucide/svelte/icons/x';
  import { t } from '../lib/i18n';
  import { reader } from './state.svelte';

  /** Отступ окна от ссылки и от краёв окна, px. */
  const GAP = 8;
  const WIDTH = 420;
  const MAX_HEIGHT = 360;
  /** Под ссылкой меньше места — окно над ней (если там просторнее). */
  const MIN_BELOW = 200;

  const strings = t.reader.footnote;
  const note = reader.footnote;

  const place = $derived.by(() => {
    const anchor = note.anchor;
    if (!anchor) return null;
    const width = Math.min(WIDTH, innerWidth - 2 * GAP);
    const left = Math.max(GAP, Math.min((anchor.left + anchor.right - width) / 2, innerWidth - width - GAP));
    const below = innerHeight - anchor.bottom - 2 * GAP;
    const above = anchor.top - 2 * GAP;
    if (below >= MIN_BELOW || below >= above) {
      const top = Math.min(anchor.bottom + GAP, innerHeight - GAP - 80);
      return { left, width, top, bottom: null, maxHeight: Math.min(MAX_HEIGHT, innerHeight - top - GAP) };
    }
    return { left, width, top: null, bottom: innerHeight - anchor.top + GAP, maxHeight: Math.min(MAX_HEIGHT, above) };
  });

  function onClick(e: MouseEvent) {
    const link = (e.target as Element | null)?.closest?.('a[href]');
    if (!link) return;
    e.preventDefault();
    reader.footnoteLink(link.getAttribute('href') ?? '');
  }
</script>

{#if note.anchor && place}
  <div
    class="footnote-popup"
    role="dialog"
    aria-label={strings.label}
    style:left="{place.left}px"
    style:width="{place.width}px"
    style:top={place.top === null ? null : `${place.top}px`}
    style:bottom={place.bottom === null ? null : `${place.bottom}px`}
    style:max-height="{place.maxHeight}px"
  >
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (ссылки сноски — обычные <a>: Enter на них — тот же click) -->
    <div class="body" onclick={onClick}>{@html note.html}</div>
    <div class="actions">
      <button type="button" class="icon-button" title={strings.goTo} aria-label={strings.goTo} onclick={() => reader.footnoteGo()}>
        <ArrowRight size={16} />
      </button>
      <button type="button" class="icon-button" title={strings.close} aria-label={strings.close} onclick={() => note.close()}>
        <X size={16} />
      </button>
    </div>
  </div>
{/if}

<style>
  .footnote-popup {
    position: fixed;
    z-index: 36;
    display: flex;
    overflow: hidden;
    border: 1px solid var(--border-strong);
    border-radius: 8px;
    background: var(--panel);
    color: var(--text);
    box-shadow: var(--shadow);
  }

  .body {
    flex: 1 1 auto;
    min-width: 0;
    overflow-y: auto;
    padding: 10px 4px 10px 14px;
    font-size: 15px;
    line-height: 1.45;
    user-select: text;
    overflow-wrap: anywhere;
  }

  .body :global(p) {
    margin: 0.35em 0;
  }

  .body :global(:first-child) {
    margin-top: 0;
  }

  .body :global(:last-child) {
    margin-bottom: 0;
  }

  .body :global(img) {
    max-width: 100%;
    height: auto;
  }

  .body :global(a) {
    color: var(--accent);
  }

  .actions {
    display: flex;
    flex: none;
    flex-direction: column;
    gap: 2px;
    padding: 4px;
  }

  .icon-button {
    width: 28px;
    height: 28px;
  }
</style>
