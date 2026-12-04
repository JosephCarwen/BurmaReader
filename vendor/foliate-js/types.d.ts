/** Типы интерфейса книги foliate-js (см. README в репозитории foliate-js). Только то, что нужно BurmaReader. */

export interface TocItem {
  id: number;
  label: string;
  href: string;
  subitems?: TocItem[] | null;
}

/** Страница PDF для фиксированной вёрстки: адрес документа и перерисовка при масштабе. */
export interface FixedPage {
  src: string;
  onZoom?: (args: { doc: Document; scale: number }) => void;
}

export interface Section {
  id: unknown;
  load(): string | FixedPage | Promise<string | FixedPage>;
  unload?(): void;
  createDocument?(): Document | Promise<Document>;
  size: number;
  linear?: string;
  cfi?: string;
  pageSpread?: string;
  /** Адрес ссылки из документа раздела → адрес в книге. */
  resolveHref?(href: string): string;
}

export interface Resolved {
  index: number;
  anchor?: (doc: Document) => Element | Range | number | null;
}

export interface Book {
  sections: Section[];
  dir?: string;
  toc?: TocItem[];
  pageList?: TocItem[];
  landmarks?: { type: string[]; href: string; label?: string }[];
  metadata?: { title?: unknown; author?: unknown; language?: string | string[] };
  rendition?: { layout?: string; spread?: string; viewport?: unknown };
  transformTarget?: EventTarget;
  resolveHref(href: string): Resolved | null | Promise<Resolved | null>;
  resolveCFI?(cfi: string): Resolved;
  isExternal?(href: string): boolean;
  splitTOCHref?(href: string): unknown;
  getTOCFragment?(doc: Document, id: unknown): Node | null;
  getCover?(): Promise<Blob | null> | null;
  destroy?(): void;
  /** BurmaReader: дождаться отрисовки начатых страниц (PDF рисует страницу после загрузки фрейма). */
  rendered?(): Promise<void>;
  /** BurmaReader: текст страницы для поиска (у PDF, где у страниц нет документа с текстом). */
  pageText?(index: number): Promise<{ strs: string[]; gaps: boolean[] }>;
  /** BurmaReader: страница фиксированной вёрстки картинкой PNG в полном разрешении (PDF, CBZ). */
  pageImage?(index: number): Promise<Blob>;
  /** BurmaReader: приставка сохраняемых позиций, если CFI зависят не только от файла (MOBI 6). */
  positionPrefix?: string;
  /** BurmaReader: глава MoonReader каждого раздела EPUB (src/reader/moon.ts). */
  moonChapters?: MoonChapter[];
}

/** Раздел EPUB для MoonReader: номер файла в spine и знаков текста до раздела (у частей большого файла). */
export interface MoonChapter {
  chapter: number;
  before: number;
}

/** Загрузчик файлов архива EPUB. */
export interface Loader {
  loadText(name: string): string | null | Promise<string | null>;
  loadBlob(name: string, type?: string): Blob | null | Promise<Blob | null>;
  getSize(name: string): number;
  sha1?: (text: string) => Promise<ArrayBuffer>;
}
