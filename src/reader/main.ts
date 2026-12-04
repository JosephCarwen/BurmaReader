import { listen } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import '../app.css';
import './reader.css';
import Reader from './Reader.svelte';
import { applyTheme } from './settings.svelte';
import { reader } from './state.svelte';

// Сведения о книге и её файл запрашиваются сразу, параллельно с монтированием интерфейса.
reader.start(performance.now());
applyTheme();

if (!import.meta.env.DEV) {
  document.addEventListener('contextmenu', (e) => {
    const target = e.target as HTMLElement | null;
    if (!target?.closest('input, textarea, [contenteditable="true"]')) e.preventDefault();
  });
}

// Окно создано скрытым: ядро покажет его, когда страница книги будет отрисована (reader.open).
const app = mount(Reader, { target: document.getElementById('reader')! });
export default app;

// Сменили язык интерфейса в главном окне: позиция сохраняется, окно открывается заново.
void listen('ui-language', async () => {
  await reader.flush().catch(() => {});
  location.reload();
});
