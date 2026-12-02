<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { t } from '../lib/i18n';

  interface Props {
    value: string;
    onsave: (note: string) => void;
    oncancel: () => void;
  }

  let { value, onsave, oncancel }: Props = $props();
  // svelte-ignore state_referenced_locally (начальный текст: при закрытии редактора выделения может уже не быть)
  const initial = value;
  let text = $state(initial);
  let area = $state<HTMLTextAreaElement>();
  /** Заметку сохранили или отменили явно: кнопкой, Ctrl+Enter или Esc. */
  let done = false;

  onMount(() => {
    area?.focus();
    area?.setSelectionRange(text.length, text.length);
  });

  // Редактор закрыли щелчком мимо него: написанное сохраняется, а не пропадает. Текст — из поля:
  // при закрытии состояние Svelte ещё прежнее, если ввод был в том же такте.
  onDestroy(() => {
    const current = area?.value ?? text;
    if (!done && current.trim() !== initial.trim()) onsave(current);
  });

  function save() {
    done = true;
    onsave(text);
  }

  function cancel() {
    done = true;
    oncancel();
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      // Esc закрывает только редактор, а не панель и не полноэкранный режим.
      e.preventDefault();
      e.stopPropagation();
      cancel();
    } else if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      save();
    }
  }
</script>

<div class="note-editor">
  <textarea class="field" rows="4" bind:this={area} bind:value={text} placeholder={t.reader.highlights.notePlaceholder} {onkeydown}></textarea>
  <div class="buttons">
    <span class="hint muted">{t.reader.highlights.noteHint}</span>
    <button class="button" onclick={cancel}>{t.reader.highlights.cancel}</button>
    <button class="button primary" onclick={save}>{t.reader.highlights.save}</button>
  </div>
</div>

<style>
  .note-editor {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  textarea {
    min-height: 72px;
    max-height: 40vh;
  }

  .buttons {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .hint {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-size: 11px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .button {
    height: 26px;
    padding: 0 10px;
  }
</style>
