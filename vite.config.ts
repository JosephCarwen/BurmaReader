import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// https://v2.tauri.app/start/frontend/vite/
const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: 'ws', host, port: 1421 } : undefined,
    watch: { ignored: ['**/src-tauri/**'] },
  },
  build: {
    // WebView2 — всегда свежий Chromium, полифилы не нужны.
    target: 'es2023',
    modulePreload: { polyfill: false },
    reportCompressedSize: false,
    rolldownOptions: {
      // Один файл скриптов: отдельные чанки (редакторы метаданных) добавляют запросы при запуске,
      // а их ленивая загрузка экономит меньше, чем стоит (~20 КБ кода).
      output: { codeSplitting: false },
    },
  },
});
