/**
 * Книга для foliate-js по формату. Файлы EPUB распаковывает ядро и отдаёт по одному
 * по протоколу book://; FB2 ядро само переводит в разделы XHTML (разбор в JS был в разы медленнее).
 * MOBI, AZW3, AZW и PRC разбирает mobi.js из foliate-js (файл берётся целиком), страницы CBZ
 * ядро отдаёт по одной.
 */
import { EPUB } from '../../vendor/foliate-js/epub.js';
import * as CFI from '../../vendor/foliate-js/epubcfi.js';
import { MOBI, type MobiFile } from '../../vendor/foliate-js/mobi.js';
import type { Book, Loader, MoonChapter, Resolved, Section, TocItem } from '../../vendor/foliate-js/types';
import { bookUrl, type Fb2TocEntry, type ReaderBook, type SplitEntry } from './api';
import { toPng } from './png';
import { PDF_PAGE_SIZE } from './progress';

export class BookLoadError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

async function fetchOk(url: string): Promise<Response> {
  const res = await fetch(url);
  if (!res.ok) throw new BookLoadError(`${res.status} ${url}`, res.status);
  return res;
}

/** Часть большого файла в адресах загрузчика: «путь?piece=n» (см. splitSections). */
const PIECE = '?piece=';

/** Файлы EPUB берутся по одному: архив распаковывает ядро, в память окна попадает только нужное. */
function epubLoader(info: ReaderBook): Loader {
  const sizes = new Map(info.entries.map((e) => [e.name, e.size]));
  const url = (name: string) => {
    if (sizes.has(name)) return bookUrl(info, name);
    const at = name.lastIndexOf(PIECE);
    return at > 0 && sizes.has(name.slice(0, at)) ? bookUrl(info, name.slice(0, at)) + name.slice(at) : null;
  };
  const get = (name: string) => {
    const address = url(name);
    return address ? fetchOk(address) : null;
  };
  return {
    loadText: async (name) => (await get(name))?.text() ?? null,
    loadBlob: async (name, type) => {
      const blob = await (await get(name))?.blob();
      if (!blob) return null;
      return type && blob.type !== type ? new Blob([blob], { type }) : blob;
    },
    getSize: (name) => sizes.get(name) ?? 0,
  };
}

/** Путь CFI внутри документа: номера шагов после «!». */
function cfiSteps(cfi: string): number[] {
  const parsed = CFI.parse(cfi);
  const parts = 'parent' in parsed ? [...parsed.parent, ...parsed.start] : parsed;
  return parts.slice(1).flat().map((step) => step.index);
}

/** Часть файла, в которой место с этим путём CFI. */
function pieceAt(plan: SplitEntry, steps: number[]): number {
  const last = plan.pieces.length - 1;
  for (const [i, step] of plan.container.entries()) {
    const own = steps[i];
    if (own === undefined) return 0;
    // Вне контейнера: до него — первая часть, после — последняя.
    if (own !== step) return own < step ? 0 : last;
  }
  const step = steps[plan.container.length];
  if (step === undefined) return 0;
  let k = 0;
  while (k < last && (plan.pieces[k + 1]?.start ?? Infinity) <= step) k++;
  return k;
}

const decodeFragment = (fragment: string) => {
  try {
    return decodeURIComponent(fragment);
  } catch {
    return fragment;
  }
};

/**
 * Большие файлы XHTML ядро отдаёт частями (src-tauri/src/formats/xhtml_split.rs): у части те же
 * номера элементов, что у файла, поэтому CFI остаются обычными. Раздел-файл заменяется разделами-
 * частями, а CFI и ссылки ведут в часть, где их цель.
 */
function splitSections(book: EPUB, info: ReaderBook): void {
  const plans = new Map(info.splits.map((s) => [s.name, s]));
  /** Номер файла → номер его первого раздела и деление. */
  const first: number[] = [];
  const planOf: (SplitEntry | undefined)[] = [];
  const sections: Section[] = [];
  const chapters: MoonChapter[] = [];
  for (const [chapter, section] of book.sections.entries()) {
    first.push(sections.length);
    const item = typeof section.id === 'string' ? book.resources.getItemByHref(section.id) : undefined;
    const plan = item ? plans.get(item.href) : undefined;
    planOf.push(plan);
    if (!item || !plan) {
      sections.push(section);
      chapters.push({ chapter, before: 0 });
      continue;
    }
    let before = 0;
    for (const piece of plan.pieces) {
      chapters.push({ chapter, before });
      before += piece.text;
    }
    plan.pieces.forEach((piece, k) => {
      const pieceItem = { ...item, href: item.href + PIECE + k };
      sections.push({
        ...section,
        size: piece.size,
        load: () => book.loadItem(pieceItem),
        unload: () => book.unloadItem(pieceItem),
        createDocument: async () =>
          new DOMParser().parseFromString(
            await (await fetchOk(bookUrl(info, plan.name) + PIECE + k)).text(),
            'application/xhtml+xml',
          ),
      });
    });
  }
  book.sections = sections;
  book.moonChapters = chapters;

  const resolveCFI = book.resolveCFI.bind(book);
  book.resolveCFI = (cfi) => {
    const resolved = resolveCFI(cfi);
    const index = first[resolved.index];
    if (index === undefined) return resolved;
    const plan = planOf[resolved.index];
    return { ...resolved, index: plan ? index + pieceAt(plan, cfiSteps(cfi)) : index };
  };

  const anchors = new Map<string, Promise<Record<string, number>>>();
  const anchorsOf = (plan: SplitEntry) => {
    let map = anchors.get(plan.name);
    if (!map) {
      map = fetchOk(`${bookUrl(info, plan.name)}?anchors`).then((res) => res.json());
      map.catch(() => anchors.delete(plan.name));
      anchors.set(plan.name, map);
    }
    return map;
  };
  const resolveHref = book.resolveHref.bind(book);
  book.resolveHref = (href) => {
    const resolved = resolveHref(href) as Resolved | null;
    const index = resolved ? first[resolved.index] : undefined;
    if (!resolved || index === undefined) return resolved;
    const plan = planOf[resolved.index];
    const fragment = href.split('#')[1];
    if (!plan || !fragment) return { ...resolved, index };
    return anchorsOf(plan).then(
      (map) => ({ ...resolved, index: index + (map[fragment] ?? map[decodeFragment(fragment)] ?? 0) }),
      () => ({ ...resolved, index }),
    );
  };
}

const tocItem = (entry: Fb2TocEntry): TocItem => ({
  id: 0, // номера раздаёт foliate-js
  label: entry.label,
  href: entry.href,
  subitems: entry.subitems.length ? entry.subitems.map(tocItem) : null,
});

const anchorSelector = (id: string) => `[data-foliate-id="${CSS.escape(id)}"]`;

/** FB2: разделы XHTML от ядра; адрес раздела для фрейма — blob того же происхождения, что и окно. */
function fb2Book(info: ReaderBook): Book {
  const manifest = info.fb2!;
  const urls = new Map<number, Promise<string>>();
  const sectionUrl = (index: number) => bookUrl(info, `~s/${index}`);
  const load = (index: number) => {
    let url = urls.get(index);
    if (!url) {
      url = fetchOk(sectionUrl(index))
        .then((res) => res.blob())
        .then((blob) => URL.createObjectURL(blob));
      url.catch(() => urls.delete(index));
      urls.set(index, url);
    }
    return url;
  };
  return {
    metadata: { title: info.title, language: manifest.language ?? undefined },
    sections: manifest.sections.map((section, index) => ({
      id: index,
      size: section.size,
      linear: section.linear ? undefined : 'no',
      load: () => load(index),
      createDocument: async () =>
        new DOMParser().parseFromString(await (await fetchOk(sectionUrl(index))).text(), 'application/xhtml+xml'),
    })),
    toc: manifest.toc.map(tocItem),
    resolveHref: (href) => {
      const [section, fragment] = href.split('#');
      if (section) {
        return {
          index: Number(section),
          anchor: fragment === undefined ? () => 0 : (doc) => doc.querySelector(anchorSelector(fragment)),
        };
      }
      // Ссылка внутри книги (сноска): раздел по id элемента.
      const index = fragment === undefined ? undefined : manifest.ids[fragment];
      return index === undefined ? null : { index, anchor: (doc) => doc.getElementById(fragment) };
    },
    splitTOCHref: (href: string) => {
      const [section, fragment] = href.split('#');
      return [Number(section), fragment ?? null];
    },
    getTOCFragment: (doc, id) => (typeof id === 'string' ? doc.querySelector(anchorSelector(id)) : null),
    isExternal: (href) => /^\w+:/i.test(href),
    destroy: () => {
      for (const url of urls.values()) void url.then(URL.revokeObjectURL, () => {});
    },
  };
}

/**
 * Файл в памяти для mobi.js: он читает каждую запись PDB отдельным `slice().arrayBuffer()`,
 * а у Blob это асинхронный запрос (у книги на 2 МБ текста ~500 записей — 120 мс ожидания).
 */
function memoryFile(buffer: ArrayBuffer): MobiFile {
  return { slice: (start, end) => ({ arrayBuffer: () => Promise.resolve(buffer.slice(start, end)) }) };
}

/** Распаковка zlib (шрифты KF8) средствами браузера. */
async function unzlib(data: Uint8Array): Promise<Uint8Array> {
  const stream = new Blob([data as BlobPart]).stream().pipeThrough(new DecompressionStream('deflate'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

const escapeAttr = (s: string) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');

/** Сколько следующих страниц комикса грузить заранее и дальше скольких от открытой — забывать. */
const COMIC_AHEAD = 4;
const COMIC_KEEP = 8;

/**
 * Комикс CBZ: страница — документ с одной картинкой, размер страницы в единицах размера — как
 * у PDF, чтобы скорость чтения считалась в страницах. Картинки следующих страниц загружаются
 * заранее в память (blob:): фрейм страницы не ждёт ядро (запрос по протоколу — несколько мс).
 */
function comicBook(info: ReaderBook): Book {
  const pages = info.entries;
  const loaded = new Map<number, Promise<{ doc: string; image: string | null }>>();
  const page = (index: number) => {
    let result = loaded.get(index);
    if (!result) {
      const direct = bookUrl(info, pages[index].name);
      result = fetchOk(direct)
        .then((res) => res.blob())
        .then(
          (blob) => URL.createObjectURL(blob),
          () => null, // картинку попробует загрузить сам фрейм
        )
        .then((image) => {
          const src = escapeAttr(image ?? direct);
          const html = `<!DOCTYPE html><html><head><meta charset="utf-8"><style>html,body{margin:0;padding:0}img{display:block}</style></head><body><img src="${src}" alt=""></body></html>`;
          return { doc: URL.createObjectURL(new Blob([html], { type: 'text/html' })), image };
        });
      loaded.set(index, result);
    }
    return result;
  };
  const forget = (index: number) => {
    const result = loaded.get(index);
    loaded.delete(index);
    void result?.then(({ doc, image }) => {
      URL.revokeObjectURL(doc);
      if (image) URL.revokeObjectURL(image);
    });
  };
  const load = async (index: number) => {
    const current = page(index);
    for (const i of [...loaded.keys()]) if (Math.abs(i - index) > COMIC_KEEP) forget(i);
    for (let i = index + 1; i <= Math.min(index + COMIC_AHEAD, pages.length - 1); i++) void page(i);
    return (await current).doc;
  };
  return {
    metadata: { title: info.title },
    rendition: { layout: 'pre-paginated' },
    sections: pages.map((_, index) => ({ id: index, size: PDF_PAGE_SIZE, load: () => load(index) })),
    toc: [],
    resolveHref: (href) => ({ index: Number(href) }),
    splitTOCHref: (href: string) => [Number(href), null],
    getTOCFragment: (doc) => doc.documentElement,
    isExternal: (href) => /^\w+:/i.test(href),
    // Страница в полном разрешении — сама картинка из архива.
    pageImage: async (index) => toPng(await (await fetchOk(bookUrl(info, pages[index].name))).blob()),
    destroy: () => {
      for (const index of [...loaded.keys()]) forget(index);
    },
  };
}

export async function openBook(info: ReaderBook): Promise<Book> {
  switch (info.format) {
    case 'MOBI':
    case 'AZW3':
    case 'AZW':
    case 'PRC': {
      const file = memoryFile(await (await fetchOk(bookUrl(info))).arrayBuffer());
      const book = await new MOBI({ unzlib }).open(file);
      // Позиции в MOBI 6 зависят от деления на разделы (mobi.js, MOBI6_VERSION).
      if (book.mobi6Version) book.positionPrefix = `mobi6v${book.mobi6Version}:`;
      return book;
    }
    case 'CBZ':
      return comicBook(info);
    case 'EPUB': {
      const book = await new EPUB(epubLoader(info)).init();
      if (info.splits.length) splitSections(book, info);
      else book.moonChapters = book.sections.map((_, chapter) => ({ chapter, before: 0 }));
      return book;
    }
    case 'FB2':
    case 'FBZ':
      return fb2Book(info);
    case 'PDF': {
      const { makePdf } = await import('./pdf');
      return makePdf(info);
    }
  }
}
