#!/usr/bin/env node
/**
 * Замер импорта книг и отзывчивости интерфейса во время импорта.
 *
 *   npm run bench:import -- [--count 1000] [--books папка] [--exe путь] [--keep]
 *
 * Если папки с книгами нет, она создаётся генератором (cargo run --release --example gen_books).
 * Программа запускается на новой пустой библиотеке во временной папке (BURMA_LIBRARY_DIR,
 * кэш миниатюр — рядом, BURMA_CACHE_DIR),
 * импортирует папку (BURMA_BENCH_IMPORT) и печатает:
 *  - время импорта и счётчики;
 *  - паузы между кадрами интерфейса (самая длинная и число кадров дольше 50 мс);
 *  - самое долгое время ответа ядра на лёгкую команду во время импорта.
 *
 * Сначала соберите release: npx tauri build --no-bundle
 */
import { execFileSync, spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';

function parseArgs(argv) {
  const out = {};
  for (let i = 0; i < argv.length; i++) {
    const m = /^--([\w-]+)$/.exec(argv[i]);
    if (m) out[m[1]] = argv[i + 1] === undefined || argv[i + 1].startsWith('--') ? true : argv[++i];
  }
  return out;
}

const args = parseArgs(process.argv.slice(2));
const count = Number(args.count ?? 1000);
const exe = resolve(args.exe ?? 'src-tauri/target/release/burmareader.exe');
const books = resolve(args.books ?? `bench-data/books-${count}`);
const TIMEOUT_MS = 10 * 60_000;

if (!existsSync(exe)) {
  console.error(`Не найден ${exe}. Соберите release: npx tauri build --no-bundle`);
  process.exit(1);
}

if (!existsSync(books) || readdirSync(books).length === 0) {
  console.log(`Генерирую ${count} книг в ${books}…`);
  execFileSync('cargo', ['run', '--release', '--example', 'gen_books', '--', String(count), books], {
    cwd: 'src-tauri',
    stdio: 'inherit',
  });
}
const files = readdirSync(books).length;

const libraryDir = mkdtempSync(join(tmpdir(), 'burmareader-bench-'));
// Миниатюры — во временную папку рядом, а не в кэш программы в AppData.
const cacheDir = `${libraryDir}-cache`;
const lines = {};
const started = Date.now();
const child = spawn(exe, [], {
  env: {
    ...process.env,
    BURMA_LIBRARY_DIR: libraryDir,
    BURMA_CACHE_DIR: cacheDir,
    BURMA_BENCH_IMPORT: books,
    BURMA_BENCH_STARTUP: '1',
  },
  stdio: ['ignore', 'pipe', 'ignore'],
});
createInterface({ input: child.stdout }).on('line', (line) => {
  const [tag, ...rest] = line.split(' ');
  if (tag.startsWith('BURMA_')) {
    lines[tag] = Object.fromEntries(rest.map((kv) => kv.split('=')).map(([k, v]) => [k, Number(v)]));
  }
});

const timer = setTimeout(() => {
  console.error('Время вышло, завершаю процесс');
  execFileSync('taskkill', ['/PID', String(child.pid), '/T', '/F']);
}, TIMEOUT_MS);
const exitCode = await new Promise((r) => child.once('exit', r));
clearTimeout(timer);

const done = lines.BURMA_IMPORT_DONE;
const ui = lines.BURMA_UI_STATS;
console.log(`\nКниг в папке: ${files}, библиотека: ${libraryDir}`);
if (!done) {
  console.error(`Импорт не завершился (код выхода ${exitCode}).`);
  process.exit(1);
}
const seconds = done.elapsed_ms / 1000;
console.log(`Импорт: ${seconds.toFixed(1)} с (${(done.total / seconds).toFixed(0)} книг/с)`);
console.log(`  добавлено ${done.added}, новых форматов ${done.merged}, дубликатов ${done.duplicates}, ошибок ${done.failed}`);
if (ui) {
  console.log('Интерфейс во время импорта:');
  console.log(
    `  кадров: ${ui.frames}, самая длинная пауза между кадрами: ${ui.max_frame_ms} мс ` +
      `(через ${ui.max_frame_at_ms} мс после начала), кадров дольше 50 мс: ${ui.long_frames}`,
  );
  console.log(`  ответ ядра на команду: максимум ${ui.max_ipc_ms} мс (${ui.ipc_calls} вызовов)`);
}
console.log(`Всего от запуска до выхода: ${((Date.now() - started) / 1000).toFixed(1)} с`);

if (!args.keep) {
  rmSync(libraryDir, { recursive: true, force: true });
  rmSync(cacheDir, { recursive: true, force: true });
}
