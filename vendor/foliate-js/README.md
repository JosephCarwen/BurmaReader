# foliate-js

Копия [foliate-js](https://github.com/johnfactotum/foliate-js) (MIT, см. LICENSE) — только модули,
которые нужны читалке BurmaReader.

- Версия: коммит `78914aef4466eb960965702401634c2cb348e9b1` (2026-05-01).
- Изменения: в `view.js` убраны `makeBook` с загрузчиками архивов (zip.js, MOBI, CBZ, PDF)
  и `initTTS`: книги собирает `src/reader/book.ts`, файлы EPUB распаковывает ядро на Rust,
  FB2 ядро переводит в XHTML само (`src-tauri/src/formats/fb2_html.rs`, разметка как в fb2.js),
  PDF открывает свой адаптер на pdf.js (`src/reader/pdf.ts`). В `epub.js` классу EPUB добавлены
  `loadItem` и `unloadItem`: ими грузятся части больших файлов XHTML (`src/reader/book.ts`).
  В `paginator.js` (`getVisibleRange`) скрытые элементы не считаются видимыми: их нулевой
  прямоугольник попадал на первую страницу раздела. Остальные файлы не менялись.
- Типы для TypeScript — `*.d.ts` рядом с модулями (только то, что используется).

Обновление: скопировать те же файлы из нового коммита, повторить правки `view.js`,
проверить читалку и `npm run bench:reader`.
