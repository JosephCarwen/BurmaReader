<script module lang="ts">
  export type MenuEntry =
    | { kind: 'title'; label: string }
    | { kind: 'separator' }
    /** Флажок: меню не закрывается, можно переключить несколько. */
    | { kind: 'check'; label: string; checked: boolean; disabled?: boolean; action: () => void }
    /** Выбор одного из вариантов: меню закрывается. */
    | { kind: 'radio'; label: string; checked: boolean; disabled?: boolean; action: () => void }
    | { kind: 'action'; label: string; disabled?: boolean; action: () => void };
</script>

<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import { onMount } from 'svelte';

  interface Props {
    x: number;
    y: number;
    items: MenuEntry[];
    onclose: () => void;
  }

  let { x, y, items, onclose }: Props = $props();

  let menu: HTMLDivElement;
  // svelte-ignore state_referenced_locally (место задаётся один раз, при открытии)
  let left = $state(x);
  // svelte-ignore state_referenced_locally
  let top = $state(y);

  onMount(() => {
    // Меню не должно выходить за окно.
    const r = menu.getBoundingClientRect();
    left = Math.max(4, Math.min(x, window.innerWidth - r.width - 4));
    top = Math.max(4, Math.min(y, window.innerHeight - r.height - 4));
    focusAt(0);
  });

  const buttons = () => [...menu.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')];

  function focusAt(index: number) {
    const list = buttons();
    if (list.length > 0) list[(index + list.length) % list.length].focus();
  }

  function onkeydown(e: KeyboardEvent) {
    const at = buttons().indexOf(document.activeElement as HTMLButtonElement);
    switch (e.key) {
      case 'ArrowDown':
        focusAt(at + 1);
        break;
      case 'ArrowUp':
        focusAt(at < 0 ? -1 : at - 1);
        break;
      case 'Home':
        focusAt(0);
        break;
      case 'End':
        focusAt(-1);
        break;
      case 'Escape':
      case 'Tab':
        onclose();
        break;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  }

  function activate(item: Extract<MenuEntry, { action: () => void }>) {
    item.action();
    if (item.kind !== 'check') onclose();
  }

  function onWindowPointerDown(e: PointerEvent) {
    if (!menu.contains(e.target as Node)) onclose();
  }
</script>

<svelte:window onpointerdown={onWindowPointerDown} onblur={onclose} onresize={onclose} />

<div
  class="menu"
  role="menu"
  tabindex="-1"
  bind:this={menu}
  style:left="{left}px"
  style:top="{top}px"
  {onkeydown}
  oncontextmenu={(e) => e.preventDefault()}
>
  {#each items as item, i (i)}
    {#if item.kind === 'title'}
      <div class="title">{item.label}</div>
    {:else if item.kind === 'separator'}
      <div class="separator" role="separator"></div>
    {:else}
      <button
        class="item"
        role={item.kind === 'check' ? 'menuitemcheckbox' : item.kind === 'radio' ? 'menuitemradio' : 'menuitem'}
        aria-checked={item.kind === 'action' ? undefined : item.checked}
        disabled={item.disabled}
        tabindex="-1"
        onclick={() => activate(item)}
      >
        <span class="mark">
          {#if item.kind !== 'action' && item.checked}<Check size={14} />{/if}
        </span>
        <span class="label">{item.label}</span>
      </button>
    {/if}
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 50;
    min-width: 180px;
    max-height: calc(100vh - 8px);
    overflow: auto;
    padding: 4px 0;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface);
    box-shadow: var(--shadow);
    outline: none;
  }

  .title {
    padding: 4px 12px 6px;
    font-size: 11px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .separator {
    height: 1px;
    margin: 4px 0;
    background: var(--border);
  }

  .item {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    height: 26px;
    padding: 0 16px 0 8px;
    border: none;
    background: transparent;
    text-align: left;
    white-space: nowrap;
  }

  .item:hover:not(:disabled),
  .item:focus-visible {
    background: var(--selected);
    color: var(--selected-text);
    outline: none;
  }

  .item:disabled {
    opacity: 0.5;
  }

  .mark {
    display: inline-flex;
    width: 16px;
    color: var(--accent);
  }

  .item:hover:not(:disabled) .mark,
  .item:focus-visible .mark {
    color: inherit;
  }
</style>
