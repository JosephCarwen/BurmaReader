/** Команды ядра для читалки (src-tauri/src/reader.rs) и адреса файлов книги (book_files.rs). */
import { invoke } from '@tauri-apps/api/core';
import type { HighlightColor, HighlightStyle } from './highlights';
import type { FoundPlace } from './imported';

export type BookFormat = 'EPUB' | 'FB2' | 'FBZ' | 'PDF' | 'MOBI' | 'AZW3' | 'AZW' | 'PRC' | 'CBZ';

export interface ReadingProgress {
  /** CFI начала страницы (у PDF — CFI страницы). */
  position: string;
  /** Доля прочитанного, 0–1. */
  percent: number;
  /** То же место в координатах MoonReader (src/reader/moon.ts); null — не считаются. */
  moon?: string | null;
}

export interface Bookmark {
  id: number;
  position: string;
  percent: number;
  label: string | null;
  excerpt: string | null;
  createdAt: number;
}

export interface NewBookmark {
  position: string;
  percent: number;
  label: string | null;
  excerpt: string | null;
}

/** Выделенный в книге текст с заметкой (library/reading.rs). */
export interface Highlight {
  id: number;
  /** CFI диапазона (с приставкой версии разметки, как позиция чтения). */
  position: string;
  /** Начало выделения в книге, 0–1. */
  percent: number;
  /** Имя цвета и вида (незнакомые, от новой версии программы, рисуются как жёлтая заливка). */
  color: string;
  style: string;
  /** Выделенный текст; абзацы — через перевод строки. */
  text: string;
  note: string | null;
  chapter: string | null;
  createdAt: number;
  updatedAt: number;
}

export interface NewHighlight {
  position: string;
  percent: number;
  color: HighlightColor;
  style: HighlightStyle;
  text: string;
  note: string | null;
  chapter: string | null;
}

/** Изменения выделения: нет поля — не менять; пустая заметка удаляет заметку. */
export interface HighlightChanges {
  color?: HighlightColor;
  style?: HighlightStyle;
  note?: string;
}

export interface ArchiveEntry {
  name: string;
  size: number;
}

export interface Fb2TocEntry {
  label: string;
  /** «номер раздела» или «номер раздела#data-foliate-id». */
  href: string;
  subitems: Fb2TocEntry[];
}

/** Большой файл XHTML книги EPUB, который читалка берёт частями (src-tauri/src/formats/xhtml_split.rs). */
export interface SplitEntry {
  /** Путь файла в архиве. */
  name: string;
  /** Шаги CFI от корня документа до элемента, чьи дети поделены на части. */
  container: number[];
  /** Части: шаг CFI первого ребёнка контейнера, размер в байтах и знаков текста (src/reader/moon.ts). */
  pieces: { start: number; size: number; text: number }[];
}

/** Книга FB2, переведённая ядром в XHTML (src-tauri/src/formats/fb2_html.rs). */
export interface Fb2Manifest {
  /** Версия разметки: позиции чтения FB2 сохраняются вместе с ней. */
  version: number;
  language: string | null;
  sections: { size: number; linear: boolean }[];
  toc: Fb2TocEntry[];
  /** id элемента → номер раздела (ссылки на сноски). */
  ids: Record<string, number>;
}

export interface ReaderBook {
  library: string;
  id: number;
  title: string;
  authors: string[];
  format: BookFormat;
  /** Размер файла в байтах. */
  size: number;
  /** Файлы архива EPUB, у CBZ — страницы по порядку. */
  entries: ArchiveEntry[];
  splits: SplitEntry[];
  fb2: Fb2Manifest | null;
  progress: ReadingProgress | null;
  bookmarks: Bookmark[];
  highlights: Highlight[];
  speed: ReadingSpeed;
}

/**
 * Скорость чтения (library/reading.rs): эта книга в этом формате и книги того же вида (текст или PDF)
 * за год. bytes — единицы размера разделов книги (как у foliate-js), мс — время чтения без пауз.
 */
export interface ReadingSpeed {
  bookBytes: number;
  bookChars: number;
  bookPages: number;
  bookMs: number;
  allChars: number;
  allPages: number;
  allMs: number;
}

/** Сессия чтения для ядра; время — мс от эпохи, все числа целые. */
export interface SessionData {
  /** Номер уже сохранённой сессии; null — новая. */
  id: number | null;
  startedAt: number;
  endedAt: number;
  activeMs: number;
  startPercent: number;
  endPercent: number;
  bytes: number;
  chars: number;
  pages: number;
  bookBytes: number;
}

/** Статус чтения книги (library/shelves.rs). */
export type ReadStatus = 'none' | 'want' | 'reading' | 'read';

/** Статус чтения сменился сам после сохранения сессии. */
export interface StatusChange {
  from: ReadStatus;
  to: ReadStatus;
}

/** Сохранённая сессия: номер и смена статуса книги, если была. */
export interface SavedSession {
  id: number;
  status: StatusChange | null;
}

/** Какую книгу открыть: из адреса окна (reader.html?library=…&id=…&format=…). */
export interface BookRef {
  library: string;
  id: number;
  format: BookFormat;
}

/** Цвета окна под тему читалки. */
export interface ReaderLook {
  dark: boolean;
  background: [number, number, number];
}

const bookOrigin = navigator.userAgent.includes('Windows') ? 'http://book.localhost' : 'book://localhost';

/** Адрес файла книги; с entry — файла внутри архива EPUB. */
export function bookUrl(ref: BookRef, entry?: string): string {
  const base = `${bookOrigin}/${encodeURIComponent(ref.library)}/${ref.id}/${ref.format}`;
  return entry === undefined ? base : `${base}/${entry.split('/').map(encodeURIComponent).join('/')}`;
}

/** Статья словаря (src-tauri/src/dict). HTML — из чужого файла: показывать только через sanitize(). */
export interface DictArticle {
  /** Путь словаря в папке словарей. */
  dict: string;
  dictName: string;
  headword: string;
  html: string;
}

export interface Lookup {
  /** Что искали (без знаков по краям). */
  query: string;
  articles: DictArticle[];
  /** Ничего не нашлось — похожие слова словарей. */
  suggestions: string[];
  /** Не нашлась фраза — её слова по отдельности. */
  words: string[];
  /** Включённых словарей. */
  dictionaries: number;
  /** Идёт индексация словарей. */
  indexing: boolean;
}

export const readerApi = {
  book: (ref: BookRef) => invoke<ReaderBook>('reader_book', { ...ref }),
  ready: (look: ReaderLook) => invoke<number>('reader_ready', { look }),
  setLook: (look: ReaderLook) => invoke<void>('set_reader_look', { look }),
  saveProgress: (ref: BookRef, progress: ReadingProgress) =>
    invoke<void>('save_reading_progress', { ...ref, ...progress }),
  addBookmark: (ref: BookRef, bookmark: NewBookmark) => invoke<Bookmark>('add_bookmark', { ...ref, bookmark }),
  removeBookmark: (library: string, bookmark: number) => invoke<void>('remove_bookmark', { library, bookmark }),
  addHighlight: (ref: BookRef, highlight: NewHighlight) => invoke<Highlight>('add_highlight', { ...ref, highlight }),
  updateHighlight: (library: string, highlight: number, changes: HighlightChanges) =>
    invoke<Highlight>('update_highlight', { library, highlight, changes }),
  removeHighlight: (library: string, highlight: number) => invoke<void>('remove_highlight', { library, highlight }),
  /** Записывает места выделений и закладок из MoonReader, найденные по тексту; сколько записано. */
  resolveImported: (ref: BookRef, places: FoundPlace[]) =>
    invoke<number>('resolve_imported', { library: ref.library, id: ref.id, places }),
  /** Сохраняет текст в файл .md, выбранный в окне сохранения; путь или null (сохранение отменили). */
  exportHighlights: (fileName: string, text: string) => invoke<string | null>('export_highlights', { fileName, text }),
  /** Окно сохранения картинки PNG; false — сохранение отменили (выбранный файл ядро помнит для saveImage). */
  chooseImagePath: (fileName: string) => invoke<boolean>('choose_image_path', { fileName }),
  /** Записывает PNG в файл, выбранный в chooseImagePath; путь файла. */
  saveImage: (png: Uint8Array) => invoke<string>('save_image', png),
  saveSession: (ref: BookRef, session: SessionData) => invoke<SavedSession>('save_reading_session', { ...ref, session }),
  setStatus: (ref: BookRef, status: ReadStatus) =>
    invoke<void>('set_reading_status', { library: ref.library, id: ref.id, status }),
  /** Семейства шрифтов Windows по алфавиту. */
  systemFonts: () => invoke<string[]>('system_fonts'),
  /** Перевод слова во включённых словарях (с начальными формами). */
  lookupWord: (query: string) => invoke<Lookup>('lookup_word', { query }),
};
