import { mount, tick } from 'svelte';
import './app.css';
import App from './App.svelte';
import { api } from './lib/api';
import { t } from './lib/i18n';
import { isTauri, notifyReady } from './lib/native';
import { filters } from './lib/state/filters.svelte';
import { importer } from './lib/state/importer.svelte';
import { jobs } from './lib/state/jobs.svelte';
import { library } from './lib/state/library.svelte';
import { initSync } from './lib/state/sync';
import { theme } from './lib/state/theme.svelte';

/** Сколько окно готово ждать данных библиотеки перед показом. */
const PRELOAD_LIMIT_MS = 500;

// Импорты уже вычислены: от начала навигации до этой точки — загрузка HTML и разбор JS.
const scriptStart = performance.now();

// Тема ставится до монтирования, чтобы первый кадр был сразу в нужных цветах.
theme.init();

if (!import.meta.env.DEV) {
  // Меню браузера («Назад», «Обновить»…) в десктопной программе не нужно; в полях ввода оставляем.
  document.addEventListener('contextmenu', (e) => {
    const target = e.target as HTMLElement | null;
    if (!target?.closest('input, textarea, [contenteditable="true"]')) e.preventDefault();
  });
}

// Данные запрашиваются сразу, параллельно с монтированием: база к этому моменту уже открыта
// в фоне, и окно показывается сразу с книгами.
const preload = isTauri
  ? Promise.all([library.preload(), filters.load()]).catch((err) => console.error('preload', err))
  : Promise.resolve();
if (isTauri) {
  void initSync();
  void importer.init();
  void jobs.init();
}

const app = mount(App, { target: document.getElementById('app')! });

// Замеры интерфейса (scripts/bench-library.mjs): модуль грузится только по этому вызову.
(window as unknown as { __burmaBench: () => Promise<unknown> }).__burmaBench = () => import('./lib/bench');

// Окно создаётся скрытым. В скрытом WebView requestAnimationFrame тормозится, поэтому ждём
// только данных (не дольше PRELOAD_LIMIT_MS) и применения изменений Svelte.
await Promise.race([preload, new Promise((resolve) => setTimeout(resolve, PRELOAD_LIMIT_MS))]);
await tick();
const shown = notifyReady(theme.effective, { timeOrigin: performance.timeOrigin, scriptStart, mounted: performance.now() });
// Сервер для телефона (если включён) — после показа окна: строки каталога для телефона берутся из интерфейса.
if (isTauri) {
  void Promise.resolve(shown)
    .catch(() => {})
    .then(() => api.startServer(t.phone))
    .catch((err) => console.error('server', err));
}

export default app;
