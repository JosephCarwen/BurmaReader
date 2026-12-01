import { createReadStream, readdirSync, readFileSync } from 'node:fs';
import { extname, join } from 'node:path';
import { defineConfig, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// https://v2.tauri.app/start/frontend/vite/
const host = process.env.TAURI_DEV_HOST;

/** Файлы pdf.js для читалки: собранная библиотека, воркер и данные (карты, шрифты, wasm). */
const PDFJS = 'node_modules/pdfjs-dist';
const MIME: Record<string, string> = {
  '.mjs': 'text/javascript',
  '.js': 'text/javascript',
  '.wasm': 'application/wasm',
};

/** URL под /pdfjs/ → файл в pdfjs-dist. */
function pdfjsFiles(): Map<string, string> {
  const files = new Map([
    ['pdf.min.mjs', join(PDFJS, 'build/pdf.min.mjs')],
    ['pdf.worker.min.mjs', join(PDFJS, 'build/pdf.worker.min.mjs')],
  ]);
  for (const dir of ['cmaps', 'standard_fonts', 'wasm', 'iccs']) {
    for (const name of readdirSync(join(PDFJS, dir))) {
      // Скрипты внутри PDF (quickjs) читалка не выполняет.
      if (!name.toLowerCase().includes('quickjs')) files.set(`${dir}/${name}`, join(PDFJS, dir, name));
    }
  }
  return files;
}

/**
 * pdf.js не входит в сборку читалки: он большой и нужен только для PDF. Его файлы лежат в /pdfjs/
 * (в разработке отдаются из node_modules, при сборке окна читалки копируются в dist).
 */
function pdfjsAssets(): Plugin {
  let emit = false;
  return {
    name: 'burma-pdfjs',
    configureServer(server) {
      const files = pdfjsFiles();
      server.middlewares.use('/pdfjs/', (req, res, next) => {
        const file = files.get(decodeURIComponent((req.url ?? '').split('?')[0].replace(/^\//, '')));
        if (!file) return next();
        res.setHeader('Content-Type', MIME[extname(file)] ?? 'application/octet-stream');
        createReadStream(file).pipe(res);
      });
    },
    buildStart(options) {
      emit = JSON.stringify(options.input ?? '').includes('reader.html');
    },
    generateBundle() {
      if (!emit) return;
      for (const [name, file] of pdfjsFiles()) {
        this.emitFile({ type: 'asset', fileName: `pdfjs/${name}`, source: readFileSync(file) });
      }
    },
  };
}

export default defineConfig({
  plugins: [svelte(), pdfjsAssets()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: 'ws', host, port: 1421 } : undefined,
    // bench-data — тысячи папок книг для замеров: обход их наблюдателем занимал минуты.
    watch: { ignored: ['**/src-tauri/**', '**/bench-data/**', '**/bench-results/**'] },
  },
  build: {
    // WebView2 — всегда свежий Chromium, полифилы не нужны.
    target: 'es2023',
    modulePreload: { polyfill: false },
    reportCompressedSize: false,
    rolldownOptions: {
      // Один файл скриптов: отдельные чанки (редакторы метаданных) добавляют запросы при запуске,
      // а их ленивая загрузка экономит меньше, чем стоит (~20 КБ кода).
      // Окно читалки собирается отдельно (vite.reader.config.ts), тоже одним файлом.
      output: { codeSplitting: false },
    },
  },
});
