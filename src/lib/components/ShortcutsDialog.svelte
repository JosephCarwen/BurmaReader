<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { onMount } from 'svelte';
  import { COMMAND_GROUPS, COMMAND_IDS, commandGroup, shortcuts, type CommandId } from '../commands.svelte';
  import { t } from '../i18n';
  import { assignable, comboOf, keyLabel } from '../keys';
  import { ui } from '../state/ui.svelte';

  const text = t.commands;
  let dialog: HTMLDialogElement;
  /** Команда, которой записывается клавиша (следующее нажатие). */
  let capturing = $state<CommandId | null>(null);
  /** Клавиша перешла от другой команды — сказать об этом. */
  let moved = $state<{ combo: string; from: CommandId } | null>(null);

  onMount(() => {
    dialog.showModal();
    return stopCapture;
  });

  function capture(id: CommandId) {
    stopCapture();
    moved = null;
    capturing = id;
    window.addEventListener('keydown', onCaptureKey, true);
  }

  function stopCapture() {
    capturing = null;
    window.removeEventListener('keydown', onCaptureKey, true);
  }

  /** Нажатие при записи не доходит до окна; Esc отменяет запись (окно не закрывается). */
  function onCaptureKey(e: KeyboardEvent) {
    e.preventDefault();
    e.stopImmediatePropagation();
    if (e.key === 'Escape') {
      stopCapture();
      return;
    }
    const combo = comboOf(e);
    const id = capturing;
    if (!combo || !id || !assignable(combo)) return;
    const from = shortcuts.assign(id, combo);
    moved = from ? { combo, from } : null;
    stopCapture();
  }
</script>

<dialog bind:this={dialog} class="modal" onclose={() => (ui.shortcutsOpen = false)} aria-labelledby="shortcuts-title">
  <form method="dialog">
    <header>
      <h2 id="shortcuts-title">{text.shortcuts.title}</h2>
      <button class="icon-button" aria-label={text.shortcuts.close} title={text.shortcuts.close}>
        <X size={16} />
      </button>
    </header>

    <div class="body">
      <p class="muted note">{text.shortcuts.hint}</p>
      {#if moved}
        <p class="note moved">{text.shortcuts.moved(keyLabel(moved.combo), text.names[moved.from])}</p>
      {/if}
      {#each COMMAND_GROUPS as group (group)}
        <h3>{text.groups[group]}</h3>
        <ul class="keys">
          {#each COMMAND_IDS.filter((id) => commandGroup(id) === group) as id (id)}
            <li>
              <span class="action">{text.names[id]}</span>
              <span class="combos">
                {#each shortcuts.keys[id] as combo (combo)}
                  <button
                    type="button"
                    class="combo"
                    title={text.shortcuts.removeKey}
                    aria-label={text.shortcuts.removeKeyLabel(keyLabel(combo))}
                    onclick={() => shortcuts.remove(id, combo)}
                  >
                    {keyLabel(combo)}<X size={11} />
                  </button>
                {/each}
                <button
                  type="button"
                  class="combo add"
                  class:capturing={capturing === id}
                  title={text.shortcuts.addKeyHint}
                  aria-label={text.shortcuts.addKey(text.names[id])}
                  onclick={() => (capturing === id ? stopCapture() : capture(id))}
                >
                  {capturing === id ? text.shortcuts.pressKey : '+'}
                </button>
              </span>
            </li>
          {/each}
        </ul>
      {/each}
    </div>

    <footer>
      <button type="button" class="button" onclick={() => ((moved = null), shortcuts.reset())}>{text.shortcuts.reset}</button>
      <button class="button primary">{text.shortcuts.close}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(560px, calc(100vw - 32px));
  }

  .body {
    max-height: min(560px, 70vh);
    padding: 10px 16px 14px;
    overflow-y: auto;
  }

  .note {
    margin: 0 0 8px;
    font-size: 12px;
  }

  .moved {
    color: var(--accent);
  }

  h3 {
    margin: 12px 0 4px;
    font-size: 12px;
    color: var(--text-muted);
    text-transform: uppercase;
  }

  .keys {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .keys li {
    display: flex;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
    padding: 3px 0;
  }

  .combos {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    justify-content: flex-end;
  }

  .combo {
    display: inline-flex;
    gap: 4px;
    align-items: center;
    padding: 2px 8px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--surface);
    color: var(--text);
    font-size: 12px;
    cursor: pointer;
  }

  .combo:hover {
    border-color: var(--border-strong);
  }

  .combo.add {
    color: var(--text-muted);
  }

  .combo.capturing {
    border-color: var(--accent);
    color: var(--accent);
  }

  footer {
    display: flex;
    justify-content: space-between;
  }
</style>
