<script lang="ts">
  import { tick } from 'svelte';
  import { fold } from '../text';

  interface Props {
    value: string;
    /** Варианты для подсказок (имена авторов, серий, тегов). */
    options: readonly string[];
    /** Несколько значений через разделитель: подсказки — для значения под курсором. */
    separator?: '&' | ',';
    id?: string;
    placeholder?: string;
  }

  let { value = $bindable(), options, separator, id, placeholder }: Props = $props();

  const MAX_SUGGESTIONS = 8;
  const listId = $props.id();

  let input: HTMLInputElement;
  let open = $state(false);
  let active = $state(0);
  let suggestions = $state<string[]>([]);
  let place = $state({ left: 0, top: 0, width: 0 });

  const folded = $derived(options.map((name) => ({ name, key: fold(name) })));

  /** Значение под курсором: его границы в строке. */
  function segment(): { start: number; end: number } {
    if (!separator) return { start: 0, end: value.length };
    const caret = input.selectionStart ?? value.length;
    const start = value.lastIndexOf(separator, caret - 1) + 1;
    const next = value.indexOf(separator, caret);
    return { start, end: next < 0 ? value.length : next };
  }

  function update() {
    const { start, end } = segment();
    const needle = fold(value.slice(start, end));
    if (!needle) {
      open = false;
      return;
    }
    // Уже введённые значения не предлагаем.
    const taken = new Set(separator ? value.split(separator).map(fold) : [needle]);
    const first: string[] = [];
    const rest: string[] = [];
    for (const { name, key } of folded) {
      if (taken.has(key)) continue;
      if (key.startsWith(needle)) first.push(name);
      else if (rest.length < MAX_SUGGESTIONS && key.includes(needle)) rest.push(name);
      if (first.length >= MAX_SUGGESTIONS) break;
    }
    suggestions = [...first, ...rest].slice(0, MAX_SUGGESTIONS);
    active = 0;
    open = suggestions.length > 0;
    if (open) {
      const r = input.getBoundingClientRect();
      place = { left: r.left, top: r.bottom + 2, width: r.width };
    }
  }

  async function accept(name: string) {
    const { start, end } = segment();
    const before = value.slice(0, start);
    const lead = separator && start > 0 ? ' ' : '';
    value = before + lead + name + value.slice(end);
    open = false;
    const caret = before.length + lead.length + name.length;
    await tick();
    input.setSelectionRange(caret, caret);
  }

  function onkeydown(e: KeyboardEvent) {
    if (!open) return;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      active = (active + (e.key === 'ArrowDown' ? 1 : -1) + suggestions.length) % suggestions.length;
    } else if (e.key === 'Enter' || e.key === 'Tab') {
      void accept(suggestions[active]);
    } else if (e.key === 'Escape') {
      // Закрыть только подсказки, а не весь диалог.
      open = false;
    } else {
      return;
    }
    e.preventDefault();
    e.stopPropagation();
  }
</script>

<svelte:window onscrollcapture={() => (open = false)} onresize={() => (open = false)} />

<input
  bind:this={input}
  bind:value
  {id}
  {placeholder}
  class="field"
  autocomplete="off"
  spellcheck="false"
  role="combobox"
  aria-expanded={open}
  aria-autocomplete="list"
  aria-controls={listId}
  oninput={update}
  {onkeydown}
  onblur={() => (open = false)}
/>
{#if open}
  <ul
    class="suggest"
    id={listId}
    role="listbox"
    style:left="{place.left}px"
    style:top="{place.top}px"
    style:min-width="{place.width}px"
  >
    {#each suggestions as name, i (name)}
      <li
        role="option"
        aria-selected={i === active}
        tabindex="-1"
        class:active={i === active}
        onmousedown={(e) => {
          e.preventDefault();
          void accept(name);
        }}
        onmousemove={() => (active = i)}
      >
        {name}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .suggest {
    position: fixed;
    z-index: 60;
    max-width: 420px;
    padding: 4px 0;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  li {
    padding: 4px 10px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  li.active {
    background: var(--selected);
    color: var(--selected-text);
  }
</style>
