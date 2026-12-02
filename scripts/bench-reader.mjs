#!/usr/bin/env node
/**
 * Замер читалки: открытие книг разных форматов (от вызова open_reader до показа окна с отрисованной
 * страницей), повторное открытие на той же позиции, листание и память.
 *
 *   cd src-tauri && cargo run --release --example gen_reader_books -- ../bench-data/reader-library   (один раз)
 *   npx tauri build --no-bundle
 *   npm run bench:reader -- [--library bench-data/reader-library] [--repeat 5]
 *
 * Время «до показа» — от вызова команды (как щелчок по «Читать») до показа окна: страница уже
 * отрисована на нужной позиции (ядро печатает BURMA_READER_READY). «Первый кадр» — до первого
 * кадра после показа. Позиция: книгу листают в середину, закрывают окно и открывают снова —
 * CFI видимой страницы должен совпасть. Поиск по книге — слово со страницы в середине книги,
 * как Enter в панели поиска: переход к ближайшему совпадению, весь поиск и самая долгая пауза
 * между кадрами за время поиска.
 */
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { connectCdp, killTree, listPages, measureMemory, parseArgs, sleep, stats, waitReady } from './bench-common.mjs';

const args = parseArgs(process.argv.slice(2));
const exe = resolve(args.exe ?? 'src-tauri/target/release/burmareader.exe');
const library = resolve(args.library ?? 'bench-data/reader-library');
const cache = resolve(args.cache ?? `${library}-cache`);
const repeat = Number(args.repeat ?? 5);
const PORT = Number(args.port ?? 9334);
/** Куда листать книгу перед повторным открытием (доля книги). */
const FRACTIONS = [0.37, 0.61, 0.83, 0.12, 0.5, 0.71, 0.28, 0.94];

if (!existsSync(exe)) {
  console.error(`Не найден ${exe}. Соберите release: npx tauri build --no-bundle`);
  process.exit(1);
}
if (!existsSync(`${library}/burmareader.db`)) {
  console.error(`В ${library} нет библиотеки. Создайте: cd src-tauri && cargo run --release --example gen_reader_books -- ${library}`);
  process.exit(1);
}

const fixed = (n, digits = 0) => (n === undefined || n === null || Number.isNaN(n) ? '—' : Number(n).toFixed(digits));

const child = spawn(exe, [], {
  env: {
    ...process.env,
    BURMA_LIBRARY_DIR: library,
    BURMA_CACHE_DIR: cache,
    BURMA_BENCH_STARTUP: '1',
    BURMA_BENCH_READER: '1',
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`,
  },
  stdio: ['ignore', 'pipe', 'ignore'],
});

// Строки BURMA_READER_READY по метке окна.
const readyWaiters = new Map();
const lines = createInterface({ input: child.stdout });
lines.on('line', (line) => {
  if (!line.startsWith('BURMA_READER_READY ')) return;
  const fields = Object.fromEntries(line.slice(19).split(' ').map((kv) => kv.split('=')));
  const waiter = readyWaiters.get(fields.label);
  if (waiter) {
    readyWaiters.delete(fields.label);
    waiter({ totalMs: Number(fields.total_ms), openMs: Number(fields.open_ms) });
  }
});

function waitReaderReady(label, timeoutMs = 20_000) {
  return new Promise((res, rej) => {
    const timer = setTimeout(() => rej(new Error(`окно ${label} не открылось`)), timeoutMs);
    readyWaiters.set(label, (v) => {
      clearTimeout(timer);
      res(v);
    });
  });
}

const readerUrl = (id) => (url) => url.includes('reader.html') && new URL(url).searchParams.get('id') === String(id);

async function waitClosed(id, timeoutMs = 5000) {
  const until = Date.now() + timeoutMs;
  while (Date.now() < until) {
    if ((await listPages(PORT, readerUrl(id))).length === 0) return;
    await sleep(30);
  }
  throw new Error(`окно книги ${id} не закрылось`);
}

/** Открывает книгу, ждёт показа окна; возвращает время и подключение к странице читалки. */
async function openBook(main, book) {
  const label = `reader-${book.id}-${book.format.toLowerCase()}`;
  const ready = waitReaderReady(label);
  await main.evaluate(
    `window.__TAURI_INTERNALS__.invoke('open_reader', { id: ${book.id}, format: '${book.format}', requestedAt: Date.now() })`,
  );
  const { totalMs } = await ready;
  const page = await connectCdp(PORT, readerUrl(book.id));
  await sleep(250); // первый кадр после показа и возможная перевёрстка после загрузки шрифтов
  const t = await page.evaluate('window.__burmaReader.timings()');
  const error = await page.evaluate('window.__burmaReader.error()');
  const location = await page.evaluate('window.__burmaReader.location()');
  return {
    page,
    totalMs,
    paintMs: t.painted && t.shown ? t.painted - t.shown : null,
    phases: {
      script: t.script,
      info: t.info - t.script,
      parsed: t.parsed - t.info,
      rendered: t.rendered - t.parsed,
      shown: t.shown - t.rendered,
    },
    error,
    location,
  };
}

async function closeBook(opened, book) {
  await opened.page.evaluate('window.__burmaReader.close()').catch(() => {});
  opened.page.close();
  await waitClosed(book.id);
}

/**
 * Листание с начала книги: время от next() до события relocate и кадра после него.
 * Листание без relocate дольше 3 с (конец книги) завершает замер.
 */
async function pageTurns(page, count) {
  return page.evaluate(`(async () => {
    const view = window.__burmaReader.view();
    const pause = (ms) => new Promise((res) => setTimeout(res, ms));
    await view.goToFraction(0);
    await pause(300);
    const out = [];
    for (let i = 0; i < ${count}; i++) {
      const relocated = new Promise((res) => view.addEventListener('relocate', () => res(true), { once: true }));
      const t = performance.now();
      view.next();
      if (!(await Promise.race([relocated, pause(3000)]))) break;
      await new Promise(requestAnimationFrame);
      out.push(performance.now() - t);
      await pause(130);
    }
    return out;
  })()`);
}

/** Поиск по книге (как Enter в панели поиска) от середины книги: слово с видимой страницы. */
async function searchText(page) {
  return page.evaluate(`(async () => {
    const b = window.__burmaReader;
    const view = b.view();
    const pause = (ms) => new Promise((res) => setTimeout(res, ms));
    await view.goToFraction(0.5);
    await pause(400);
    let text = '';
    for (const { doc } of view.renderer.getContents()) text += ' ' + ((doc.querySelector('.textLayer') ?? doc.body)?.textContent ?? '');
    const query = text.split(/[\\s.,;:!?«»—()"'„“]+/).filter((w) => w.length > 5)[3] ?? 'the';
    const search = b.search();
    let maxGap = 0, last = 0, on = true, jumpMs = null;
    const t0 = performance.now();
    const frame = (t) => {
      if (last) maxGap = Math.max(maxGap, t - last);
      last = t;
      if (jumpMs === null && search.current >= 0) jumpMs = performance.now() - t0;
      if (on) requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
    await search.start(query);
    const totalMs = performance.now() - t0;
    await pause(200);
    on = false;
    const result = { query, hits: search.hits.length, truncated: search.truncated, noText: search.noText, totalMs, jumpMs, maxGapMs: maxGap };
    search.clear();
    return result;
  })()`);
}

const report = { date: new Date().toISOString(), exe, library, repeat, books: [] };
try {
  await waitReady(child);
  const main = await connectCdp(PORT, (url) => !url.includes('reader.html'));
  await sleep(1500);
  const page = await main.evaluate(
    `window.__TAURI_INTERNALS__.invoke('list_books', { sort: { column: 'title', descending: false }, query: '', offset: 0, limit: 100, after: null, withTotal: false })`,
  );
  const books = page.rows.map((r) => ({ id: r.id, title: r.title, format: r.formats.split(', ')[0], size: r.size }));
  await sleep(1500);
  report.memoryBase = await measureMemory(child.pid);
  console.log(`Книг: ${books.length}. Повторов: ${repeat}.\n`);
  console.log('Книга                          формат   размер    1-е открытие  повторно: медиана  макс   кадр  позиция');

  for (const book of books) {
    const result = { ...book, first: null, reopen: [], same: 0, turns: null, errors: [] };
    const first = await openBook(main, book);
    result.first = { totalMs: first.totalMs, paintMs: first.paintMs, phases: first.phases };
    if (first.error) result.errors.push(first.error);
    const turns = await pageTurns(first.page, 20);
    if (turns.length) result.turns = stats(turns);
    result.search = await searchText(first.page).catch((e) => {
      result.errors.push(`поиск: ${e.message}`);
      return null;
    });
    await closeBook(first, book);

    for (let i = 0; i < repeat; i++) {
      // Листаем в другое место, закрываем, открываем снова.
      const opened = await openBook(main, book);
      await opened.page.evaluate(`window.__burmaReader.goToFraction(${FRACTIONS[i % FRACTIONS.length]})`);
      await opened.page.evaluate('window.__burmaReader.next()');
      await sleep(300);
      const expected = (await opened.page.evaluate('window.__burmaReader.location()')).cfi;
      await closeBook(opened, book);
      const again = await openBook(main, book);
      result.reopen.push({ totalMs: again.totalMs, paintMs: again.paintMs, phases: again.phases });
      if (again.location.cfi === expected) result.same++;
      else result.errors.push(`позиция: ожидалась ${expected}, открылась ${again.location.cfi}`);
      await closeBook(again, book);
    }
    const reopen = stats(result.reopen.map((r) => r.totalMs));
    const paint = stats(result.reopen.map((r) => r.paintMs ?? 0));
    result.reopenStats = reopen;
    report.books.push(result);
    console.log(
      `${book.title.slice(0, 30).padEnd(31)}${book.format.padEnd(9)}${(fixed(book.size / 1048576, 1) + ' МБ').padStart(8)}` +
        `${(fixed(result.first.totalMs) + ' мс').padStart(14)}${(fixed(reopen.median) + ' мс').padStart(19)}` +
        `${(fixed(reopen.max) + ' мс').padStart(8)}${(fixed(paint.median) + ' мс').padStart(7)}  ${result.same}/${repeat}`,
    );
    for (const e of result.errors) console.log(`    ! ${e}`);
  }

  console.log('\nФазы повторного открытия (медианы), мс: до скрипта · сведения о книге · разбор · вёрстка и позиция · показ');
  for (const b of report.books) {
    const med = (k) => fixed(stats(b.reopen.map((r) => r.phases[k])).median);
    console.log(`  ${b.title.slice(0, 30).padEnd(31)} ${med('script')} · ${med('info')} · ${med('parsed')} · ${med('rendered')} · ${med('shown')}`);
  }
  console.log('\nЛистание (от next() до кадра), мс: медиана / p90 / макс');
  for (const b of report.books.filter((b) => b.turns)) {
    console.log(`  ${b.title.slice(0, 30).padEnd(31)} ${fixed(b.turns.median, 1)} / ${fixed(b.turns.p90, 1)} / ${fixed(b.turns.max, 1)}`);
  }

  console.log('\nПоиск по книге от середины, мс: переход к ближайшему / весь поиск / самая долгая пауза кадров');
  for (const b of report.books.filter((b) => b.search)) {
    const s = b.search;
    const found = s.noText ? 'нет текста' : `«${s.query}»: ${s.hits}${s.truncated ? '+' : ''} совп.`;
    console.log(`  ${b.title.slice(0, 30).padEnd(31)} ${fixed(s.jumpMs)} / ${fixed(s.totalMs)} / ${fixed(s.maxGapMs)}  (${found})`);
  }

  // Память: с открытой большой книгой и после закрытия всех окон читалки.
  const novel = books.find((b) => b.format === 'EPUB' && b.size > 1e6) ?? books[0];
  const opened = await openBook(main, novel);
  await sleep(3000);
  report.memoryReading = await measureMemory(child.pid);
  await closeBook(opened, novel);
  await sleep(3000);
  report.memoryAfter = await measureMemory(child.pid);
  console.log(
    `\nПамять (частная): до открытия книг ${report.memoryBase.privateWorkingSetMb} МБ, ` +
      `с открытой книгой «${novel.title}» ${report.memoryReading.privateWorkingSetMb} МБ, ` +
      `после закрытия читалки ${report.memoryAfter.privateWorkingSetMb} МБ`,
  );
  main.close();
} finally {
  await killTree(child);
}

mkdirSync('bench-results', { recursive: true });
const outFile = `bench-results/reader-${report.date.replace(/[:.]/g, '-')}.json`;
writeFileSync(outFile, JSON.stringify(report, null, 2));
console.log(`\nПодробности: ${outFile}`);
