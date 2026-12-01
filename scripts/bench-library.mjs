#!/usr/bin/env node
/**
 * Замер работы с большой библиотекой: поиск, сортировка, прокрутка таблицы, сетки и дерева
 * фильтров, выделение всех книг, открытие редактора, память после всего этого.
 *
 *   cargo run --release --example gen_library -- 10000 bench-data/library-10000   (один раз)
 *   npx tauri build --no-bundle
 *   npm run bench:library -- [--library bench-data/library-10000] [--repeat 5] [--jobs]
 *
 * --jobs: в конце — массовые операции в фоне на всех книгах (тег всем книгам и удаление этого
 * тега справочником; библиотека возвращается как была) и поиск с прокруткой во время них.
 *
 * Программа запускается на этой библиотеке (BURMA_LIBRARY_DIR; кэш миниатюр — BURMA_CACHE_DIR,
 * по умолчанию «<библиотека>-cache»), сценарии выполняются в её окне через протокол отладки
 * WebView2 модулем src/lib/bench.ts. Время «применено» — данные пришли из ядра и состояние
 * обновлено, «кадр» — кадр с результатом отрисован (включает ожидание кадра, до 16,7 мс).
 * Поиск по мере ввода добавляет к этому паузу 120 мс после последней нажатой клавиши.
 */
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { connectCdp, killTree, measureMemory, parseArgs, showWindow, sleep, stats, waitReady } from './bench-common.mjs';

const args = parseArgs(process.argv.slice(2));
const exe = resolve(args.exe ?? 'src-tauri/target/release/burmareader.exe');
const library = resolve(args.library ?? 'bench-data/library-10000');
const cache = resolve(args.cache ?? `${library}-cache`);
const repeat = Number(args.repeat ?? 5);
/** Через сколько секунд простоя ещё раз замерить память (0 — не замерять). */
const settle = Number(args.settle ?? 0);
const PORT = Number(args.port ?? 9333);

if (!existsSync(exe)) {
  console.error(`Не найден ${exe}. Соберите release: npx tauri build --no-bundle`);
  process.exit(1);
}
if (!existsSync(`${library}/burmareader.db`)) {
  console.error(`В ${library} нет библиотеки. Создайте: cargo run --release --example gen_library -- 10000 ${library}`);
  process.exit(1);
}

const QUERIES = [
  'север',
  'с',
  'тихий сад',
  'author:иван',
  'author:"=Иван Борисов"',
  'tag:драконы rating:>=4',
  '-tag:роман',
  'series:хроники',
  'format:fb2',
  'language:en the',
  'description:предательстве',
  // Свои столбцы библиотеки из gen_library.
  '#статус:=прочитано',
  '#страниц:>1000',
  '#метки:цитаты',
];
const COLUMNS = [
  'title',
  'authors',
  'series',
  'rating',
  'tags',
  'formats',
  'size',
  'added',
  'publisher',
  'published',
  'language',
  '#страниц',
  '#полка',
  '#куплена',
];

const fixed = (n, digits = 1) => (n === undefined || n === null ? '—' : Number(n).toFixed(digits));
const median = (values) => stats(values).median;

const t0 = Date.now();
const child = spawn(exe, [], {
  env: {
    ...process.env,
    BURMA_LIBRARY_DIR: library,
    BURMA_CACHE_DIR: cache,
    BURMA_BENCH_STARTUP: '1',
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`,
  },
  stdio: ['ignore', 'pipe', 'ignore'],
});

const report = { date: new Date().toISOString(), exe, library, repeat };
try {
  const ready = await waitReady(child);
  report.startupMs = ready.epochMs - t0;
  const cdp = await connectCdp(PORT);
  const b = (call) => cdp.evaluate(`window.__bench.${call}`);
  await cdp.evaluate('window.__burmaBench().then((m) => { window.__bench = m; return true; })');
  await sleep(1500); // дерево фильтров, первые обложки
  report.info = await b('info()');
  console.log(`Запуск до готового окна: ${report.startupMs} мс; книг: ${report.info.total}, окно ${report.info.viewport.width}×${report.info.viewport.height}`);

  // Поиск.
  report.search = [];
  console.log('\nПоиск (медиана из %d), мс:           найдено  применено   кадр', repeat);
  for (const query of QUERIES) {
    const runs = [];
    for (let i = 0; i < repeat; i++) runs.push(await b(`search(${JSON.stringify(query)})`));
    const row = { query, found: runs[0].found, appliedMs: median(runs.map((r) => r.appliedMs)), paintedMs: median(runs.map((r) => r.paintedMs)) };
    report.search.push(row);
    console.log(`  ${query.padEnd(30)} ${String(row.found).padStart(7)}  ${fixed(row.appliedMs).padStart(9)}  ${fixed(row.paintedMs).padStart(6)}`);
  }
  await b('resetQuery()');

  // Сортировка: первый щелчок по заголовку и второй (обратный порядок).
  report.sort = [];
  console.log('\nСортировка (медиана из %d), мс:   1-й щелчок   2-й щелчок   (кадр)', repeat);
  for (const column of COLUMNS) {
    const first = [];
    const second = [];
    for (let i = 0; i < repeat; i++) {
      await b('resetQuery()');
      if (column === 'title') await b("sort('authors')");
      first.push(await b(`sort('${column}')`));
      second.push(await b(`sort('${column}')`));
    }
    const row = { column, firstMs: median(first.map((r) => r.paintedMs)), secondMs: median(second.map((r) => r.paintedMs)) };
    report.sort.push(row);
    console.log(`  ${column.padEnd(30)} ${fixed(row.firstMs).padStart(10)}   ${fixed(row.secondMs).padStart(10)}`);
  }
  await b('resetQuery()');

  // Прокрутка таблицы и сетки.
  const scrolling = async (label) => {
    const wheel = await b('scroll(120, 300)');
    const fast = await b('scroll(2400, 200)');
    const middle = await b('jump(0.5)');
    const end = await b('jump(1)');
    const out = { wheel, fast, jumpMiddleMs: middle.filledMs, jumpEndMs: end.filledMs };
    const line = (name, s) =>
      `  ${name.padEnd(28)} кадры: медиана ${fixed(s.medianMs)}, p95 ${fixed(s.p95Ms)}, макс ${fixed(s.maxMs)} мс; ` +
      `дольше 50 мс: ${s.longFrames}; с пустыми местами: ${s.blankFrames} из ${s.frames}`;
    console.log(`\n${label}:`);
    console.log(line('колесо (120 px за кадр)', wheel));
    console.log(line('быстро (2400 px за кадр)', fast));
    console.log(`  прыжок в середину / в конец: экран заполнен через ${fixed(middle.filledMs)} / ${fixed(end.filledMs)} мс`);
    return out;
  };
  report.table = await scrolling('Таблица');
  report.gridSwitch = await b("setView('grid')");
  report.gridCovers = await b('coversLoaded()');
  console.log(`\nПереключение на сетку: кадр через ${fixed(report.gridSwitch.paintedMs)} мс, видимые обложки (${report.gridCovers.images}) загружены через ${fixed(report.gridCovers.ms)} мс`);
  report.grid = await scrolling('Сетка обложек');
  await b("setView('table')");

  // Дерево фильтров.
  report.tree = await b('scrollTree(120, 300)');
  const find = [];
  for (let i = 0; i < repeat; i++) {
    find.push(await b("findInTree('ив')"));
    await b("findInTree('')");
  }
  report.treeFindMs = median(find.map((r) => r.paintedMs));
  console.log(`\nДерево фильтров: прокрутка — кадры медиана ${fixed(report.tree.medianMs)}, макс ${fixed(report.tree.maxMs)} мс; поиск по дереву «ив» — ${fixed(report.treeFindMs)} мс`);

  // Выделение всех и редактор.
  report.selectAll = await b('selectAll()');
  console.log(`Выделить все (${report.selectAll.selected}): ${fixed(report.selectAll.paintedMs)} мс`);
  report.editorFirst = await b('openEditor()');
  report.editorAgain = await b('openEditor()');
  console.log(`Открытие редактора: первый раз ${fixed(report.editorFirst.ms)} мс (с загрузкой кода), потом ${fixed(report.editorAgain.ms)} мс`);

  // Память после всех сценариев: сразу и после простоя.
  await sleep(3000);
  report.memory = await measureMemory(child.pid);
  report.jsHeapMb = (await b('info()')).jsHeapMb;
  console.log(`\nПамять после сценариев (простой 3 с): ${report.memory.privateWorkingSetMb} МБ частная, куча JS ${report.jsHeapMb} МБ`);
  for (const p of report.memory.processes) {
    console.log(`    ${p.name.padEnd(28)} ${String(p.privateWsMb).padStart(7)} МБ`);
  }
  if (settle > 3) {
    await sleep((settle - 3) * 1000);
    report.memorySettled = await measureMemory(child.pid);
    console.log(`Память после простоя ${settle} с: ${report.memorySettled.privateWorkingSetMb} МБ частная`);
  }
  // Свёрнутое окно: WebView2 переходит на уровень памяти Low (src-tauri/src/memory.rs).
  await showWindow(child.pid, true);
  await sleep(5000);
  report.memoryMinimized = await measureMemory(child.pid);
  console.log(`Память свёрнутого окна (через 5 с): ${report.memoryMinimized.privateWorkingSetMb} МБ частная`);
  await showWindow(child.pid, false);
  await sleep(1000);
  report.afterRestore = await b('scroll(120, 120)');
  console.log(`После разворачивания: прокрутка — кадры макс ${fixed(report.afterRestore.maxMs)} мс, пустых ${report.afterRestore.blankFrames} из ${report.afterRestore.frames}`);

  // Массовые операции в фоне: задание идёт, а интерфейс ищет и прокручивает.
  if (args.jobs) {
    const invoke = (cmd, a = {}) =>
      cdp.evaluate(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(a)})`);
    const ids = await invoke('book_ids', { sort: { column: 'title', descending: false }, query: '', offset: 0, limit: report.info.total });
    const TAG = 'замер массовых операций';
    const massJob = async (label, start) => {
      const started = Date.now();
      const id = await start();
      const searches = [];
      let scrolled = null;
      let job;
      for (;;) {
        job = (await invoke('jobs')).find((j) => j.id === id);
        if (!job || (job.state !== 'queued' && job.state !== 'running')) break;
        if (searches.length < 10) searches.push(await b(`search(${JSON.stringify(QUERIES[searches.length % QUERIES.length])})`));
        else if (!scrolled) scrolled = await b('scroll(120, 120)');
        else await sleep(100);
      }
      const painted = searches.map((r) => r.paintedMs);
      const row = {
        label,
        seconds: (Date.now() - started) / 1000,
        state: job?.state,
        searches: searches.length,
        searchMedianMs: median(painted),
        searchMaxMs: painted.length ? Math.max(...painted) : undefined,
        scroll: scrolled,
      };
      console.log(
        `  ${label}: ${fixed(row.seconds)} с (${row.state}); поиск во время задания: медиана ${fixed(row.searchMedianMs)}, макс ${fixed(row.searchMaxMs)} мс (${row.searches})` +
          (scrolled ? `; прокрутка: кадры макс ${fixed(scrolled.maxMs)} мс, дольше 50 мс: ${scrolled.longFrames}` : ''),
      );
      return row;
    };
    console.log(`\nМассовые операции в фоне (${ids.length} книг):`);
    await b('resetQuery()');
    report.jobs = [
      await massJob('тег всем книгам', () => invoke('update_books', { ids, changes: { addTags: [TAG] } })),
      await massJob('удаление тега справочником', () => invoke('remove_catalog_item', { category: 'tags', name: TAG })),
    ];
    await b('resetQuery()');
  }
  cdp.close();
} finally {
  await killTree(child);
}

mkdirSync('bench-results', { recursive: true });
const outFile = `bench-results/library-${report.date.replace(/[:.]/g, '-')}.json`;
writeFileSync(outFile, JSON.stringify(report, null, 2));
console.log(`\nПодробности: ${outFile}`);
