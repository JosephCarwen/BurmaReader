/** Команды и события ядра на Rust (src-tauri/src/commands.rs, state.rs). */
import { Channel, invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { BuiltinColumnKey } from './columns';

/** Слова таблицы CSV на языке интерфейса (export_csv). */
export interface CsvLabels {
  headers: string[];
  want: string;
  reading: string;
  read: string;
  yes: string;
  no: string;
}

export interface ApiError {
  code: string;
  detail: string;
}

export interface BookRow {
  id: number;
  title: string;
  authors: string;
  series: string | null;
  seriesIndex: number | null;
  rating: number;
  tags: string;
  formats: string;
  size: number;
  addedAt: number;
  publisher: string | null;
  published: string | null;
  language: string | null;
  /** Версия обложки или null. */
  cover: number | null;
  status: ReadStatus;
  /** Полки через запятую. */
  shelves: string;
  /** Свои столбцы: имя для поиска → значение (пустых нет; у длинного текста — начало). */
  custom?: Record<string, string | number>;
}

/** Позиция для keyset-пагинации (непрозрачна для интерфейса). */
export interface Cursor {
  keys: unknown[];
  id: number;
}

export interface BookPage {
  rows: BookRow[];
  next: Cursor | null;
  total: number | null;
}

export interface FormatInfo {
  format: string;
  size: number;
  fileName: string;
}

export interface BookDetails {
  id: number;
  title: string;
  authors: string[];
  series: string | null;
  seriesIndex: number | null;
  rating: number;
  tags: string[];
  formats: FormatInfo[];
  description: string | null;
  publisher: string | null;
  language: string | null;
  published: string | null;
  isbn: string | null;
  addedAt: number;
  cover: number | null;
  path: string;
  status: ReadStatus;
  /** Когда поставлен статус (секунды Unix). */
  statusAt: number | null;
  shelves: string[];
  /** Свои столбцы: имя для поиска → значение (у тегов — список). */
  custom: Record<string, string | number | string[]>;
  /** Чтение книги; null — не читали. */
  reading: BookReading | null;
}

/** Чтение книги (library/reading.rs). bytes — единицы размера разделов книги, мс — без пауз. */
export interface BookReading {
  sessions: number;
  ms: number;
  firstRead: number | null;
  lastRead: number | null;
  /** Формат, который читали последним, и доля прочитанного в нём. */
  format: string;
  percent: number;
  finished: boolean;
  /** Время чтения для скорости (перенесённые из MoonReader дни без слов не считаются). */
  formatMs: number;
  /** Время своих сессий: по нему — оставшееся время (у перенесённых нет пройденного объёма). */
  ownMs: number;
  bytes: number;
  chars: number;
  pages: number;
  bookBytes: number;
}

/** Книга из резервной копии MoonReader (library/moon.rs). */
export interface MoonBook {
  /** Имя файла на телефоне. */
  file: string;
  title: string;
  author: string | null;
  /** Книга библиотеки; null — не найдена. */
  bookId: number | null;
  libraryTitle: string | null;
  matchedBy: 'file' | 'title' | null;
  /** Формат книги, в который переносятся позиция и выделения. */
  format: string | null;
  problem: 'unsupported_format' | 'not_found' | 'stats_only' | null;
  percent: number | null;
  highlights: number;
  /** Из них с заметкой. */
  notes: number;
  bookmarks: number;
  readMs: number;
  /** Секунды Unix. */
  lastRead: number | null;
}

export interface MoonPreview {
  books: MoonBook[];
}

/** Что перенесено из MoonReader. */
export interface MoonSummary {
  books: number;
  positions: number;
  /** Позиции, которые остались прежними: в BurmaReader книгу читали позже. */
  keptPositions: number;
  highlights: number;
  bookmarks: number;
  /** Перенесённые раньше. */
  repeated: number;
  days: number;
  statuses: number;
}

/** Чтение за день (ГГГГ-ММ-ДД, местное время). */
export interface DayReading {
  day: string;
  ms: number;
}

export interface BookStat {
  id: number;
  title: string;
  authors: string[];
  ms: number;
  sessions: number;
  lastRead: number;
  percent: number | null;
  finished: boolean;
}

export interface ReadingStats {
  ms: number;
  sessions: number;
  books: number;
  textChars: number;
  textMs: number;
  pdfPages: number;
  pdfMs: number;
  finished: number;
  streak: number;
  bestStreak: number;
  days: DayReading[];
  top: BookStat[];
  moreBooks: number;
}

export type BuiltinFilterKey =
  | 'authors'
  | 'series'
  | 'tags'
  | 'publishers'
  | 'formats'
  | 'rating'
  | 'status'
  | 'shelves'
  | 'saved';
/** Категория дерева фильтров; `#имя` — свой столбец. */
export type FilterKey = BuiltinFilterKey | `#${string}`;

/** Справочник в интерфейсе: встроенный или свой столбец со значениями (`#имя`). */
export type CatalogKey = 'authors' | 'series' | 'tags' | 'publishers' | 'shelves' | `#${string}`;
/** Справочник для ядра: свой столбец — по id. */
export type CatalogCategory = 'authors' | 'series' | 'tags' | 'publishers' | 'shelves' | { custom: number };

/** Статус чтения книги (library/shelves.rs). */
export type ReadStatus = 'none' | 'want' | 'reading' | 'read';
export const READ_STATUSES: readonly ReadStatus[] = ['none', 'want', 'reading', 'read'];

/** Статусы и полки выделенных книг: сколько книг с каждым статусом и на каждой полке. */
export interface BookMarks {
  statuses: [ReadStatus, number][];
  shelves: [string, number][];
  /** Сколько книг можно преобразовать в каждый формат (CONVERT_TARGETS). */
  convert: [ConvertTarget, number][];
}

/** Форматы, в которые преобразуются книги (src-tauri/src/convert). */
export const CONVERT_TARGETS = ['EPUB', 'FB2'] as const;
export type ConvertTarget = (typeof CONVERT_TARGETS)[number];

/** Итог преобразования книг (library/convert.rs). */
export interface ConvertResult {
  format: ConvertTarget;
  converted: number;
  /** Формат у книги уже был. */
  existing: number;
  /** Не из чего преобразовать. */
  unsupported: number;
  failed: number;
  /** Первая ошибка: книга и причина. */
  error: { title: string; code: string; detail: string } | null;
}

export type ColumnKind = 'text' | 'tags' | 'enum' | 'comments' | 'int' | 'float' | 'rating' | 'date' | 'bool';

/** Свой столбец (src-tauri/src/library/custom.rs). */
export interface CustomColumn {
  id: number;
  /** Имя для поиска: #label. */
  label: string;
  /** Заголовок. */
  name: string;
  kind: ColumnKind;
  /** Допустимые значения перечисления. */
  values: string[];
}

export interface CustomColumnDef {
  label: string;
  name: string;
  kind: ColumnKind;
  values: string[];
}

/** Новое значение своего столбца: null — очистить; у тегов — список, у «да/нет» — boolean. */
export type CustomValue = string | number | boolean | string[] | null;

export interface CatalogItem {
  name: string;
  /** Ключ сортировки (у авторов). */
  sort: string | null;
  count: number;
}

/** Итог переименования значения справочника. */
export interface RenameResult {
  books: number;
  merged: boolean;
  notMoved: number;
}

export interface FilterCategoryData {
  key: FilterKey;
  items: { name: string; count: number }[];
}

export interface LibraryInfo {
  path: string;
  /** Книг в библиотеке (в текущей виртуальной библиотеке, если она выбрана). */
  total: number;
  virtualLibrary: string | null;
  error: ApiError | null;
}

/** Сохранённый поиск или виртуальная библиотека. */
export interface NamedSearch {
  name: string;
  query: string;
}

export type SearchKind = 'saved' | 'virtual';

export interface SearchesInfo {
  saved: NamedSearch[];
  virtualLibraries: NamedSearch[];
  /** Текущая виртуальная библиотека. */
  current: string | null;
}

/** Столбец сортировки для ядра: встроенный — по имени, свой — по id. */
export type SortColumnApi = BuiltinColumnKey | { custom: number };

export interface SortSpec {
  column: SortColumnApi;
  descending: boolean;
}

export interface ImportProgress {
  job: number;
  scanning: boolean;
  total: number;
  processed: number;
  added: number;
  merged: number;
  duplicates: number;
  failed: number;
}

export interface ImportErrorItem {
  path: string;
  code: string;
  detail: string;
}

export interface ImportFinished {
  job: number;
  progress: Omit<ImportProgress, 'job'>;
  errors: ImportErrorItem[];
  cancelled: boolean;
  elapsedMs: number;
  /** Книги из отслеживаемой папки. */
  watched: boolean;
}

/** Сервер для телефона (src-tauri/src/server): выключен — не запущен. */
export interface ServerSettings {
  enabled: boolean;
  port: number;
  /** Пароль HTTP Basic (имя пользователя любое). */
  auth: boolean;
  password: string;
}

export interface ServerStatus {
  settings: ServerSettings;
  /** Сервер принимает соединения. */
  running: boolean;
  /** Ошибка запуска (порт занят…). */
  error: ApiError | null;
}

/** Адрес компьютера в домашней сети. */
export interface NetworkAddress {
  address: string;
  /** Имя подключения Windows. */
  adapter: string;
  /** Сеть отмечена в Windows как общественная. */
  public: boolean;
}

/** Строки каталога и страницы для телефона (t.phone). */
export type ServerLabels = Record<string, string>;

/** Слежение за папками открытой библиотеки. */
export interface WatchSettings {
  folders: string[];
  /** Уносить добавленные файлы в Корзину. */
  deleteAdded: boolean;
}

export interface DeleteResult {
  deleted: number;
  trashFailed: number;
}

/** Изменения одной книги: отсутствующее поле не меняется, null очищает. */
export interface BookChanges {
  title?: string;
  authors?: string[];
  series?: string | null;
  seriesIndex?: number | null;
  rating?: number;
  tags?: string[];
  publisher?: string | null;
  language?: string | null;
  published?: string | null;
  isbn?: string | null;
  description?: string | null;
  status?: ReadStatus;
  /** Полки книги — ровно эти. */
  shelves?: string[];
  /** Свои столбцы: id → значение. */
  custom?: Record<number, CustomValue>;
}

/** Изменения нескольких книг. */
export interface BulkChanges {
  authors?: string[];
  series?: string | null;
  /** Пронумеровать книги в серии с этого номера (в порядке списка). */
  seriesStart?: number;
  rating?: number;
  addTags?: string[];
  removeTags?: string[];
  publisher?: string | null;
  language?: string | null;
  status?: ReadStatus;
  addShelves?: string[];
  removeShelves?: string[];
  /** Свои столбцы: id → значение для всех книг. */
  custom?: Record<number, CustomValue>;
}

/** Поле поиска и замены; свой столбец — по id. */
export type ReplaceFieldKey = 'title' | 'authors' | 'series' | 'tags' | 'publisher' | 'language' | 'description' | 'isbn';

export interface ReplaceSpec {
  field: ReplaceFieldKey | { custom: number };
  find: string;
  replace: string;
  /** Регулярное выражение (в замене — $1, ${name}). */
  regex: boolean;
  caseSensitive: boolean;
}

/** Было и станет у книги (предпросмотр замены). */
export interface ReplacePreview {
  id: number;
  title: string;
  before: string;
  after: string;
}

export interface EditResult {
  /** Сколько книг изменено. */
  changed: number;
  /** Сколько книг не удалось переименовать на диске (файлы заняты другой программой). */
  notMoved: number;
}

export type JobState = 'queued' | 'running' | 'done' | 'failed' | 'cancelled';

/** Фоновое задание (src-tauri/src/jobs.rs). */
export interface JobInfo {
  id: number;
  /** Вид задания: по нему выбирается подпись и разбирается result. */
  kind: string;
  state: JobState;
  done: number;
  total: number;
  error: ApiError | null;
  result: unknown;
}

/** Запись отчёта проверки о книге; detail — формат, путь или файл обложки. */
export interface BookIssue {
  id: number;
  title: string;
  detail: string;
}

/** Отчёт проверки библиотеки (library/check.rs). В каждом разделе не больше 1000 записей. */
export interface CheckReport {
  books: number;
  database: string[];
  missingDirs: BookIssue[];
  missingFiles: BookIssue[];
  wrongSizes: BookIssue[];
  noFormats: BookIssue[];
  missingCovers: BookIssue[];
  missingThumbs: BookIssue[];
  /** Пути от корня библиотеки через «/». */
  extraFiles: string[];
  extraDirs: string[];
  truncated: boolean;
}

export type LibraryFix = 'missingFiles' | 'wrongSizes' | 'missingCovers' | 'missingThumbs';

export interface ExportOptions {
  target: string;
  /** Путь файла без расширения: части через «/». */
  template: string;
  /** null — все форматы. */
  formats: string[] | null;
  cover: boolean;
  opf: boolean;
}

export interface ExportResult {
  books: number;
  files: number;
  failed: number;
}

export interface UiStats {
  frames: number;
  maxFrameMs: number;
  /** Когда случилась самая долгая пауза, мс от начала импорта. */
  maxFrameAtMs: number;
  longFrames: number;
  maxIpcMs: number;
  ipcCalls: number;
}

/** Словарь из папки словарей (src-tauri/src/dict). */
export interface DictionaryInfo {
  /** Путь главного файла относительно папки словарей. */
  path: string;
  name: string;
  kind: 'starDict' | 'dsl';
  /** Языки из заголовка DSL (английские названия: «English», «Russian»). */
  langFrom: string | null;
  langTo: string | null;
  entries: number;
  enabled: boolean;
  /** Словарь не прочитался. */
  error: string | null;
}

export interface DictionariesProgress {
  done: number;
  total: number;
  /** Словарь, который индексируется сейчас. */
  name: string;
}

export interface DictionariesInfo {
  folder: string | null;
  dictionaries: DictionaryInfo[];
  /** Идёт индексация. */
  progress: DictionariesProgress | null;
  /** Последняя проверка папки не удалась (not_found — папки нет). */
  error: ApiError | null;
}

/** Источник метаданных из интернета (src-tauri/src/online). */
export type OnlineSource = 'fantlab' | 'google' | 'openLibrary' | 'opds';

/** Что ищем в интернете: поля редактора книги. */
export interface OnlineQuery {
  title: string;
  authors: string[];
  isbn: string | null;
}

/** Книга, найденная в источнике. */
export interface OnlineCandidate {
  /** Номер в поиске: по нему берётся обложка. */
  key: number;
  title: string;
  authors: string[];
  series: string | null;
  seriesIndex: number | null;
  tags: string[];
  publisher: string | null;
  /** «ГГГГ-ММ-ДД», «ГГГГ-ММ» или год. */
  published: string | null;
  language: string | null;
  isbn: string | null;
  /** Простой текст, абзацы через пустую строку. */
  description: string | null;
  url: string | null;
  hasCover: boolean;
  /** Похожесть на искомую книгу: больше — ближе. */
  score: number;
}

/** Ответ источника (name — название своего каталога OPDS) или конец поиска. */
export type OnlineEvent =
  | { kind: 'found'; source: OnlineSource; name: string | null; candidates: OnlineCandidate[] }
  | { kind: 'failed'; source: OnlineSource; error: ApiError }
  | { kind: 'done' };

export interface OnlineStarted {
  id: number;
  sources: OnlineSource[];
}

/** Вид устройства (src-tauri/src/device): от него зависят папка по умолчанию и форматы. */
export type DeviceKind = 'phone' | 'kindle' | 'kobo' | 'pocketBook' | 'drive';

/** Хранилище устройства: память телефона, карта; у диска — одно, с пустым id. */
export interface DeviceStorage {
  id: string;
  name: string;
  free: number | null;
  capacity: number | null;
}

/** Подключённое устройство: телефон по MTP, читалка или флешка как диск. */
export interface Device {
  id: string;
  /** Название или метка диска (у диска может быть пустым). */
  name: string;
  /** Буква диска: «E:». */
  drive: string | null;
  kind: DeviceKind;
  /** Пусто у телефона, который не открыл память (заблокирован или не в режиме передачи файлов). */
  storages: DeviceStorage[];
  /** Куда отправлять: хранилище и папка — сохранённые или по умолчанию. */
  storage: string;
  folder: string;
}

/** Итог отправки на устройство. */
export interface SendResult {
  device: string;
  sent: number;
  /** Уже были на устройстве. */
  already: number;
  /** Нет формата, который читает устройство. */
  noFormat: number;
  failed: number;
  bytes: number;
}

/** Настройки отправки на устройство. */
export interface DeviceOptions {
  /** Вписывать в копии EPUB и FB2 метаданные и обложку из библиотеки. */
  embedMetadata: boolean;
}

export interface OnlineSettings {
  disabled: OnlineSource[];
  /** Свой каталог OPDS; пусто — нет. */
  opdsUrl: string;
}

export const api = {
  libraryInfo: () => invoke<LibraryInfo>('library_info'),
  listBooks: (
    sort: SortSpec,
    query: string,
    offset: number,
    limit: number,
    after: Cursor | null = null,
    withTotal = false,
  ) => invoke<BookPage>('list_books', { sort, query, offset, limit, after, withTotal }),
  bookIds: (sort: SortSpec, query: string, offset: number, limit: number) =>
    invoke<number[]>('book_ids', { sort, query, offset, limit }),
  bookDetails: (id: number) => invoke<BookDetails>('book_details', { id }),
  filterTree: () => invoke<FilterCategoryData[]>('filter_tree'),
  importBooks: (paths: string[]) => invoke<number>('import_books', { paths }),
  cancelImport: () => invoke<void>('cancel_import'),
  deleteBooks: (ids: number[]) => invoke<DeleteResult>('delete_books', { ids }),
  switchLibrary: (path: string) => invoke<LibraryInfo>('switch_library', { path }),
  updateBook: (id: number, changes: BookChanges) => invoke<EditResult>('update_book', { id, changes }),
  /** Ставит изменение книг в очередь фоновых заданий; возвращает номер задания (итог — EditResult). */
  updateBooks: (ids: number[], changes: BulkChanges) => invoke<number>('update_books', { ids, changes }),
  jobs: () => invoke<JobInfo[]>('jobs'),
  searches: () => invoke<SearchesInfo>('searches'),
  /** Сохраняет поиск; previous — прежнее имя при переименовании. Возвращает имя, как сохранено. */
  saveSearch: (kind: SearchKind, name: string, query: string, previous: string | null = null) =>
    invoke<string>('save_search', { kind, name, query, previous }),
  removeSearch: (kind: SearchKind, name: string) => invoke<void>('remove_search', { kind, name }),
  catalogItems: (category: CatalogCategory) => invoke<CatalogItem[]>('catalog_items', { category }),
  /** Переименование значения справочника — фоновое задание (итог — RenameResult). */
  renameCatalogItem: (category: CatalogCategory, from: string, to: string) =>
    invoke<number>('rename_catalog_item', { category, from, to }),
  /** Убрать значение из всех книг — фоновое задание (итог — число книг). */
  removeCatalogItem: (category: CatalogCategory, name: string) =>
    invoke<number>('remove_catalog_item', { category, name }),
  setAuthorSort: (name: string, sort: string) => invoke<number>('set_author_sort', { name, sort }),
  /** Новая полка; возвращает имя, как оно записано (такая уже есть — её имя). */
  createShelf: (name: string) => invoke<string>('create_shelf', { name }),
  bookMarks: (ids: number[]) => invoke<BookMarks>('book_marks', { ids }),
  customColumns: () => invoke<CustomColumn[]>('custom_columns'),
  createCustomColumn: (def: CustomColumnDef) => invoke<CustomColumn>('create_custom_column', { def }),
  updateCustomColumn: (id: number, name: string, values: string[]) =>
    invoke<CustomColumn>('update_custom_column', { id, name, values }),
  removeCustomColumn: (id: number) => invoke<void>('remove_custom_column', { id }),
  /** Было и станет у первых книг (не больше 25). */
  replacePreview: (ids: number[], spec: ReplaceSpec) => invoke<ReplacePreview[]>('replace_preview', { ids, spec }),
  /** Поиск и замена — фоновое задание (итог — EditResult). */
  replaceInBooks: (ids: number[], spec: ReplaceSpec) => invoke<number>('replace_in_books', { ids, spec }),
  /** Добавляет файл книге (такой формат уже есть — заменяет). */
  addFormat: (id: number, path: string) => invoke<FormatInfo>('add_format', { id, path }),
  /** Преобразование книг в другой формат — фоновое задание (итог — ConvertResult). */
  convertBooks: (ids: number[], format: ConvertTarget) => invoke<number>('convert_books', { ids, format }),
  /** Убирает формат; файл — в корзину. */
  removeFormat: (id: number, format: string) => invoke<void>('remove_format', { id, format }),
  /** Обложка из файлов книги; возвращает версию. */
  coverFromBook: (id: number) => invoke<number>('cover_from_book', { id }),
  /** Обрезает однотонные поля; null — полей нет. */
  trimCover: (id: number) => invoke<number | null>('trim_cover', { id }),
  /** Обложка из картинки (вставка, созданная обложка): байты идут телом запроса, не base64. */
  /** Объединяет книги others в target: форматы и недостающие данные — в неё, остальные удаляются. */
  mergeBooks: (target: number, others: number[]) =>
    invoke<{ merged: number; formats: number; trashFailed: number }>('merge_books', { target, others }),
  /** Шаблон папок книг: текущий, по умолчанию и поля. */
  folderTemplate: () => invoke<{ template: string; default: string; fields: string[] }>('folder_template'),
  /** Новый шаблон папок: книги переносятся фоновым заданием (возвращает его номер). */
  setFolderTemplate: (template: string) => invoke<number>('set_folder_template', { template }),
  /** Проверка библиотеки — фоновое задание (итог — CheckReport). */
  checkLibrary: () => invoke<number>('check_library'),
  /** Исправляет записи отчёта; возвращает, сколько исправлено. */
  fixLibrary: (what: LibraryFix, issues: BookIssue[]) => invoke<number>('fix_library', { what, issues }),
  /** Лишние файлы и папки — в корзину; возвращает, сколько не удалось. */
  trashExtra: (paths: string[]) => invoke<number>('trash_extra', { paths }),
  /** Сохранение файлов книг на диск — фоновое задание (итог — ExportResult). */
  exportBooks: (ids: number[], options: ExportOptions) => invoke<number>('export_books', { ids, options }),
  /** Таблица CSV — фоновое задание (итог — число книг). */
  exportCsv: (ids: number[], path: string, labels: CsvLabels) => invoke<number>('export_csv', { ids, path, labels }),
  /** Статистика чтения с from (секунды Unix; null — за всё время). */
  readingStats: (from: number | null) => invoke<ReadingStats>('reading_stats', { from }),
  /** Что перенесётся из резервной копии MoonReader (.mrpro). */
  moonPreview: (path: string) => invoke<MoonPreview>('moon_preview', { path }),
  /** Переносит позиции, закладки, выделения и статистику из резервной копии MoonReader. */
  moonImport: (path: string) => invoke<MoonSummary>('moon_import', { path }),
  setCoverBytes: (id: number, bytes: Uint8Array) =>
    invoke<number>('set_cover_bytes', bytes, { headers: { 'book-id': String(id) } }),
  /** Выбирает виртуальную библиотеку (null — все книги). */
  setVirtualLibrary: (name: string | null) => invoke<LibraryInfo>('set_virtual_library', { name }),
  cancelJob: (id: number) => invoke<void>('cancel_job', { id }),
  /** Ставит обложку из файла картинки; возвращает новую версию обложки. */
  setCover: (id: number, path: string) => invoke<number>('set_cover', { id, path }),
  removeCover: (id: number) => invoke<void>('remove_cover', { id }),
  reportUiStats: (stats: UiStats) => invoke<void>('report_ui_stats', { stats }),
  serverStatus: () => invoke<ServerStatus>('server_status'),
  /** Адреса компьютера в домашних сетях (подключение со шлюзом — первым). */
  serverAddresses: () => invoke<NetworkAddress[]>('server_addresses'),
  setServerSettings: (settings: ServerSettings) => invoke<ServerStatus>('set_server_settings', { settings }),
  /** Интерфейс готов: сервер запускается, если включён (строки для телефона — из интерфейса). */
  startServer: (labels: ServerLabels) => invoke<void>('start_server', { labels }),
  /** Поиск в интернете: ответ — номер поиска и источники; их результаты — в onEvent по мере ответа. */
  onlineSearch: (query: OnlineQuery, onEvent: (event: OnlineEvent) => void) => {
    const channel = new Channel<OnlineEvent>();
    channel.onmessage = onEvent;
    return invoke<OnlineStarted>('online_search', { query, channel });
  },
  /** Окно поиска закрыто: ядро забывает его результаты и обложки. */
  onlineClose: (id: number) => invoke<void>('online_close', { id }),
  /** Найденная обложка становится обложкой книги; ответ — версия обложки. */
  onlineApplyCover: (id: number, search: number, key: number) =>
    invoke<number>('online_cover_apply', { id, search, key }),
  onlineSettings: () => invoke<OnlineSettings>('online_settings'),
  /** Подключённые устройства; первый вызов включает слежение за подключением (events.onDevicesChanged). */
  devices: () => invoke<Device[]>('devices'),
  deviceFolders: (device: string, storage: string, path: string) =>
    invoke<string[]>('device_folders', { device, storage, path }),
  /** Запоминает хранилище и папку устройства; ответ — папка, как её запомнили. */
  setDeviceTarget: (device: string, storage: string, folder: string) =>
    invoke<string>('set_device_target', { device, storage, folder }),
  /** Отправка фоновым заданием (итог — SendResult). */
  sendToDevice: (ids: number[], device: string, storage: string, folder: string) =>
    invoke<number>('send_to_device', { ids, device, storage, folder }),
  deviceOptions: () => invoke<DeviceOptions>('device_options'),
  setDeviceOptions: (options: DeviceOptions) => invoke<DeviceOptions>('set_device_options', { options }),
  setOnlineSettings: (settings: OnlineSettings) => invoke<OnlineSettings>('set_online_settings', { settings }),
  watchSettings: () => invoke<WatchSettings>('watch_settings'),
  countWatchFiles: (folder: string) => invoke<number>('count_watch_files', { folder }),
  addWatchFolder: (folder: string, existing: boolean) =>
    invoke<WatchSettings>('add_watch_folder', { folder, existing }),
  removeWatchFolder: (folder: string) => invoke<WatchSettings>('remove_watch_folder', { folder }),
  setWatchDelete: (enabled: boolean) => invoke<WatchSettings>('set_watch_delete', { enabled }),
  dictionaries: () => invoke<DictionariesInfo>('dictionaries'),
  setDictionariesFolder: (path: string | null) => invoke<DictionariesInfo>('set_dictionaries_folder', { path }),
  rescanDictionaries: () => invoke<DictionariesInfo>('rescan_dictionaries'),
  setDictionaryEnabled: (path: string, enabled: boolean) =>
    invoke<DictionariesInfo>('set_dictionary_enabled', { path, enabled }),
  /** Сдвигает словарь в порядке поиска (−1 — выше). */
  moveDictionary: (path: string, delta: number) => invoke<DictionariesInfo>('move_dictionary', { path, delta }),
  /** Открывает книгу в окне читалки; без формата ядро выберет его само. */
  openReader: (id: number, format: string | null = null) =>
    invoke<void>('open_reader', { id, format, requestedAt: performance.timeOrigin + performance.now() }),
  /** Автообновление (src-tauri/src/update.rs). */
  updateStatus: () => invoke<UpdateInfo | null>('update_status'),
  checkUpdate: () => invoke<UpdateInfo | null>('check_update'),
  installUpdate: () => invoke<void>('install_update'),
  updateCheckEnabled: () => invoke<boolean>('update_check_enabled'),
  setUpdateCheck: (enabled: boolean) => invoke<void>('set_update_check', { enabled }),
};

/** Найденное обновление программы. */
export interface UpdateInfo {
  version: string;
  current: string;
  notes: string | null;
}

export interface UpdateProgress {
  received: number;
  total: number | null;
}

export const events = {
  /** Идёт индексация словарей (прогресс) или словари изменились (null). */
  onDictionariesChanged: (cb: (progress: DictionariesProgress | null) => void): Promise<UnlistenFn> =>
    listen<DictionariesProgress | null>('dictionaries-changed', (e) => cb(e.payload)),
  onLibraryChanged: (cb: () => void): Promise<UnlistenFn> => listen('library-changed', () => cb()),
  onImportProgress: (cb: (p: ImportProgress) => void): Promise<UnlistenFn> =>
    listen<ImportProgress>('import-progress', (e) => cb(e.payload)),
  onImportFinished: (cb: (f: ImportFinished) => void): Promise<UnlistenFn> =>
    listen<ImportFinished>('import-finished', (e) => cb(e.payload)),
  onJob: (cb: (job: JobInfo) => void): Promise<UnlistenFn> => listen<JobInfo>('job', (e) => cb(e.payload)),
  /** Окно читалки сохранило сессию чтения книги (null — чтение многих книг: перенос из MoonReader). */
  onReadingChanged: (cb: (bookId: number | null) => void): Promise<UnlistenFn> =>
    listen<number | null>('reading-changed', (e) => cb(e.payload)),
  /** Подключили или отключили устройство (слежение — после первого api.devices()). */
  onDevicesChanged: (cb: () => void): Promise<UnlistenFn> => listen('devices-changed', () => cb()),
  onUpdateAvailable: (cb: (info: UpdateInfo) => void): Promise<UnlistenFn> =>
    listen<UpdateInfo>('update-available', (e) => cb(e.payload)),
  onUpdateProgress: (cb: (p: UpdateProgress) => void): Promise<UnlistenFn> =>
    listen<UpdateProgress>('update-progress', (e) => cb(e.payload)),
  /** Книга из Проводника не открылась (src-tauri/src/open_with.rs): имя файла и ошибка ядра. */
  onOpenFailed: (cb: (file: string, error: ApiError) => void): Promise<UnlistenFn> =>
    listen<ApiError & { file: string }>('open-failed', (e) => cb(e.payload.file, e.payload)),
};

const coverBase = navigator.userAgent.includes('Windows') ? 'http://cover.localhost' : 'cover://localhost';

/** Обложка книги, найденной в интернете: её скачивает ядро. */
export function onlineCoverUrl(search: number, key: number): string {
  return `${coverBase}/online/${search}/${key}`;
}

/** URL миниатюры обложки; версия в URL позволяет кэшировать картинку бессрочно. */
export function coverUrl(id: number, version: number): string {
  return `${coverBase}/${id}?v=${version}`;
}

export function isApiError(value: unknown): value is ApiError {
  return typeof value === 'object' && value !== null && 'code' in value && 'detail' in value;
}
