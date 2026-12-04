/** Фоновые задания ядра (src-tauri/src/jobs.rs): ход работы в строке состояния, итог — сообщением. */
import {
  api,
  events,
  type ConvertResult,
  type EditResult,
  type ExportResult,
  type JobInfo,
  type RenameResult,
  type SendResult,
} from '../api';
import { errorText } from '../errors';
import { fmt, t } from '../i18n';
import { ui } from './ui.svelte';

const isActive = (job: JobInfo) => job.state === 'queued' || job.state === 'running';

/**
 * Итог задания может прийти раньше, чем команда, поставившая его, вернёт номер: столько
 * итог ждёт, не захочет ли его кто-то (wait), прежде чем показаться сообщением.
 */
const CLAIM_MS = 150;

export function jobTitle(job: JobInfo): string {
  return t.jobs.titles[job.kind] ?? t.jobs.titles.other;
}

/** Ход задания для строки состояния (отправка на устройство — по объёму). */
export function progressText(job: JobInfo): string {
  const title = jobTitle(job);
  if (job.kind === 'sendToDevice' && job.total > 0) {
    return t.jobs.progressSize(title, fmt.size(job.done), fmt.size(job.total));
  }
  return t.jobs.progress(title, job.done, job.total);
}

/** Итог задания для сообщения. */
export function summary(job: JobInfo): string {
  const title = jobTitle(job);
  if (job.state === 'cancelled') return t.jobs.cancelled(title);
  if (job.state === 'failed') return t.jobs.failed(title, errorText(job.error));
  switch (job.kind) {
    case 'bulkEdit':
    case 'bulkReplace': {
      const result = job.result as EditResult;
      return result.notMoved > 0 ? t.editor.notMoved(result.notMoved) : t.editor.bulkDone(result.changed);
    }
    case 'catalogRename': {
      const result = job.result as RenameResult;
      return result.notMoved > 0 ? t.editor.notMoved(result.notMoved) : t.catalog.renamed(result.books, result.merged);
    }
    case 'relocateAll': {
      const notMoved = (job.result as { notMoved: number }).notMoved;
      return notMoved > 0 ? t.editor.notMoved(notMoved) : t.settings.templateDone;
    }
    case 'catalogRemove':
      return t.catalog.removed(job.result as number);
    case 'export': {
      const result = job.result as ExportResult;
      return t.exportBooks.done(result.books, result.files, result.failed);
    }
    case 'exportCsv':
      return t.exportBooks.csvDone(job.result as number);
    case 'convert': {
      const result = job.result as ConvertResult;
      const error = result.error ? t.convert.error(result.error.title, errorText(result.error)) : null;
      return t.convert.done(result, error);
    }
    case 'sendToDevice': {
      const result = job.result as SendResult;
      return t.devices.done(result, fmt.size(result.bytes));
    }
    default:
      return t.jobs.done(title);
  }
}

class JobsState {
  /** Задания в очереди и в работе, по порядку постановки. */
  active = $state.raw<JobInfo[]>([]);
  running = $derived(this.active.find((j) => j.state === 'running') ?? null);
  /** Итоги заданий по номеру (для тех, кто ждёт конкретное задание). */
  #waiters = new Map<number, (job: JobInfo) => void>();
  /** Завершённые задания, итог которых ещё никто не забрал. */
  #unclaimed = new Map<number, JobInfo>();

  async init(): Promise<void> {
    await events.onJob((job) => this.#update(job));
    const current = await api.jobs();
    this.active = current.filter(isActive);
  }

  #update(job: JobInfo): void {
    const others = this.active.filter((j) => j.id !== job.id);
    if (isActive(job)) {
      this.active = [...others, job].sort((a, b) => a.id - b.id);
      return;
    }
    this.active = others;
    const waiter = this.#waiters.get(job.id);
    if (waiter) {
      this.#waiters.delete(job.id);
      waiter(job);
      return;
    }
    this.#unclaimed.set(job.id, job);
    setTimeout(() => {
      if (this.#unclaimed.delete(job.id)) ui.notify(summary(job), job.state === 'failed' ? 6000 : 4000);
    }, CLAIM_MS);
  }

  /** Ждать итога задания (сообщение об итоге тогда не показывается). */
  wait(id: number): Promise<JobInfo> {
    const done = this.#unclaimed.get(id);
    if (done) {
      this.#unclaimed.delete(id);
      return Promise.resolve(done);
    }
    return new Promise((resolve) => {
      this.#waiters.set(id, resolve);
      // Итог мог прийти ещё раньше и уйти в сообщение: тогда он есть в списке ядра.
      api
        .jobs()
        .then((all) => {
          const job = all.find((j) => j.id === id);
          if (job && !isActive(job) && this.#waiters.get(id) === resolve) {
            this.#waiters.delete(id);
            resolve(job);
          }
        })
        .catch(() => {});
    });
  }

  cancel(id: number): void {
    void api.cancelJob(id);
  }
}

export const jobs = new JobsState();
