<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { t } from '../lib/i18n';
  import { reader } from './state.svelte';

  const strings = t.reader.statusNotice;
  const notice = reader.statusNotice;
</script>

<!-- «Книга отмечена как прочитанная» с отменой и короткие сообщения (картинка скопирована, файл сохранён):
     сверху, чтобы не закрывать панели чтения вслух и автопрокрутки. -->
{#if notice.change}
  <div class="status-notice" role="status">
    <span>{strings.read}</span>
    <button class="button" onclick={() => notice.undo()}>{strings.undo}</button>
    <button class="icon-button" title={strings.close} aria-label={strings.close} onclick={() => notice.close()}>
      <X size={16} />
    </button>
  </div>
{:else if reader.toast}
  <div class="status-notice" role="status">
    <span class="toast">{reader.toast}</span>
    <button class="icon-button" title={strings.close} aria-label={strings.close} onclick={() => reader.hideToast()}>
      <X size={16} />
    </button>
  </div>
{:else if reader.external && !reader.externalClosed}
  <!-- Файл открыт без импорта («Открыть с помощью»). -->
  <div class="status-notice" role="status">
    <span>{strings.external}</span>
    <button class="button" disabled={reader.adding} onclick={() => void reader.addToLibrary()}>
      {reader.adding ? strings.adding : strings.add}
    </button>
    <button class="icon-button" title={strings.close} aria-label={strings.close} onclick={() => (reader.externalClosed = true)}>
      <X size={16} />
    </button>
  </div>
{/if}

<style>
  .status-notice {
    position: absolute;
    top: 12px;
    left: 50%;
    z-index: 26;
    display: flex;
    align-items: center;
    gap: 8px;
    width: max-content;
    max-width: calc(100% - 32px);
    padding: 3px 6px 3px 14px;
    border: 1px solid var(--border-strong);
    border-radius: 12px;
    background: var(--panel);
    box-shadow: var(--shadow);
    font-size: 13px;
    transform: translateX(-50%);
  }

  /* Путь сохранённого файла бывает длинным. */
  .toast {
    overflow-wrap: anywhere;
  }
</style>
