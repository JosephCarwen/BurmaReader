# BurmaReader

Быстрая библиотека электронных книг и читалка для Windows: Tauri 2 (Rust) + Svelte 5 в системном WebView2.

## Требования
- Rust (stable, MSVC) и Visual Studio Build Tools с компонентом C++;
- Node.js 22+;
- WebView2 Runtime (есть в Windows 10/11).

## Команды
```sh
npm install
npx tauri dev                  # запуск в режиме разработки
npm run check                  # проверка типов и a11y (svelte-check)
npx tauri build --no-bundle    # release-сборка: src-tauri/target/release/burmareader.exe
npx tauri build                # установщик NSIS
npm run bench:startup -- --runs 10   # замер запуска и памяти release-сборки
```

## Структура
- `src/` — интерфейс (Svelte 5). Все строки интерфейса — в `src/lib/i18n/ru.ts`.
- `src-tauri/` — ядро на Rust и настройки Tauri.
- `scripts/` — замеры производительности.

Лицензия: MIT.
