#!/usr/bin/env node
/**
 * Замер запуска и памяти BurmaReader.
 *
 *   npm run bench:startup -- [--runs 10] [--idle 4000] [--exe путь/к/burmareader.exe]
 *
 * Для каждого прогона:
 *  - время от вызова spawn() до момента, когда окно показано с отрисованным интерфейсом
 *    (ядро печатает BURMA_READY по команде frontend_ready, если задан BURMA_BENCH_STARTUP);
 *  - через --idle мс простоя — память всего дерева процессов (программа + процессы WebView2):
 *    «частный рабочий набор» (столбец «Память» в диспетчере задач) и полный рабочий набор.
 *
 * Сначала соберите release: npx tauri build --no-bundle
 */
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { killTree, measureMemory, parseArgs, sleep, stats, waitReady } from './bench-common.mjs';

const args = parseArgs(process.argv.slice(2));
const exe = resolve(args.exe ?? 'src-tauri/target/release/burmareader.exe');
const runs = Number(args.runs ?? 10);
const idleMs = Number(args.idle ?? 4000);

if (process.platform !== 'win32') {
  console.error('Скрипт рассчитан на Windows (WebView2).');
  process.exit(1);
}
if (!existsSync(exe)) {
  console.error(`Не найден ${exe}. Соберите release: npx tauri build --no-bundle`);
  process.exit(1);
}

const results = [];
for (let run = 1; run <= runs; run++) {
  const t0 = Date.now();
  const child = spawn(exe, [], {
    env: { ...process.env, BURMA_BENCH_STARTUP: '1' },
    stdio: ['ignore', 'pipe', 'ignore'],
    windowsHide: false,
  });
  try {
    const ready = await waitReady(child);
    const startupMs = ready.epochMs - t0;
    const phases = { ...ready.phases, beforeMain: startupMs - ready.sinceStartMs };
    await sleep(idleMs);
    const memory = await measureMemory(child.pid);
    results.push({ run, startupMs, sinceStartMs: ready.sinceStartMs, phases, memory });
    console.log(
      `прогон ${String(run).padStart(2)}: окно готово за ${String(startupMs).padStart(4)} мс ` +
        `[до main ${phases.beforeMain}, WebView2 ${phases.webview}, загрузка ${phases.load}, ` +
        `монтирование ${phases.mount}, IPC и показ ${phases.ipcShow}], ` +
        `память: ${memory.privateWorkingSetMb} МБ частная / ${memory.workingSetMb} МБ рабочий набор`,
    );
  } finally {
    await killTree(child);
    // Даём процессам WebView2 полностью завершиться перед следующим прогоном.
    await sleep(1500);
  }
}

const summary = {
  date: new Date().toISOString(),
  exe,
  runs,
  idleMs,
  startupMs: stats(results.map((r) => r.startupMs)),
  sinceStartMs: stats(results.map((r) => r.sinceStartMs)),
  firstRunStartupMs: results[0]?.startupMs,
  phasesMedianMs: Object.fromEntries(
    ['beforeMain', 'webview', 'load', 'mount', 'ipcShow'].map((k) => [k, stats(results.map((r) => r.phases[k])).median]),
  ),
  privateWorkingSetMb: stats(results.map((r) => r.memory.privateWorkingSetMb)),
  workingSetMb: stats(results.map((r) => r.memory.workingSetMb)),
  lastRunProcesses: results.at(-1)?.memory.processes,
};

console.log('\nИтог:');
console.log(`  запуск до готового окна, мс: ${JSON.stringify(summary.startupMs)} (первый прогон: ${summary.firstRunStartupMs})`);
console.log(`  от старта main, мс:           ${JSON.stringify(summary.sinceStartMs)}`);
const ph = summary.phasesMedianMs;
console.log(
  `  фазы (медианы), мс: до main ${ph.beforeMain} · Tauri + WebView2 до навигации ${ph.webview} · ` +
    `загрузка HTML/JS ${ph.load} · монтирование ${ph.mount} · IPC и показ окна ${ph.ipcShow}`,
);
console.log(`  память в простое, частная, МБ: ${JSON.stringify(summary.privateWorkingSetMb)}`);
console.log(`  рабочий набор, МБ:             ${JSON.stringify(summary.workingSetMb)}`);
console.log('  процессы последнего прогона:');
for (const p of summary.lastRunProcesses ?? []) {
  console.log(`    ${p.name.padEnd(28)} ${String(p.privateWsMb).padStart(7)} МБ частная  ${String(p.wsMb).padStart(7)} МБ всего`);
}

mkdirSync('bench-results', { recursive: true });
const outFile = `bench-results/startup-${summary.date.replace(/[:.]/g, '-')}.json`;
writeFileSync(outFile, JSON.stringify({ summary, results }, null, 2));
console.log(`\nПодробности: ${outFile}`);
