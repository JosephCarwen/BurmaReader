<script lang="ts">
  import { onMount } from 'svelte';
  import { actions } from '../actions';
  import {
    api,
    CONVERT_TARGETS,
    READ_STATUSES,
    type BulkChanges,
    type ConvertTarget,
    type ReadStatus,
  } from '../api';
  import { errorText } from '../errors';
  import { t } from '../i18n';
  import { filters } from '../state/filters.svelte';
  import { jobs } from '../state/jobs.svelte';
  import { ui, type BookMenuRequest } from '../state/ui.svelte';
  import ContextMenu, { type MenuEntry } from './ContextMenu.svelte';

  /** Меню книги: чтение, редактор, отправка, преобразование, статус чтения и полки выделенных книг. */
  let { request }: { request: BookMenuRequest } = $props();

  // svelte-ignore state_referenced_locally (меню — для выделения на момент открытия)
  const ids = request.ids;
  const n = ids.length;
  /** Сколько выделенных книг с каждым статусом и на каждой полке (null — ещё не пришло из ядра). */
  let statuses = $state<Partial<Record<ReadStatus, number>> | null>(null);
  let shelves = $state<Record<string, number>>({});
  /** Сколько книг можно преобразовать в каждый формат (null — ещё не пришло). */
  let convertible = $state<Partial<Record<ConvertTarget, number>> | null>(null);

  onMount(() => {
    api
      .bookMarks(ids)
      .then((marks) => {
        statuses = Object.fromEntries(marks.statuses);
        shelves = Object.fromEntries(marks.shelves);
        convertible = Object.fromEntries(marks.convert);
      })
      .catch((err: unknown) => console.error('book_marks', err));
  });

  const fail = (err: unknown) => ui.notify(errorText(err));

  /** Изменение книг заданием; итог не показывается (меню само отмечает новое), только ошибка. */
  function quietly(changes: BulkChanges) {
    api
      .updateBooks(ids, changes)
      .then((job) => jobs.wait(job))
      .then((job) => {
        if (job.state === 'failed') ui.notify(errorText(job.error));
      })
      .catch(fail);
  }

  function setStatus(status: ReadStatus) {
    if (n === 1) api.updateBook(ids[0], { status }).catch(fail);
    // Несколько книг — фоновым заданием, итог — сообщением.
    else api.updateBooks(ids, { status }).catch(fail);
  }

  /** Преобразование — фоновым заданием, итог — сообщением. */
  function convert(format: ConvertTarget) {
    api.convertBooks(ids, format).catch(fail);
  }

  function toggleShelf(name: string) {
    const on = (shelves[name] ?? 0) === n;
    shelves = { ...shelves, [name]: on ? 0 : n };
    quietly(on ? { removeShelves: [name] } : { addShelves: [name] });
  }

  const items = $derived.by((): MenuEntry[] => {
    const out: MenuEntry[] = [
      { kind: 'title', label: request.title ?? t.bookMenu.selected(n) },
      { kind: 'action', label: t.bookMenu.read, action: () => actions.readBook(request.id) },
      { kind: 'action', label: t.bookMenu.edit, action: () => void actions.edit() },
      { kind: 'action', label: t.bookMenu.send, action: () => void actions.sendToDevice() },
      ...CONVERT_TARGETS.map(
        (format): MenuEntry => ({
          kind: 'action',
          label: t.bookMenu.convertTo(format),
          disabled: convertible !== null && !convertible[format],
          action: () => convert(format),
        }),
      ),
      { kind: 'separator' },
      { kind: 'title', label: t.bookMenu.status },
    ];
    for (const status of READ_STATUSES) {
      out.push({
        kind: 'radio',
        label: t.readStatus[status],
        checked: statuses?.[status] === n,
        action: () => setStatus(status),
      });
    }
    out.push({ kind: 'separator' }, { kind: 'title', label: t.bookMenu.shelves });
    for (const name of filters.names.shelves) {
      out.push({ kind: 'check', label: name, checked: (shelves[name] ?? 0) === n, action: () => toggleShelf(name) });
    }
    out.push(
      { kind: 'action', label: t.shelves.create, action: () => (ui.shelfDialog = { books: ids }) },
      { kind: 'separator' },
      { kind: 'action', label: t.bookMenu.remove, action: () => void actions.remove() },
    );
    return out;
  });
</script>

<ContextMenu x={request.x} y={request.y} {items} onclose={() => (ui.bookMenu = null)} />
