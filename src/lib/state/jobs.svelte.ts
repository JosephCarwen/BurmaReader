/** Фоновые задания ядра (src-tauri/src/jobs.rs): ход работы в строке состояния, итог — сообщением. */
import { api, events, type EditResult, type JobInfo } from '../api';
import { errorText } from '../errors';
import { t } from '../i18n';
import { ui } from './ui.svelte';

const isActive = (job: JobInfo) => job.state === 'queued' || job.state === 'running';

export function jobTitle(job: JobInfo): string {
  return t.jobs.titles[job.kind] ?? t.jobs.titles.other;
}

/** Итог задания для сообщения. */
function summary(job: JobInfo): string {
  const title = jobTitle(job);
  if (job.state === 'cancelled') return t.jobs.cancelled(title);
  if (job.state === 'failed') return t.jobs.failed(title, errorText(job.error));
  switch (job.kind) {
    case 'bulkEdit': {
      const result = job.result as EditResult;
      return result.notMoved > 0 ? t.editor.notMoved(result.notMoved) : t.editor.bulkDone(result.changed);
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
    this.#waiters.delete(job.id);
    if (waiter) waiter(job);
    else ui.notify(summary(job), job.state === 'failed' ? 6000 : 4000);
  }

  /** Ждать итога задания (сообщение об итоге тогда не показывается). */
  wait(id: number): Promise<JobInfo> {
    return new Promise((resolve) => this.#waiters.set(id, resolve));
  }

  cancel(id: number): void {
    void api.cancelJob(id);
  }
}

export const jobs = new JobsState();
