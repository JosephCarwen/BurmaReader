<script lang="ts">
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import X from '@lucide/svelte/icons/x';
  import { onMount } from 'svelte';
  import { api, type MoonBook, type MoonPreview, type MoonSummary } from '../api';
  import { errorText } from '../errors';
  import { fmt, t } from '../i18n';
  import { ui } from '../state/ui.svelte';

  let { path }: { path: string } = $props();

  /** Сколько книг списка показывать. */
  const SHOWN = 300;

  let dialog: HTMLDialogElement;
  let preview = $state.raw<MoonPreview | null>(null);
  let summary = $state.raw<MoonSummary | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);

  const found = $derived(preview?.books.filter((b) => b.bookId !== null) ?? []);
  const missing = $derived(preview?.books.filter((b) => b.bookId === null) ?? []);
  const fileName = $derived(path.split(/[\\/]/).pop() ?? path);

  onMount(() => {
    dialog.showModal();
    api
      .moonPreview(path)
      .then((p) => (preview = p))
      .catch((err: unknown) => (error = errorText(err)));
  });

  async function transfer() {
    if (busy || found.length === 0) return;
    busy = true;
    try {
      summary = await api.moonImport(path);
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  function details(b: MoonBook): string {
    return t.moon.details(b.percent, b.highlights, b.notes, b.bookmarks, b.readMs > 0 ? fmt.duration(b.readMs) : null);
  }

  /** Перенесено: строки итога (нулевые не показываются). */
  const resultRows = $derived(
    summary
      ? (
          [
            [t.moon.result.books, summary.books],
            [t.moon.result.positions, summary.positions],
            [t.moon.result.highlights, summary.highlights],
            [t.moon.result.bookmarks, summary.bookmarks],
            [t.moon.result.days, summary.days],
            [t.moon.result.statuses, summary.statuses],
          ] as [string, number][]
        ).filter(([, n]) => n > 0)
      : [],
  );
</script>

<!-- Пока идёт перенос, окно не закрывается: иначе казалось бы, что перенос отменён. -->
<dialog
  bind:this={dialog}
  class="modal"
  onclose={() => (ui.moonBackup = null)}
  oncancel={(e) => busy && e.preventDefault()}
  aria-labelledby="moon-title"
>
  <form method="dialog">
    <header>
      <h2 id="moon-title">{t.moon.title}</h2>
      <button type="button" class="icon-button" aria-label={t.moon.close} title={t.moon.close} disabled={busy} onclick={() => dialog.close()}>
        <X size={16} />
      </button>
    </header>

    <div class="body">
      <p class="muted file" title={path}>{fileName}</p>
      {#if error}
        <p class="error">{error}</p>
      {:else if summary}
        <p class="ok"><CircleCheck size={18} />{t.moon.result.title}</p>
        <dl>
          {#each resultRows as [label, n] (label)}
            <dt>{label}</dt>
            <dd>{fmt.number(n)}</dd>
          {/each}
        </dl>
        {#if summary.keptPositions > 0}
          <p class="muted note">{t.moon.result.kept(summary.keptPositions)}</p>
        {/if}
        {#if summary.repeated > 0}
          <p class="muted note">{t.moon.result.repeated(summary.repeated)}</p>
        {/if}
        {#if summary.highlights + summary.bookmarks > 0}
          <p class="muted note">{t.moon.later}</p>
        {/if}
      {:else if preview === null}
        <p class="muted">{t.moon.reading}</p>
        <progress></progress>
      {:else if preview.books.length === 0}
        <p>{t.moon.empty}</p>
      {:else}
        <p class="muted note">{t.moon.intro}</p>
        <p class="summary">{t.moon.summary(found.length, preview.books.length)}</p>
        {#if found.length === 0}
          <p class="hint">{t.moon.nothing}</p>
        {:else}
          <section>
            <h3>{t.moon.found}<span class="count">{found.length}</span></h3>
            <ul>
              {#each found.slice(0, SHOWN) as b, i (i)}
                <li>
                  <span class="title">{b.libraryTitle ?? b.title}</span>
                  {#if b.format}<span class="format">{fmt.formatLabel(b.format)}</span>{/if}
                  {#if b.matchedBy === 'title'}
                    <span class="tag" title={t.moon.byTitleHint(b.file)}>{t.moon.byTitle}</span>
                  {/if}
                  <span class="muted detail">{details(b)}</span>
                  {#if b.problem}<span class="muted detail problem">{t.moon.problems[b.problem]}</span>{/if}
                </li>
              {/each}
              {#if found.length > SHOWN}
                <li class="muted">{t.moon.more(found.length - SHOWN)}</li>
              {/if}
            </ul>
          </section>
        {/if}
        {#if missing.length > 0}
          <section>
            <h3>{t.moon.missing}<span class="count">{missing.length}</span></h3>
            <ul>
              {#each missing.slice(0, SHOWN) as b, i (i)}
                <li>
                  <span class="title">{b.title}</span>
                  {#if b.author}<span class="muted">— {b.author}</span>{/if}
                  <span class="muted detail">{b.file}</span>
                  {#if b.problem}<span class="detail problem">{t.moon.problems[b.problem]}</span>{/if}
                </li>
              {/each}
              {#if missing.length > SHOWN}
                <li class="muted">{t.moon.more(missing.length - SHOWN)}</li>
              {/if}
            </ul>
          </section>
        {/if}
      {/if}
    </div>

    <footer>
      {#if summary || error}
        <button type="button" class="button primary" onclick={() => dialog.close()}>{summary ? t.moon.done : t.moon.close}</button>
      {:else}
        <button type="button" class="button" disabled={busy} onclick={() => dialog.close()}>{t.moon.cancel}</button>
        <button type="button" class="button primary" disabled={busy || found.length === 0} onclick={() => void transfer()}>
          {busy ? t.moon.transferring : t.moon.transfer}
        </button>
      {/if}
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(720px, calc(100vw - 32px));
  }

  .body {
    min-height: 110px;
    padding: 14px 16px 16px;
    overflow: auto;
  }

  .file {
    margin-bottom: 8px;
    overflow: hidden;
    font-size: 12px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  progress {
    width: 100%;
    margin-top: 10px;
    accent-color: var(--accent);
  }

  .summary {
    margin-top: 10px;
  }

  .hint {
    margin-top: 10px;
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--chip-bg);
  }

  .ok {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .ok :global(svg) {
    flex: none;
    color: var(--icon-add);
  }

  dl {
    display: grid;
    grid-template-columns: max-content auto;
    gap: 4px 16px;
    margin-top: 10px;
  }

  dd {
    font-variant-numeric: tabular-nums;
  }

  section {
    margin-top: 14px;
  }

  h3 {
    font-size: 13px;
    font-weight: 600;
  }

  .count {
    margin-left: 6px;
    padding: 1px 7px;
    border-radius: 9px;
    background: var(--chip-bg);
    color: var(--text-muted);
    font-size: 11px;
  }

  .note {
    margin-top: 6px;
    font-size: 12px;
  }

  ul {
    max-height: 220px;
    margin-top: 6px;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  li {
    padding: 4px 8px;
    overflow-wrap: anywhere;
  }

  li + li {
    border-top: 1px solid var(--border);
  }

  .format,
  .tag {
    margin-left: 6px;
    padding: 0 6px;
    border-radius: 8px;
    background: var(--chip-bg);
    color: var(--text-muted);
    font-size: 11px;
  }

  .detail {
    display: block;
    font-size: 12px;
  }

  .problem {
    color: var(--text-muted);
    font-style: italic;
  }

  .error {
    color: var(--icon-remove);
  }
</style>
