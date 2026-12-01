<script lang="ts">
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import X from '@lucide/svelte/icons/x';
  import { ask } from '@tauri-apps/plugin-dialog';
  import { onDestroy, onMount } from 'svelte';
  import { api, type BookIssue, type CheckReport, type LibraryFix } from '../api';
  import { errorText } from '../errors';
  import { t } from '../i18n';
  import { jobs } from '../state/jobs.svelte';
  import { library } from '../state/library.svelte';
  import { ui } from '../state/ui.svelte';

  type BookSection = 'missingDirs' | 'missingFiles' | 'wrongSizes' | 'noFormats' | 'missingCovers' | 'missingThumbs';
  type PathSection = 'extraFiles' | 'extraDirs';

  const BOOK_SECTIONS: { key: BookSection; fix: LibraryFix | null }[] = [
    { key: 'missingDirs', fix: null },
    { key: 'missingFiles', fix: 'missingFiles' },
    { key: 'wrongSizes', fix: 'wrongSizes' },
    { key: 'missingCovers', fix: 'missingCovers' },
    { key: 'missingThumbs', fix: 'missingThumbs' },
    { key: 'noFormats', fix: null },
  ];
  const PATH_SECTIONS: PathSection[] = ['extraFiles', 'extraDirs'];
  /** Сколько записей раздела показывать (в отчёте их до 1000). */
  const SHOWN = 100;

  let dialog: HTMLDialogElement;
  let jobId = $state<number | null>(null);
  let report = $state<CheckReport | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  const job = $derived(jobId === null ? null : (jobs.active.find((j) => j.id === jobId) ?? null));
  const problems = $derived(report === null ? 0 : count(report));

  function count(r: CheckReport): number {
    let n = r.database.length;
    for (const s of BOOK_SECTIONS) n += r[s.key].length;
    for (const key of PATH_SECTIONS) n += r[key].length;
    return n;
  }

  onMount(() => {
    dialog.showModal();
    void run();
  });

  // Окно закрыли до конца проверки — она больше не нужна.
  onDestroy(() => {
    if (jobId !== null) jobs.cancel(jobId);
  });

  async function run() {
    report = null;
    error = null;
    try {
      const id = await api.checkLibrary();
      jobId = id;
      const done = await jobs.wait(id);
      if (jobId !== id) return;
      jobId = null;
      if (done.state === 'done') report = done.result as CheckReport;
      else if (done.state === 'failed') error = errorText(done.error);
      else error = t.check.cancelled;
    } catch (err) {
      error = errorText(err);
    }
  }

  async function fix(key: BookSection, what: LibraryFix) {
    if (!report || busy) return;
    const issues = report[key];
    busy = true;
    try {
      const fixed = await api.fixLibrary(what, issues);
      ui.notify(t.check.fixed(fixed));
      // Исправлено не всё — проверяем заново, чтобы показать, что осталось.
      if (fixed < issues.length) void run();
      else report = { ...report, [key]: [] };
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function trash(key: PathSection) {
    if (!report || busy) return;
    const paths = report[key];
    const confirmed = await ask(t.check.trashConfirm(paths.length), {
      title: t.check.title,
      kind: 'warning',
      okLabel: t.check.trash,
      cancelLabel: t.check.cancel,
    });
    if (!confirmed || !report) return;
    busy = true;
    try {
      const failed = await api.trashExtra(paths);
      if (failed > 0) {
        ui.notify(t.check.trashFailed(failed));
        void run();
      } else {
        ui.notify(t.check.trashed(paths.length));
        report = { ...report, [key]: [] };
      }
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  /** Книги раздела — в списке (поиск по номерам). */
  function show(issues: BookIssue[]) {
    const ids = [...new Set(issues.map((i) => i.id))];
    void library.search(`id:${ids.join(',')}`);
    dialog.close();
  }

  function openBook(id: number) {
    ui.editor = { kind: 'single', id, index: null };
  }
</script>

<dialog bind:this={dialog} class="modal" onclose={() => (ui.checkOpen = false)} aria-labelledby="check-title">
  <form method="dialog">
    <header>
      <h2 id="check-title">{t.check.title}</h2>
      <button
        type="button"
        class="icon-button"
        aria-label={t.check.close}
        title={t.check.close}
        onclick={() => dialog.close()}
      >
        <X size={16} />
      </button>
    </header>

    <div class="body">
      {#if error}
        <p class="error">{error}</p>
      {:else if report === null}
        <p class="muted">{job && job.total > 0 ? t.check.progress(job.done, job.total) : t.check.running}</p>
        <progress max={job?.total || 1} value={job?.done ?? 0}></progress>
      {:else if problems === 0}
        <p class="ok"><CircleCheck size={18} />{t.check.ok(report.books)}</p>
      {:else}
        <p>{t.check.found(report.books, problems)}</p>
        {#if report.truncated}
          <p class="muted note">{t.check.truncated}</p>
        {/if}
        {#if report.database.length > 0}
          <section>
            <h3>{t.check.database}</h3>
            <p class="muted note">{t.check.databaseHint}</p>
            <ul>
              {#each report.database as line, i (i)}
                <li><code>{line}</code></li>
              {/each}
            </ul>
          </section>
        {/if}
        {#each BOOK_SECTIONS as section (section.key)}
          {@const issues = report[section.key]}
          {#if issues.length > 0}
            <section>
              <div class="section-head">
                <h3>{t.check.sections[section.key]}<span class="count">{issues.length}</span></h3>
                <div class="actions">
                  <button type="button" class="button" onclick={() => show(issues)}>{t.check.show}</button>
                  {#if section.fix}
                    {@const what = section.fix}
                    <button type="button" class="button" disabled={busy} onclick={() => fix(section.key, what)}>
                      {t.check.fixes[what]}
                    </button>
                  {/if}
                </div>
              </div>
              <p class="muted note">{t.check.hints[section.key]}</p>
              <ul>
                {#each issues.slice(0, SHOWN) as issue (`${issue.id}:${issue.detail}`)}
                  <li>
                    <button type="button" class="link" title={t.check.openBook} onclick={() => openBook(issue.id)}>
                      {issue.title}
                    </button>
                    {#if issue.detail}
                      <span class="muted detail">{issue.detail}</span>
                    {/if}
                  </li>
                {/each}
                {#if issues.length > SHOWN}
                  <li class="muted">{t.check.more(issues.length - SHOWN)}</li>
                {/if}
              </ul>
            </section>
          {/if}
        {/each}
        {#each PATH_SECTIONS as key (key)}
          {@const paths = report[key]}
          {#if paths.length > 0}
            <section>
              <div class="section-head">
                <h3>{t.check.sections[key]}<span class="count">{paths.length}</span></h3>
                <div class="actions">
                  <button type="button" class="button" disabled={busy} onclick={() => trash(key)}>{t.check.trash}</button>
                </div>
              </div>
              <p class="muted note">{t.check.hints[key]}</p>
              <ul>
                {#each paths.slice(0, SHOWN) as path (path)}
                  <li><code>{path}</code></li>
                {/each}
                {#if paths.length > SHOWN}
                  <li class="muted">{t.check.more(paths.length - SHOWN)}</li>
                {/if}
              </ul>
            </section>
          {/if}
        {/each}
      {/if}
    </div>

    <footer>
      <button type="button" class="button" disabled={report === null && error === null} onclick={() => void run()}>
        {t.check.again}
      </button>
      <button type="button" class="button primary" onclick={() => dialog.close()}>{t.check.close}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(680px, calc(100vw - 32px));
  }

  .body {
    min-height: 110px;
    padding: 14px 16px 16px;
    overflow: auto;
  }

  progress {
    width: 100%;
    margin-top: 10px;
    accent-color: var(--accent);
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

  section {
    margin-top: 16px;
  }

  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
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

  .actions {
    display: flex;
    flex: none;
    gap: 6px;
  }

  .note {
    margin-top: 3px;
    font-size: 12px;
  }

  ul {
    max-height: 168px;
    margin-top: 6px;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  li {
    padding: 3px 8px;
    overflow-wrap: anywhere;
  }

  li + li {
    border-top: 1px solid var(--border);
  }

  .link {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    text-align: left;
    cursor: pointer;
  }

  .detail {
    margin-left: 6px;
    font-size: 12px;
  }

  code {
    font-family: Consolas, 'Cascadia Mono', monospace;
    font-size: 12px;
  }

  .error {
    color: var(--icon-remove);
  }
</style>
