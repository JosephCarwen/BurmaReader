<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { COMMAND_IDS, commandEnabled, commandGroup, runCommand, shortcuts, type CommandId } from '../commands.svelte';
  import { t } from '../i18n';
  import { keyLabel } from '../keys';
  import { ui } from '../state/ui.svelte';

  const text = t.commands;
  let dialog: HTMLDialogElement;
  let list = $state<HTMLUListElement>();
  let query = $state('');
  let active = $state(0);

  /** Без регистра, ё = е; все слова запроса — в названии или группе команды (в любом порядке). */
  const fold = (s: string) => s.toLocaleLowerCase(t.locale).replaceAll('ё', 'е');
  const items = COMMAND_IDS.filter((id) => id !== 'palette').map((id) => ({
    id,
    name: text.names[id] ?? id,
    haystack: fold(`${text.names[id] ?? id} ${text.groups[commandGroup(id)]} ${id}`),
    enabled: commandEnabled(id),
  }));

  const found = $derived.by(() => {
    const words = fold(query).split(/\s+/).filter(Boolean);
    const matching = items.filter((item) => words.every((w) => item.haystack.includes(w)));
    // Доступные сейчас — выше, начало названия совпало — выше.
    const first = words[0] ?? '';
    const rank = (item: (typeof items)[number]) =>
      (item.enabled ? 0 : 2) + (first && fold(item.name).startsWith(first) ? 0 : 1);
    return matching.map((item, i) => ({ item, i })).sort((a, b) => rank(a.item) - rank(b.item) || a.i - b.i).map((x) => x.item);
  });

  $effect(() => {
    void query;
    active = 0;
  });

  onMount(() => dialog.showModal());

  function run(id: CommandId) {
    dialog.close();
    // Окно палитры закрыто — команда открывает свои окна и меню уже без неё.
    void tick().then(() => runCommand(id));
  }

  async function move(step: number) {
    if (found.length === 0) return;
    active = (active + step + found.length) % found.length;
    await tick();
    list?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' });
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      void move(e.key === 'ArrowDown' ? 1 : -1);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const item = found[active];
      if (item?.enabled) run(item.id);
    }
  }
</script>

<dialog bind:this={dialog} class="palette" onclose={() => (ui.paletteOpen = false)} aria-label={text.palette.label}>
  <!-- svelte-ignore a11y_autofocus -->
  <input
    class="field"
    bind:value={query}
    placeholder={text.palette.placeholder}
    spellcheck="false"
    autofocus
    role="combobox"
    aria-expanded="true"
    aria-controls="palette-list"
    aria-activedescendant={found[active] ? `palette-${found[active].id}` : undefined}
    {onkeydown}
  />
  <ul id="palette-list" role="listbox" bind:this={list}>
    {#each found as item, i (item.id)}
      <li
        id="palette-{item.id}"
        role="option"
        aria-selected={i === active}
        aria-disabled={!item.enabled}
        title={item.enabled ? undefined : text.palette.unavailable}
        onmousemove={() => (active = i)}
        onmousedown={(e) => e.preventDefault()}
        onclick={() => item.enabled && run(item.id)}
        onkeydown={() => {}}
      >
        <span class="name">{item.name}</span>
        <span class="group">{text.groups[commandGroup(item.id)]}</span>
        {#each shortcuts.keys[item.id].slice(0, 2) as combo (combo)}
          <kbd>{keyLabel(combo)}</kbd>
        {/each}
      </li>
    {:else}
      <li class="empty muted">{text.palette.empty}</li>
    {/each}
  </ul>
</dialog>

<style>
  .palette {
    width: min(560px, calc(100vw - 32px));
    margin: 12vh auto auto;
    padding: 8px;
    border: 1px solid var(--border-strong);
    border-radius: 10px;
    background: var(--panel);
    color: var(--text);
    box-shadow: var(--shadow);
  }

  .palette::backdrop {
    background: rgb(0 0 0 / 25%);
  }

  input {
    width: 100%;
    font-size: 14px;
  }

  ul {
    max-height: min(420px, 60vh);
    margin: 6px 0 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  li {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 6px 10px;
    border-radius: 6px;
    cursor: pointer;
  }

  li[aria-selected='true'] {
    background: var(--hover);
  }

  li[aria-disabled='true'] {
    color: var(--text-muted);
    cursor: default;
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .group {
    color: var(--text-muted);
    font-size: 12px;
  }

  kbd {
    padding: 1px 6px;
    border: 1px solid var(--border);
    border-radius: 4px;
    font: inherit;
    font-size: 11px;
    color: var(--text-muted);
  }

  .empty {
    cursor: default;
  }
</style>
