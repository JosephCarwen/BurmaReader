/**
 * PDF для фиксированной вёрстки foliate-js на pdf.js.
 *
 * По мотивам pdf.js из foliate-js (MIT). Отличия: файл читается кусками через Range
 * (большой PDF не грузится в память целиком), pdf.js подключается только для PDF
 * (лежит отдельно, в /pdfjs/), страница перерисовывается при изменении масштаба
 * без наложения старых слоёв.
 */
import type * as PdfJs from 'pdfjs-dist';
import type { PDFDocumentProxy, PDFPageProxy, RenderTask } from 'pdfjs-dist';
import type { Book, FixedPage, TocItem } from '../../vendor/foliate-js/types';
import { bookUrl, type BookRef, type ReaderBook } from './api';
import { PDF_PAGE_SIZE } from './progress';
import { TEXT_LAYER_EVENT } from './search';

type PdfLib = typeof PdfJs;

/** Файлы pdf.js копирует в /pdfjs/ плагин из vite.config.ts. */
const PDFJS_BASE = new URL('/pdfjs/', location.href).href;
/** Файл меньше этого грузится целиком одним запросом: так быстрее, чем по кускам. */
const WHOLE_FILE_LIMIT = 4 << 20;
/** Кусок для запросов Range: крупнее стандартных 64 КБ — меньше обращений к ядру. */
const RANGE_CHUNK = 256 << 10;

let pdfjsPromise: Promise<PdfLib> | null = null;
/** Воркер pdf.js запускается сразу при загрузке библиотеки: его запуск — самая долгая часть открытия. */
let worker: InstanceType<PdfLib['PDFWorker']> | null = null;

/** Загружает pdf.js (и запускает его воркер) — можно вызвать заранее, пока грузится остальное. */
export function loadPdfJs(): Promise<PdfLib> {
  pdfjsPromise ??= import(/* @vite-ignore */ `${PDFJS_BASE}pdf.min.mjs`).then((lib: PdfLib) => {
    lib.GlobalWorkerOptions.workerSrc = `${PDFJS_BASE}pdf.worker.min.mjs`;
    performance.mark('pdf:module');
    worker = new lib.PDFWorker();
    void worker.promise.then(() => performance.mark('pdf:worker'));
    return lib;
  });
  return pdfjsPromise;
}

async function fetchRange(url: string, begin: number, end: number): Promise<ArrayBuffer> {
  const res = await fetch(url, { headers: { Range: `bytes=${begin}-${end - 1}` } });
  if (!res.ok) throw new Error(`${res.status} ${url}`);
  return res.arrayBuffer();
}

/** Первый кусок файла и размер файла (из Content-Range): размер заранее не нужен. */
async function fetchHead(url: string): Promise<{ data: Uint8Array; total: number }> {
  const res = await fetch(url, { headers: { Range: `bytes=0-${RANGE_CHUNK - 1}` } });
  if (!res.ok) throw new Error(`${res.status} ${url}`);
  const data = new Uint8Array(await res.arrayBuffer());
  const total = Number(res.headers.get('Content-Range')?.split('/')[1]);
  return { data, total: Number.isSafeInteger(total) && total >= data.byteLength ? total : data.byteLength };
}

async function openDocument(lib: PdfLib, ref: BookRef): Promise<PDFDocumentProxy> {
  const url = bookUrl(ref);
  const common = {
    worker: worker ?? undefined,
    cMapUrl: `${PDFJS_BASE}cmaps/`,
    standardFontDataUrl: `${PDFJS_BASE}standard_fonts/`,
    wasmUrl: `${PDFJS_BASE}wasm/`,
    iccUrl: `${PDFJS_BASE}iccs/`,
    isEvalSupported: false,
  };
  const head = await fetchHead(url);
  if (head.total <= WHOLE_FILE_LIMIT) {
    // Небольшой файл — целиком: первый кусок и остаток.
    let data = head.data;
    if (data.byteLength < head.total) {
      data = new Uint8Array(head.total);
      data.set(head.data);
      data.set(new Uint8Array(await fetchRange(url, head.data.byteLength, head.total)), head.data.byteLength);
    }
    return lib.getDocument({ ...common, data }).promise;
  }
  const transport = new lib.PDFDataRangeTransport(head.total, head.data);
  transport.requestDataRange = (begin: number, end: number) => {
    fetchRange(url, begin, end)
      .then((chunk) => transport.onDataRange(begin, new Uint8Array(chunk)))
      .catch((err) => console.error('pdf range', err));
  };
  return lib.getDocument({
    ...common,
    range: transport,
    rangeChunkSize: RANGE_CHUNK,
    // Без этого pdf.js в фоне дочитывает весь файл в память.
    disableAutoFetch: true,
    disableStream: true,
  }).promise;
}

// Слои текста и ссылок — по web/pdf_viewer.css из pdfjs-dist (Apache-2.0), только нужное.
const PAGE_CSS = `
:root {
  --user-unit: 1;
  --total-scale-factor: calc(var(--scale-factor) * var(--user-unit));
  --scale-round-x: 1px;
  --scale-round-y: 1px;
}
html, body { margin: 0; padding: 0; }
::highlight(burma-search) { background-color: rgb(255 150 50 / 0.35); }
::highlight(burma-search-current) { background-color: rgb(255 150 50 / 0.75); }
::highlight(burma-tts) { background-color: rgb(90 150 255 / 0.35); }
.textLayer {
  position: absolute; inset: 0; overflow: clip; opacity: 1; z-index: 0;
  text-align: initial; line-height: 1; letter-spacing: normal; word-spacing: normal;
  text-size-adjust: none; forced-color-adjust: none; transform-origin: 0 0; caret-color: CanvasText;
  --min-font-size: 1;
  --text-scale-factor: calc(var(--total-scale-factor) * var(--min-font-size));
  --min-font-size-inv: calc(1 / var(--min-font-size));
}
.textLayer :is(span, br) {
  color: transparent; position: absolute; white-space: pre; cursor: text;
  transform-origin: 0% 0%; user-select: text;
}
.textLayer > :not(.markedContent), .textLayer .markedContent span:not(.markedContent) {
  z-index: 1;
  --font-height: 0;
  font-size: calc(var(--text-scale-factor) * var(--font-height));
  --scale-x: 1;
  --rotate: 0deg;
  transform: rotate(var(--rotate)) scaleX(var(--scale-x)) scale(var(--min-font-size-inv));
}
.textLayer .markedContent { display: contents; }
.textLayer span[role="img"] { user-select: none; cursor: default; }
.textLayer ::selection { background: color-mix(in srgb, AccentColor, transparent 50%); color: transparent; }
.textLayer br::selection { background: transparent; }
.textLayer .endOfContent {
  display: block; position: absolute; inset: 100% 0 0; z-index: 0; cursor: default; user-select: none;
}
.textLayer.selecting .endOfContent { top: 0; }
.annotationLayer { position: absolute; top: 0; left: 0; pointer-events: none; transform-origin: 0 0; }
.annotationLayer section {
  position: absolute; text-align: initial; pointer-events: auto; box-sizing: border-box;
  transform-origin: 0 0; user-select: none;
}
.annotationLayer :is(.linkAnnotation, .buttonWidgetAnnotation.pushButton) > a {
  position: absolute; font-size: 1em; top: 0; left: 0; width: 100%; height: 100%;
}
.annotationLayer .linkAnnotation > a:hover { background: rgb(255 255 0 / 0.2); }
`;

/** Ссылки внутри PDF: адрес — JSON назначения, по нему book.resolveHref найдёт страницу. */
const linkService = {
  externalLinkTarget: 0,
  externalLinkRel: 'noopener noreferrer nofollow',
  externalLinkEnabled: true,
  isInPresentationMode: false,
  goToDestination: () => {},
  goToPage: () => {},
  getDestinationHash: (dest: unknown) => JSON.stringify(dest),
  getAnchorUrl: (hash: string) => hash,
  addLinkAttributes: (link: HTMLAnchorElement, url: string) => {
    link.href = url;
  },
  executeNamedAction: () => {},
  executeSetOCGState: () => {},
};

interface PageState {
  /** Номер перерисовки: устаревшая перерисовка (масштаб уже другой) прекращается. */
  version: number;
  task: RenderTask | null;
}

async function renderPage(lib: PdfLib, page: PDFPageProxy, doc: Document, zoom: number, state: PageState) {
  const version = ++state.version;
  state.task?.cancel();
  const dpr = devicePixelRatio;
  const scale = zoom * dpr;
  const root = doc.documentElement;
  root.style.transform = `scale(${1 / dpr})`;
  root.style.transformOrigin = 'top left';
  root.style.setProperty('--scale-factor', String(scale));
  const viewport = page.getViewport({ scale });

  // Canvas создаётся в документе окна: там загружены шрифты pdf.js.
  const canvas = document.createElement('canvas');
  canvas.width = Math.floor(viewport.width);
  canvas.height = Math.floor(viewport.height);
  const task = page.render({ canvas, viewport });
  state.task = task;
  try {
    await task.promise;
  } catch (err) {
    if (err instanceof lib.RenderingCancelledException) return;
    throw err;
  }
  if (version !== state.version) return;
  doc.querySelector('#canvas')?.replaceChildren(doc.adoptNode(canvas));

  const text = doc.querySelector<HTMLDivElement>('.textLayer');
  if (text) {
    text.replaceChildren();
    await new lib.TextLayer({ textContentSource: page.streamTextContent(), container: text, viewport }).render();
    if (version !== state.version) return;
    const end = doc.createElement('div');
    end.className = 'endOfContent';
    text.append(end);
    text.onpointerdown = () => text.classList.add('selecting');
    text.onpointerup = () => text.classList.remove('selecting');
    doc.dispatchEvent(new Event(TEXT_LAYER_EVENT));
  }
  // pdf.js прячет так служебные canvas, которые TextLayer добавляет в документ окна.
  for (const hidden of document.querySelectorAll<HTMLCanvasElement>('.hiddenCanvasElement')) {
    hidden.style.display = 'none';
  }

  const links = doc.querySelector<HTMLDivElement>('.annotationLayer');
  if (links) {
    links.replaceChildren();
    const annotations = await page.getAnnotations();
    if (version !== state.version || annotations.length === 0) return;
    const layer = new lib.AnnotationLayer({
      div: links,
      page,
      viewport: viewport.clone({ dontFlip: true }),
      linkService,
      accessibilityManager: null,
      annotationCanvasMap: null,
      annotationEditorUIManager: null,
      structTreeLayer: null,
      commentManager: null,
      annotationStorage: null,
    });
    await layer.render({
      annotations,
      viewport: viewport.clone({ dontFlip: true }),
      div: links,
      page,
      linkService: linkService as never,
      renderForms: false,
    });
  }
}

function pageDocument(page: PDFPageProxy): string {
  const { width, height } = page.getViewport({ scale: 1 });
  const html = `<!DOCTYPE html><html><head><meta charset="utf-8">
<meta name="viewport" content="width=${width}, height=${height}">
<style>${PAGE_CSS}</style></head>
<body><div id="canvas"></div><div class="textLayer"></div><div class="annotationLayer"></div></body></html>`;
  return URL.createObjectURL(new Blob([html], { type: 'text/html' }));
}

interface Outline {
  title: string;
  dest: unknown;
  items: Outline[];
}

let early: { url: string; doc: Promise<PDFDocumentProxy> } | null = null;

/** Начинает открывать PDF сразу при запуске окна, не дожидаясь сведений о книге из ядра. */
export function preloadPdf(ref: BookRef): void {
  const doc = loadPdfJs().then((lib) => openDocument(lib, ref));
  doc.catch(() => {});
  early = { url: bookUrl(ref), doc };
}

export async function makePdf(info: ReaderBook): Promise<Book> {
  const lib = await loadPdfJs();
  performance.mark('pdf:lib');
  const preloaded = early?.url === bookUrl(info) ? early.doc : null;
  early = null;
  const pdf = await (preloaded ?? openDocument(lib, info));
  performance.mark('pdf:document');

  /** Номер страницы (с 0) по назначению: массив, имя назначения или номер. */
  const pageOf = async (dest: unknown): Promise<number> => {
    const explicit = typeof dest === 'string' ? await pdf.getDestination(dest) : dest;
    if (typeof explicit === 'number') return explicit;
    if (!Array.isArray(explicit)) return 0;
    const target = explicit[0] as unknown;
    return typeof target === 'number' ? target : pdf.getPageIndex(target as never);
  };
  // Страницы пунктов оглавления находятся сразу и параллельно: иначе foliate-js
  // при открытии ждал бы их по одной.
  const convert = async (item: Outline): Promise<TocItem> => ({
    id: 0,
    label: item.title,
    href: String(await pageOf(item.dest).catch(() => 0)),
    subitems: item.items.length ? await Promise.all(item.items.map(convert)) : null,
  });
  const outline = ((await pdf.getOutline()) ?? []) as Outline[];
  const toc = await Promise.all(outline.map(convert));
  performance.mark('pdf:toc');

  const urls = new Map<number, string>();
  const pages = new Map<number, Promise<PDFPageProxy>>();
  /** Страницы, которые сейчас рисуются: окно показывается, когда первая страница готова. */
  const drawing = new Set<Promise<void>>();
  const getPage = (index: number) => {
    let page = pages.get(index);
    if (!page) {
      page = pdf.getPage(index + 1);
      pages.set(index, page);
    }
    return page;
  };
  /** Адрес из оглавления — номер страницы, из ссылки на странице — JSON назначения. */
  const pageIndex = (href: string): Promise<number> => pageOf(JSON.parse(href));

  return {
    // По одной странице: развороты в окне обычной ширины мелкие и обрезаются.
    rendition: { layout: 'pre-paginated', spread: 'none' },
    metadata: { title: info.title },
    toc,
    sections: Array.from({ length: pdf.numPages }, (_, index) => ({
      id: index,
      size: PDF_PAGE_SIZE,
      load: async (): Promise<FixedPage> => {
        const page = await getPage(index);
        let src = urls.get(index);
        if (!src) {
          src = pageDocument(page);
          urls.set(index, src);
        }
        const state: PageState = { version: 0, task: null };
        return {
          src,
          onZoom: ({ doc, scale }) => {
            const done = renderPage(lib, page, doc, scale, state).catch((err) => console.error('pdf page', err));
            drawing.add(done);
            void done.finally(() => drawing.delete(done));
          },
        };
      },
    })),
    isExternal: (href) => /^\w+:/i.test(href),
    resolveHref: async (href) => ({ index: await pageIndex(href) }),
    splitTOCHref: (href: string) => [Number(href), null],
    getTOCFragment: (doc) => doc.documentElement,
    // Строки слоя текста pdf.js по порядку; после строки с hasEOL — перенос (в слое текста — <br>).
    pageText: async (index) => {
      const content = await (await getPage(index)).getTextContent();
      const strs: string[] = [];
      const gaps: boolean[] = [];
      let gap = false;
      for (const item of content.items) {
        if (!('str' in item)) continue;
        if (item.str) {
          strs.push(item.str);
          gaps.push(gap);
          gap = false;
        }
        if (item.hasEOL) gap = true;
      }
      return { strs, gaps };
    },
    rendered: async () => {
      await Promise.all(drawing);
    },
    destroy: () => {
      for (const url of urls.values()) URL.revokeObjectURL(url);
      void pdf.loadingTask.destroy();
    },
  };
}
