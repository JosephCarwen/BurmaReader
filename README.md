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
cd src-tauri && cargo test           # тесты парсеров, импорта, поиска и редактора
```

## Замеры (на release-сборке)
```sh
npm run bench:startup -- --runs 10   # запуск и память в простое
npm run bench:import                 # импорт 1000 EPUB (книги генерируются сами)

# Библиотека на 10 000 книг (один раз, через настоящий импорт):
cd src-tauri && cargo run --release --example gen_library -- 10000 ../bench-data/library-10000
npm run bench:library                # поиск, сортировка, прокрутка, редактор, память
cd src-tauri && cargo run --release --example bench_queries -- ../bench-data/library-10000   # SQL ядра
```
Запуск на другой библиотеке, не трогая настройки: `BURMA_LIBRARY_DIR=<папка>` (и `BURMA_CACHE_DIR=<папка>` для миниатюр).

## Поиск
- `война мир` — книги, где есть слова, начинающиеся так, в названии, авторах, серии или тегах;
  `"тихий сад"` — фраза; «ё» и «е» не различаются.
- `author:толст`, `series:маяк`, `tag:фант` — часть имени; `author:"=Лев Толстой"` — точно.
- `title:`, `publisher:`, `description:` — слова только в этом поле.
- `format:epub`, `rating:4`, `rating:>=4`, `rating:0` (без оценки), `language:ru`, `isbn:978…`.
- `-tag:роман` — исключить; условия объединяются через «И». Поля можно писать по-русски:
  `автор:`, `серия:`, `тег:`, `формат:`, `рейтинг:`, `название:`, `издатель:`, `язык:`.
- В дереве фильтров: щелчок — показать книги, Ctrl+щелчок — добавить условие, Shift+щелчок — исключить.

## Клавиши
Ctrl+F — поиск, Enter — искать сразу, Esc — очистить; в списке: E — изменить метаданные,
Enter — читать, Delete — удалить, Ctrl+A — выделить всё; в редакторе: Enter или Ctrl+Enter — сохранить.

## Структура
- `src/` — интерфейс (Svelte 5). Все строки интерфейса — в `src/lib/i18n/ru.ts`.
- `src-tauri/` — ядро на Rust и настройки Tauri.
- `src-tauri/tests/fixtures/` — маленькие тестовые книги (`cargo run --example make_fixtures`).
- `scripts/` — замеры производительности.

Лицензия: MIT.
