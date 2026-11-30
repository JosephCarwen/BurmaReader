import { mount, tick } from 'svelte';
import './app.css';
import App from './App.svelte';
import { notifyReady } from './lib/native';
import { theme } from './lib/state/theme.svelte';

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

const app = mount(App, { target: document.getElementById('app')! });

// Окно создаётся скрытым. В скрытом WebView requestAnimationFrame и таймеры тормозятся,
// поэтому ждём только применения изменений Svelte (микрозадача) и сразу просим показать окно.
await tick();
void notifyReady(theme.effective, { timeOrigin: performance.timeOrigin, scriptStart, mounted: performance.now() });

export default app;
