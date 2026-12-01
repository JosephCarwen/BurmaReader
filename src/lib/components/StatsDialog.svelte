<script lang="ts">
  import ChartColumn from '@lucide/svelte/icons/chart-column';
  import TableIcon from '@lucide/svelte/icons/table';
  import X from '@lucide/svelte/icons/x';
  import { onMount } from 'svelte';
  import { api, events, type ReadingStats } from '../api';
  import { errorText } from '../errors';
  import { fmt, t } from '../i18n';
  import { charsPerMinute, pagesPerHour } from '../reading';
  import { library } from '../state/library.svelte';
  import { ui } from '../state/ui.svelte';

  type Period = 'week' | 'month' | 'year' | 'all';
  const PERIODS: Period[] = ['week', 'month', 'year', 'all'];

  /** Шаги оси времени, минуты: делений не больше пяти. */
  const STEPS = [5, 10, 15, 30, 60, 120, 180, 240, 300, 600, 1200, 1800, 3000, 6000, 12_000, 30_000, 60_000];
  const PLOT_HEIGHT = 170;
  const PAD = { left: 52, right: 8, top: 10, bottom: 24 };
  /** Столбец не толще этого, между столбцами — не меньше GAP. */
  const BAR_MAX = 24;
  const GAP = 2;

  // Форматы дат создаются один раз.
  const dayShort = new Intl.DateTimeFormat(t.locale, { day: 'numeric' });
  const dayLong = new Intl.DateTimeFormat(t.locale, { weekday: 'short', day: 'numeric', month: 'long' });
  const monthShort = new Intl.DateTimeFormat(t.locale, { month: 'short' });
  const monthLong = new Intl.DateTimeFormat(t.locale, { month: 'long', year: 'numeric' });
  const yearFormat = new Intl.DateTimeFormat(t.locale, { year: 'numeric' });
  const percentFormat = new Intl.NumberFormat(t.locale, { style: 'percent', maximumFractionDigits: 0 });

  interface Bucket {
    label: string;
    title: string;
    ms: number;
  }

  let dialog: HTMLDialogElement;
  let period = $state<Period>('month');
  let stats = $state.raw<ReadingStats | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let asTable = $state(false);
  let width = $state(640);
  let active = $state<number | null>(null);
  let request = 0;

  const midnight = () => {
    const d = new Date();
    d.setHours(0, 0, 0, 0);
    return d;
  };

  /** Начало периода (местное время), секунды Unix; null — всё время. */
  function periodStart(p: Period): number | null {
    const d = midnight();
    if (p === 'week') d.setDate(d.getDate() - 6);
    else if (p === 'month') d.setDate(d.getDate() - 29);
    else if (p === 'year') d.setMonth(d.getMonth() - 11, 1);
    else return null;
    return Math.floor(d.getTime() / 1000);
  }

  async function load() {
    const id = ++request;
    loading = true;
    try {
      const result = await api.readingStats(periodStart(period));
      if (id !== request) return;
      stats = result;
      error = null;
    } catch (err) {
      if (id === request) error = errorText(err);
    } finally {
      if (id === request) loading = false;
    }
  }

  onMount(() => {
    dialog.showModal();
    // Окно читалки сохранило сессию — пересчитать (не чаще раза в полсекунды).
    let timer: ReturnType<typeof setTimeout> | undefined;
    const unlisten = events.onReadingChanged(() => {
      clearTimeout(timer);
      timer = setTimeout(() => void load(), 500);
    });
    return () => {
      clearTimeout(timer);
      void unlisten.then((stop) => stop());
    };
  });

  $effect(() => {
    void period;
    active = null;
    void load();
  });

  const parseDay = (day: string) => {
    const [y, m, d] = day.split('-').map(Number);
    return new Date(y, m - 1, d);
  };
  const dayKey = (d: Date) =>
    `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;

  /** Столбцы: дни (7 и 30 дней), месяцы (12 месяцев и всё время), годы — если месяцев больше 48. */
  const grouping = $derived.by((): 'day' | 'month' | 'year' => {
    if (period === 'week' || period === 'month') return 'day';
    if (period === 'year' || !stats?.days.length) return 'month';
    const first = parseDay(stats.days[0].day);
    const today = midnight();
    const months = (today.getFullYear() - first.getFullYear()) * 12 + today.getMonth() - first.getMonth() + 1;
    return months > 48 ? 'year' : 'month';
  });

  const buckets = $derived.by((): Bucket[] => {
    if (!stats) return [];
    const today = midnight();
    if (grouping === 'day') {
      const byDay = new Map(stats.days.map((d) => [d.day, d.ms]));
      const count = period === 'week' ? 7 : 30;
      return Array.from({ length: count }, (_, i) => {
        const d = new Date(today);
        d.setDate(d.getDate() - (count - 1 - i));
        return { label: dayShort.format(d), title: dayLong.format(d), ms: byDay.get(dayKey(d)) ?? 0 };
      });
    }
    const sums = new Map<string, number>();
    for (const day of stats.days) {
      const d = parseDay(day.day);
      const key = grouping === 'year' ? String(d.getFullYear()) : `${d.getFullYear()}-${d.getMonth()}`;
      sums.set(key, (sums.get(key) ?? 0) + day.ms);
    }
    const first =
      period === 'year'
        ? new Date(today.getFullYear(), today.getMonth() - 11, 1)
        : stats.days.length
          ? parseDay(stats.days[0].day)
          : today;
    if (grouping === 'year') {
      return Array.from({ length: today.getFullYear() - first.getFullYear() + 1 }, (_, i) => {
        const d = new Date(first.getFullYear() + i, 0, 1);
        const label = yearFormat.format(d);
        return { label, title: label, ms: sums.get(String(d.getFullYear())) ?? 0 };
      });
    }
    const months = (today.getFullYear() - first.getFullYear()) * 12 + today.getMonth() - first.getMonth() + 1;
    return Array.from({ length: months }, (_, i) => {
      const d = new Date(first.getFullYear(), first.getMonth() + i, 1);
      return { label: monthShort.format(d), title: monthLong.format(d), ms: sums.get(`${d.getFullYear()}-${d.getMonth()}`) ?? 0 };
    });
  });

  const scale = $derived.by(() => {
    const max = Math.max(0, ...buckets.map((b) => b.ms / 60_000));
    const step = STEPS.find((s) => max / s <= 4) ?? STEPS[STEPS.length - 1];
    const top = Math.max(step, Math.ceil(max / step) * step);
    const ticks: number[] = [];
    for (let v = 0; v <= top; v += step) ticks.push(v);
    return { top, ticks };
  });

  const plotWidth = $derived(Math.max(100, width - PAD.left - PAD.right));
  const slot = $derived(buckets.length ? plotWidth / buckets.length : plotWidth);
  const barWidth = $derived(Math.max(1, Math.min(BAR_MAX, slot - GAP)));
  /** Подписи под столбцами: через одинаковый шаг, последний столбец подписан всегда. */
  const labelEvery = $derived(Math.max(1, Math.ceil(buckets.length / Math.max(1, Math.floor(plotWidth / 44)))));
  const base = PAD.top + PLOT_HEIGHT;

  const y = (minutes: number) => base - (minutes / scale.top) * PLOT_HEIGHT;
  const tickLabel = (minutes: number) => (minutes < 60 ? t.stats.minutesTick(minutes) : t.stats.hoursTick(minutes / 60));

  /** Столбец: скруглён сверху (4px), прямой у основания. */
  function barPath(index: number, ms: number): string {
    const h = (ms / 60_000 / scale.top) * PLOT_HEIGHT;
    if (h <= 0) return '';
    const x = PAD.left + slot * index + (slot - barWidth) / 2;
    const w = barWidth;
    const r = Math.min(4, w / 2, h);
    const top = base - h;
    return `M${x},${base}V${top + r}Q${x},${top} ${x + r},${top}H${x + w - r}Q${x + w},${top} ${x + w},${top + r}V${base}Z`;
  }

  const chartTitle = $derived(
    grouping === 'day' ? t.stats.chartByDay : grouping === 'month' ? t.stats.chartByMonth : t.stats.chartByYear,
  );
  const activeBucket = $derived(active === null ? null : (buckets[active] ?? null));
  /** Значение для чтения с экрана: выбранный столбец (без выбора — последний). */
  const valueText = $derived.by(() => {
    const bucket = activeBucket ?? buckets[buckets.length - 1];
    return bucket ? `${bucket.title}: ${fmt.duration(bucket.ms)}` : '';
  });
  const tooltipLeft = $derived(
    active === null ? 0 : Math.min(Math.max(PAD.left + slot * (active + 0.5), 70), PAD.left + plotWidth - 70),
  );

  function onChartKey(e: KeyboardEvent) {
    if (!buckets.length) return;
    const last = buckets.length - 1;
    const current = active ?? last;
    const next =
      e.key === 'ArrowLeft' ? current - 1 : e.key === 'ArrowRight' ? current + 1 : e.key === 'Home' ? 0 : e.key === 'End' ? last : null;
    if (next === null) return;
    e.preventDefault();
    active = Math.min(last, Math.max(0, next));
  }

  const textRate = $derived(stats ? charsPerMinute(stats.textChars, stats.textMs) : null);
  const pdfRate = $derived(stats ? pagesPerHour(stats.pdfPages, stats.pdfMs) : null);
  const hasAny = $derived((stats?.sessions ?? 0) > 0);

  function show(id: number) {
    void library.search(`id:${id}`);
    dialog.close();
  }
</script>

<dialog bind:this={dialog} class="modal" onclose={() => (ui.statsOpen = false)} aria-labelledby="stats-title">
  <form method="dialog">
    <header>
      <h2 id="stats-title">{t.stats.title}</h2>
      <button type="button" class="icon-button" aria-label={t.stats.close} title={t.stats.close} onclick={() => dialog.close()}>
        <X size={16} />
      </button>
    </header>

    <div class="body" class:loading>
      <div class="filters" role="radiogroup" aria-label={t.stats.period}>
        {#each PERIODS as p (p)}
          <button type="button" role="radio" aria-checked={period === p} class:selected={period === p} onclick={() => (period = p)}>
            {t.stats.periods[p]}
          </button>
        {/each}
      </div>

      {#if error}
        <p class="error">{error}</p>
      {:else if stats}
        <div class="tiles">
          <div class="tile">
            <span class="label">{t.stats.time}</span>
            <span class="value">{fmt.duration(stats.ms)}</span>
            {#if stats.sessions > 0}
              <span class="sub">{t.stats.perSession(fmt.duration(stats.ms / stats.sessions))}</span>
            {/if}
          </div>
          <div class="tile">
            <span class="label">{t.stats.sessions}</span>
            <span class="value">{fmt.number(stats.sessions)}</span>
          </div>
          <div class="tile">
            <span class="label">{t.stats.books}</span>
            <span class="value">{fmt.number(stats.books)}</span>
            <span class="sub">{t.stats.finished(stats.finished)}</span>
          </div>
          <div class="tile">
            <span class="label">{t.stats.speed}</span>
            {#if textRate !== null}
              <span class="value">{fmt.number(textRate)}</span>
              <span class="sub">{t.stats.charsUnit}</span>
              {#if pdfRate !== null}
                <span class="sub">{t.stats.pdf(t.stats.pagesPerHour(fmt.number(pdfRate)))}</span>
              {/if}
            {:else if pdfRate !== null}
              <span class="value">{fmt.number(pdfRate)}</span>
              <span class="sub">{t.stats.pagesUnit}</span>
            {:else}
              <span class="value">—</span>
            {/if}
          </div>
          <div class="tile">
            <span class="label">{t.stats.streak}</span>
            <span class="value">{fmt.number(stats.streak)}</span>
            <span class="sub">{t.stats.best(stats.bestStreak)}</span>
          </div>
        </div>

        {#if !hasAny}
          <p class="muted empty">{period === 'all' ? t.stats.emptyAll : t.stats.empty}</p>
        {:else}
          <section class="chart-card">
            <div class="chart-head">
              <h3>{chartTitle}</h3>
              <button type="button" class="button small" onclick={() => (asTable = !asTable)}>
                {#if asTable}<ChartColumn size={14} />{t.stats.asChart}{:else}<TableIcon size={14} />{t.stats.asTable}{/if}
              </button>
            </div>
            {#if asTable}
              <table class="grid">
                <thead><tr><th>{t.stats.when}</th><th class="num">{t.stats.time}</th></tr></thead>
                <tbody>
                  {#each buckets.filter((b) => b.ms > 0) as bucket, i (i)}
                    <tr><td>{bucket.title}</td><td class="num">{fmt.duration(bucket.ms)}</td></tr>
                  {/each}
                </tbody>
              </table>
            {:else}
              <!-- Стрелки выбирают столбец (то же, что наведение мышью); значение читается как у ползунка. -->
              <div
                class="chart"
                role="slider"
                aria-label={chartTitle}
                aria-valuemin={0}
                aria-valuemax={Math.max(0, buckets.length - 1)}
                aria-valuenow={active ?? Math.max(0, buckets.length - 1)}
                aria-valuetext={valueText}
                tabindex="0"
                bind:clientWidth={width}
                onkeydown={onChartKey}
                onfocus={() => (active ??= buckets.length - 1)}
                onblur={() => (active = null)}
                onpointerleave={() => (active = null)}
              >
                <svg width={width} height={base + PAD.bottom} aria-hidden="true">
                  {#each scale.ticks as tick (tick)}
                    <line class="grid-line" x1={PAD.left} x2={PAD.left + plotWidth} y1={y(tick)} y2={y(tick)} />
                    <text class="tick" x={PAD.left - 6} y={y(tick)} dy="0.32em" text-anchor="end">{tickLabel(tick)}</text>
                  {/each}
                  {#each buckets as bucket, i (i)}
                    <path class="bar" class:active={active === i} d={barPath(i, bucket.ms)} />
                    {#if (buckets.length - 1 - i) % labelEvery === 0}
                      <text class="tick" x={PAD.left + slot * (i + 0.5)} y={base + 16} text-anchor="middle">{bucket.label}</text>
                    {/if}
                    <!-- Цель наведения — весь столбик сетки, а не только закрашенная часть. -->
                    <rect
                      class="hit"
                      x={PAD.left + slot * i}
                      y={PAD.top}
                      width={slot}
                      height={PLOT_HEIGHT}
                      role="presentation"
                      onpointerenter={() => (active = i)}
                    />
                  {/each}
                </svg>
                {#if activeBucket}
                  <div class="tooltip" style:left="{tooltipLeft}px" style:top="{Math.max(0, y(activeBucket.ms / 60_000) - 50)}px">
                    <strong>{fmt.duration(activeBucket.ms)}</strong>
                    <span>{activeBucket.title}</span>
                  </div>
                {/if}
              </div>
            {/if}
          </section>

          <section>
            <h3>{t.stats.booksTitle}</h3>
            <table class="grid books">
              <thead>
                <tr>
                  <th>{t.stats.book}</th>
                  <th class="num">{t.stats.time}</th>
                  <th class="num">{t.stats.sessionsShort}</th>
                  <th class="num">{t.stats.progress}</th>
                  <th class="num">{t.stats.lastRead}</th>
                </tr>
              </thead>
              <tbody>
                {#each stats.top as book (book.id)}
                  <tr>
                    <td>
                      <button type="button" class="link" title={t.stats.showInList} onclick={() => show(book.id)}>{book.title}</button>
                      {#if book.authors.length}<div class="muted authors">{book.authors.join(', ')}</div>{/if}
                    </td>
                    <td class="num">{fmt.duration(book.ms)}</td>
                    <td class="num">{fmt.number(book.sessions)}</td>
                    <td class="num">
                      {book.finished ? t.stats.done : book.percent !== null ? percentFormat.format(book.percent) : '—'}
                    </td>
                    <td class="num">{fmt.unixDate(book.lastRead)}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
            {#if stats.moreBooks > 0}
              <p class="muted more">{t.stats.more(stats.moreBooks)}</p>
            {/if}
          </section>
        {/if}
      {/if}
    </div>

    <footer>
      <button type="button" class="button primary" onclick={() => dialog.close()}>{t.stats.close}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(780px, calc(100vw - 32px));
  }

  .body {
    padding: 14px 16px 16px;
    overflow: auto;
    transition: opacity 0.15s;
  }

  /* Пересчёт: прежняя картина остаётся, только бледнее. */
  .body.loading {
    opacity: 0.6;
  }

  .filters {
    display: flex;
    gap: 4px;
  }

  .filters button {
    min-height: 28px;
    padding: 0 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface);
  }

  .filters button:hover {
    background: var(--hover);
  }

  .filters button.selected {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent);
    font-weight: 600;
  }

  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(128px, 1fr));
    gap: 8px;
    margin-top: 14px;
  }

  .tile {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
  }

  .label {
    font-size: 12px;
    color: var(--text-muted);
  }

  .value {
    font-size: 20px;
    font-weight: 600;
  }

  .sub {
    font-size: 11px;
    color: var(--text-muted);
  }

  .empty {
    margin-top: 18px;
    line-height: 1.5;
  }

  section {
    margin-top: 18px;
  }

  h3 {
    font-size: 13px;
    font-weight: 600;
  }

  .chart-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 6px;
  }

  .button.small {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: 24px;
    padding: 0 8px;
    font-size: 12px;
  }

  .chart {
    position: relative;
    outline-offset: 2px;
  }

  svg {
    display: block;
  }

  .grid-line {
    stroke: var(--border);
    stroke-width: 1;
    shape-rendering: crispEdges;
  }

  .tick {
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    fill: var(--text-muted);
  }

  .bar {
    fill: var(--accent);
  }

  .bar.active {
    filter: brightness(1.15);
  }

  .hit {
    fill: transparent;
  }

  .tooltip {
    position: absolute;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 1px;
    min-width: 110px;
    padding: 5px 9px;
    transform: translateX(-50%);
    border: 1px solid var(--border-strong);
    border-radius: 6px;
    background: var(--surface);
    box-shadow: var(--shadow);
    pointer-events: none;
    white-space: nowrap;
  }

  .tooltip strong {
    font-size: 13px;
  }

  .tooltip span {
    font-size: 11px;
    color: var(--text-muted);
  }

  table.grid {
    width: 100%;
    margin-top: 6px;
    border-collapse: collapse;
  }

  .grid th {
    padding: 4px 8px;
    font-size: 11px;
    font-weight: 600;
    text-align: left;
    color: var(--text-muted);
  }

  .grid td {
    padding: 5px 8px;
    border-top: 1px solid var(--border);
    vertical-align: top;
  }

  .grid .num {
    text-align: right;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .authors {
    font-size: 12px;
  }

  .link {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    text-align: left;
    cursor: pointer;
  }

  .link:hover {
    text-decoration: underline;
  }

  .more {
    margin-top: 6px;
    font-size: 12px;
  }

  .error {
    margin-top: 14px;
    color: var(--icon-remove);
  }

  footer {
    justify-content: flex-end;
  }
</style>
