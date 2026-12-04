/**
 * Меню правой кнопки на странице книги — вместо стандартного меню WebView2, которое ядро гасит
 * (context_menu.rs). Выделенный текст: копировать, найти в словаре, найти в книге. Страница PDF и CBZ:
 * копировать картинкой и сохранить в PNG в полном разрешении; картинка в тексте EPUB и FB2 — так же.
 */
import type { MenuEntry } from '../lib/components/ContextMenu.svelte';
import { t } from '../lib/i18n';
import { readerApi } from './api';
import { lookupable } from './dictionary.svelte';
import { framePoint, rangeRect } from './highlights';
import { imagePng } from './png';
import { reader } from './state.svelte';

const strings = t.reader.menu;

type Point = { x: number; y: number };

interface Picture {
  /** Страница фиксированной вёрстки (PDF, CBZ), а не картинка в тексте. */
  page: boolean;
  /** Имя файла без расширения. */
  name: string;
  png: () => Promise<Blob>;
}

/** Правая кнопка в документе книги (раздела или страницы PDF с номером index). */
export function onContextMenu(doc: Document, index: number, e: MouseEvent): void {
  const target = e.target as Element | null;
  // У полей ввода — стандартное меню (вырезать, вставить).
  if (target?.closest?.('input, textarea, [contenteditable="true"]')) return;
  const point = framePoint(doc, e.clientX, e.clientY);
  const items = point ? menuItems(doc, index, target, point) : [];
  if (!point || items.length === 0) {
    // Пунктов нет — меню нет; в разработке — стандартное (в нём инструменты разработчика).
    if (!import.meta.env.DEV) e.preventDefault();
    return;
  }
  e.preventDefault();
  reader.menu = { ...point, items };
}

function menuItems(doc: Document, index: number, target: Element | null, point: Point): MenuEntry[] {
  const items: MenuEntry[] = [];
  const selection = doc.getSelection();
  const text = selection && !selection.isCollapsed && selection.rangeCount > 0 ? selection.toString().trim() : '';
  if (selection && text) {
    const range = selection.getRangeAt(0).cloneRange();
    items.push(
      { kind: 'action', label: strings.copy, action: () => copyText(text) },
      { kind: 'action', label: strings.lookup, disabled: !lookupable(text), action: () => lookup(text, range, point) },
      { kind: 'action', label: strings.find, action: () => find(text) },
    );
  }
  const picture = pictureAt(index, target);
  if (picture) {
    if (items.length) items.push({ kind: 'separator' });
    items.push(
      { kind: 'action', label: picture.page ? strings.copyPage : strings.copyImage, action: () => copyPicture(picture) },
      { kind: 'action', label: picture.page ? strings.savePage : strings.saveImage, action: () => void savePicture(picture) },
    );
  }
  return items;
}

/** Страница PDF или CBZ (номер index) — или картинка в тексте книги под указателем. */
function pictureAt(index: number, target: Element | null): Picture | null {
  const book = reader.view?.book;
  if (!book) return null;
  const title = reader.info?.title ?? '';
  if (reader.fixedLayout) {
    const pageImage = book.pageImage?.bind(book);
    if (!pageImage) return null;
    return { page: true, name: strings.pageFile(title, index + 1), png: () => pageImage(index) };
  }
  const src = imageSource(target?.closest?.('img, image') ?? null);
  if (!src) return null;
  return { page: false, name: strings.imageFile(title), png: () => imagePng(src) };
}

/** Адрес картинки: <img> или <image> в SVG (так часто сделаны обложки EPUB). */
function imageSource(el: Element | null): string | null {
  if (!el) return null;
  const raw =
    el.localName === 'img'
      ? (el as HTMLImageElement).currentSrc || el.getAttribute('src')
      : (el.getAttribute('href') ?? el.getAttributeNS('http://www.w3.org/1999/xlink', 'href'));
  if (!raw) return null;
  try {
    return new URL(raw, el.ownerDocument.baseURI).href;
  } catch {
    return null;
  }
}

function copyText(text: string): void {
  navigator.clipboard.writeText(text).catch((err: unknown) => console.error('copy', err));
}

/** Карточка словаря у выделенного текста (не нашлось его на экране — у указателя). */
function lookup(text: string, range: Range, point: Point): void {
  const visible = reader.view?.getBoundingClientRect();
  const anchor = (visible && rangeRect(range, visible)) ?? { left: point.x, right: point.x, top: point.y, bottom: point.y };
  reader.closePopup();
  reader.dictionary.show(text, anchor);
}

/** Поиск по книге; выделенный текст — в строке поиска. */
function find(text: string): void {
  void reader.search.start(text.replace(/\s+/g, ' '));
  reader.openSearch();
}

function copyPicture(picture: Picture): void {
  // Картинка ещё рисуется: буферу обмена отдаётся обещание — запись остаётся в рамках щелчка по пункту.
  const item = new ClipboardItem({ 'image/png': picture.png() });
  navigator.clipboard.write([item]).then(
    () => reader.showToast(picture.page ? strings.pageCopied : strings.imageCopied),
    (err: unknown) => {
      console.error('copy image', err);
      reader.showToast(strings.copyFailed);
    },
  );
}

async function savePicture(picture: Picture): Promise<void> {
  // Картинка рисуется, пока в окне сохранения выбирают файл.
  const png = picture.png();
  png.catch(() => {});
  try {
    if (!(await readerApi.chooseImagePath(picture.name))) return;
    const path = await readerApi.saveImage(new Uint8Array(await (await png).arrayBuffer()));
    reader.showToast(strings.saved(path));
  } catch (err) {
    console.error('save image', err);
    reader.showToast(strings.saveFailed);
  }
}
