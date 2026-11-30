<script lang="ts">
  import { t } from '../i18n';
  import { layout, PANEL_LIMITS } from '../state/layout.svelte';

  let { side }: { side: 'left' | 'right' } = $props();

  const KEY_STEP = 16;
  const limits = $derived(PANEL_LIMITS[side]);
  const width = $derived(side === 'left' ? layout.leftWidth : layout.rightWidth);
  /** Направление: тянем вправо — левая панель шире, правая уже. */
  const dir = $derived(side === 'left' ? 1 : -1);
  let dragging = $state(false);

  function setWidth(value: number) {
    const w = Math.min(limits.max, Math.max(limits.min, Math.round(value)));
    if (side === 'left') layout.leftWidth = w;
    else layout.rightWidth = w;
  }

  function onpointerdown(e: PointerEvent) {
    if (e.button !== 0) return;
    e.preventDefault();
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    const startX = e.clientX;
    const startWidth = width;
    dragging = true;
    const move = (ev: PointerEvent) => setWidth(startWidth + dir * (ev.clientX - startX));
    const up = () => {
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', up);
      handle.removeEventListener('pointercancel', up);
      dragging = false;
      layout.save();
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', up);
    handle.addEventListener('pointercancel', up);
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    e.preventDefault();
    setWidth(width + (e.key === 'ArrowRight' ? KEY_STEP : -KEY_STEP) * dir);
    layout.save();
  }
</script>

<!-- Фокусируемый separator с aria-valuenow — интерактивный виджет по WAI-ARIA (паттерн window splitter),
     но правила a11y в Svelte считают separator неинтерактивным. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class="splitter"
  class:dragging
  role="separator"
  aria-orientation="vertical"
  aria-label={side === 'left' ? t.layout.resizeFilters : t.layout.resizeDetails}
  aria-valuenow={width}
  aria-valuemin={limits.min}
  aria-valuemax={limits.max}
  tabindex="0"
  {onpointerdown}
  {onkeydown}
></div>

<style>
  .splitter {
    position: relative;
    flex: none;
    width: 1px;
    background: var(--border);
    outline: none;
  }

  /* Широкая невидимая зона захвата поверх тонкой линии. */
  .splitter::after {
    content: '';
    position: absolute;
    inset: 0 -3px;
    z-index: 5;
    cursor: col-resize;
  }

  .splitter:hover,
  .splitter.dragging,
  .splitter:focus-visible {
    background: var(--accent);
  }
</style>
