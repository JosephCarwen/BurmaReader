/** Общие части скриптов замеров: аргументы, запуск программы, память, CDP. */
import { execFile } from 'node:child_process';
import { createInterface } from 'node:readline';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** --key value и --flag → { key: 'value', flag: true }. */
export function parseArgs(argv) {
  const out = {};
  for (let i = 0; i < argv.length; i++) {
    const m = /^--([\w-]+)$/.exec(argv[i]);
    if (m) out[m[1]] = argv[i + 1]?.startsWith('--') ? true : (argv[++i] ?? true);
  }
  return out;
}

/** Минимум, медиана, 90-й перцентиль и максимум. */
export function stats(values) {
  const s = [...values].sort((a, b) => a - b);
  const q = (p) => s[Math.min(s.length - 1, Math.floor(p * s.length))];
  return { min: s[0], median: q(0.5), p90: q(0.9), max: s.at(-1) };
}

/** Ждёт строку BURMA_READY (ядро печатает её, если задан BURMA_BENCH_STARTUP). */
export function waitReady(child, timeoutMs = 20_000) {
  return new Promise((resolvePromise, reject) => {
    const timer = setTimeout(() => reject(new Error('окно не сообщило о готовности')), timeoutMs);
    const lines = createInterface({ input: child.stdout });
    lines.on('line', (line) => {
      if (!line.startsWith('BURMA_READY ')) return;
      const fields = Object.fromEntries(
        line
          .slice('BURMA_READY '.length)
          .split(' ')
          .map((kv) => kv.split('='))
          .map(([k, v]) => [k, Number(v)]),
      );
      clearTimeout(timer);
      resolvePromise({
        epochMs: fields.epoch_ms,
        sinceStartMs: fields.since_start_ms,
        phases: {
          beforeMain: 0, // вызывающий знает момент spawn() и заполнит сам
          webview: fields.webview_ms,
          load: fields.load_ms,
          mount: fields.mount_ms,
          ipcShow: fields.ipc_show_ms,
        },
      });
    });
    child.once('exit', (code) => reject(new Error(`процесс завершился с кодом ${code}`)));
  });
}

// Потомки процесса по ParentProcessId. Windows переиспользует номера процессов, поэтому
// потомок засчитывается, только если создан позже родителя: иначе в дерево попадают чужие
// программы, чей давно завершённый родитель имел тот же номер.
const MEMORY_PS = `
$root = [int]$args[0]
$all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, CreationDate
$created = @{}
foreach ($p in $all) { $created[[int]$p.ProcessId] = $p.CreationDate }
$ids = New-Object 'System.Collections.Generic.HashSet[int]'
[void]$ids.Add($root)
do {
  $added = 0
  foreach ($p in $all) {
    $parent = [int]$p.ParentProcessId
    if ($ids.Contains($parent) -and -not $ids.Contains([int]$p.ProcessId) -and $p.CreationDate -ge $created[$parent]) {
      [void]$ids.Add([int]$p.ProcessId); $added++
    }
  }
} while ($added -gt 0)
@(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process |
  Where-Object { $ids.Contains([int]$_.IDProcess) } |
  Select-Object IDProcess, Name, WorkingSetPrivate, WorkingSet, PrivateBytes) | ConvertTo-Json -Compress
`;

/** Память всего дерева процессов (программа + WebView2): «частный рабочий набор» — столбец «Память» диспетчера задач. */
export async function measureMemory(pid) {
  const { stdout } = await execFileAsync('powershell.exe', [
    '-NoProfile',
    '-NonInteractive',
    '-Command',
    `& { ${MEMORY_PS} } ${pid}`,
  ]);
  const procs = JSON.parse(stdout.trim() || '[]');
  const mb = (b) => b / 1024 / 1024;
  const sum = (key) => procs.reduce((s, p) => s + Number(p[key]), 0);
  return {
    processes: procs.map((p) => ({
      name: p.Name,
      privateWsMb: +mb(p.WorkingSetPrivate).toFixed(1),
      wsMb: +mb(p.WorkingSet).toFixed(1),
    })),
    privateWorkingSetMb: +mb(sum('WorkingSetPrivate')).toFixed(1),
    workingSetMb: +mb(sum('WorkingSet')).toFixed(1),
    privateBytesMb: +mb(sum('PrivateBytes')).toFixed(1),
  };
}

/** Сворачивает (minimize = true) или разворачивает главное окно процесса. */
export async function showWindow(pid, minimize) {
  const cmd = minimize ? 6 : 9; // SW_MINIMIZE, SW_RESTORE
  await execFileAsync('powershell.exe', [
    '-NoProfile',
    '-NonInteractive',
    '-Command',
    `Add-Type -Name W -Namespace U -MemberDefinition '[DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h, int n);'; ` +
      `$h = (Get-Process -Id ${pid}).MainWindowHandle; [U.W]::ShowWindowAsync($h, ${cmd}) | Out-Null`,
  ]);
}

export async function killTree(child) {
  if (child.exitCode !== null) return;
  const exited = new Promise((r) => child.once('exit', r));
  await execFileAsync('taskkill', ['/PID', String(child.pid), '/T', '/F']).catch(() => {});
  await exited;
}

/** Страницы окон (протокол отладки Chromium); match — отбор по адресу страницы. */
export async function listPages(port, match = () => true) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    return list.filter((t) => t.type === 'page' && match(t.url));
  } catch {
    return []; // порт ещё не открыт
  }
}

/**
 * Подключение к странице окна через протокол отладки Chromium (порт из --remote-debugging-port).
 * match — отбор страницы по адресу (по умолчанию первая).
 */
export async function connectCdp(port, match = () => true, timeoutMs = 10_000) {
  let targets = [];
  const until = Date.now() + timeoutMs;
  while (targets.length === 0 && Date.now() < until) {
    targets = await listPages(port, match);
    if (targets.length === 0) await sleep(20);
  }
  if (targets.length === 0) throw new Error('страница окна не найдена');
  const ws = new WebSocket(targets[0].webSocketDebuggerUrl);
  await new Promise((r, reject) => {
    ws.addEventListener('open', r);
    ws.addEventListener('error', reject);
  });
  let nextId = 1;
  const pending = new Map();
  ws.addEventListener('message', (ev) => {
    const msg = JSON.parse(ev.data);
    if (msg.id && pending.has(msg.id)) {
      pending.get(msg.id)(msg);
      pending.delete(msg.id);
    }
  });
  const send = (method, params = {}) =>
    new Promise((res, rej) => {
      const id = nextId++;
      pending.set(id, (m) => (m.error ? rej(new Error(`${method}: ${m.error.message}`)) : res(m.result)));
      ws.send(JSON.stringify({ id, method, params }));
    });
  /** Выполняет выражение в странице (промисы дожидаются) и возвращает значение. */
  const evaluate = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) {
      throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    }
    return r.result.value;
  };
  return { send, evaluate, close: () => ws.close() };
}
