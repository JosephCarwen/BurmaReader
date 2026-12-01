/**
 * Все строки интерфейса BurmaReader.
 *
 * Чтобы добавить язык, создайте рядом файл с тем же набором ключей
 * (объект типа Strings) и подключите его в ./index.ts.
 */
import { formatNumber, pluralize } from './format';

const locale = 'ru';
const num = (n: number) => formatNumber(locale, n);
const books = (n: number) => pluralize(locale, n, { one: 'книга', few: 'книги', many: 'книг', other: 'книги' });
/** «у 1 книги», «у 3 книг». */
const booksGenitive = (n: number) => pluralize(locale, n, { one: 'книги', few: 'книг', many: 'книг', other: 'книги' });
const percentFormat = new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 0 });

export const ru = {
  locale,
  appName: 'BurmaReader',

  toolbar: {
    label: 'Основные действия',
    add: 'Добавить',
    addHint: 'Добавить книги в библиотеку',
    addMenu: 'Другие способы добавления',
    addFiles: 'Добавить файлы…',
    addFolder: 'Добавить папку с книгами…',
    edit: 'Изменить метаданные',
    editHint: 'Изменить метаданные выбранных книг',
    read: 'Читать',
    readHint: 'Открыть выбранную книгу в читалке',
    remove: 'Удалить',
    removeHint: 'Удалить выбранные книги из библиотеки',
    settings: 'Настройки',
    settingsHint: 'Настройки программы',
  },

  search: {
    label: 'Поиск по библиотеке',
    placeholder: 'Поиск по названию и автору или запрос вида author:Толстой tag:классика',
    clear: 'Очистить поиск',
    hintsTitle: 'Синтаксис поиска',
    hints: [
      { prefix: 'author:', description: 'автор, часть имени', example: 'author:чехов' },
      { prefix: 'series:', description: 'серия', example: 'series:"хроники маяка"' },
      { prefix: 'tag:', description: 'тег', example: 'tag:фантастика' },
      { prefix: 'title:', description: 'только в названии', example: 'title:война' },
      { prefix: 'format:', description: 'формат файла', example: 'format:epub' },
      { prefix: 'rating:', description: 'оценка', example: 'rating:>=4' },
      { prefix: 'search:', description: 'сохранённый поиск', example: 'search:"любимое"' },
    ],
    quotesHint:
      'Точно: author:"=Лев Толстой". Исключить: -tag:фантастика или not. Любое из: tag:фэнтези or tag:сказки, скобки группируют. Можно по-русски: автор:, тег:, серия:',
    save: 'Сохранить поиск…',
    keysHint: '↑↓ — выбрать, Tab — вставить, Enter — искать, Esc — закрыть',
    failed: 'Не удалось выполнить поиск',
  },

  filters: {
    title: 'Фильтры',
    find: 'Найти в фильтрах',
    findClear: 'Очистить',
    clickHint: 'Щелчок — показать эти книги, Ctrl+щелчок — добавить к поиску, Shift+щелчок — исключить',
    authors: 'Авторы',
    series: 'Серии',
    tags: 'Теги',
    formats: 'Форматы',
    rating: 'Рейтинг',
    saved: 'Сохранённые поиски',
    publishers: 'Издатели',
    noRating: 'Без оценки',
  },

  catalog: {
    manage: 'Управлять…',
    rename: 'Переименовать…',
    sortKey: 'Ключ сортировки…',
    remove: 'Убрать из всех книг…',
    find: 'Найти',
    name: 'Название',
    sort: 'Ключ сортировки',
    books: 'Книг',
    selectHint: 'Выберите значение в списке',
    empty: 'Ничего не найдено',
    apply: 'Переименовать',
    applySort: 'Изменить ключ',
    removeButton: 'Убрать из всех книг',
    authorsHint: 'Переименование автора переносит папки его книг. Если такое имя уже есть, значения объединяются.',
    hint: 'Если такое имя уже есть, значения объединяются.',
    mergeTitle: 'Объединение',
    mergeConfirm: (from: string, to: string) => `«${to}» уже есть. Объединить с ним «${from}»?`,
    removeTitle: 'Убрать из всех книг',
    removeConfirm: (name: string, n: number) => `Убрать «${name}» у ${num(n)} ${booksGenitive(n)}? Сами книги останутся.`,
    renamed: (n: number, merged: boolean) =>
      merged ? `Объединено, затронуто: ${num(n)} ${books(n)}` : `Переименовано у ${num(n)} ${booksGenitive(n)}`,
    removed: (n: number) => `Убрано у ${num(n)} ${booksGenitive(n)}`,
    sortSaved: 'Ключ сортировки сохранён',
    close: 'Закрыть',
  },

  savedSearch: {
    edit: 'Изменить…',
    remove: 'Удалить…',
    removeTitle: 'Сохранённый поиск',
    removeConfirm: (name: string) => `Удалить сохранённый поиск «${name}»?`,
  },

  virtualLibrary: {
    title: 'Виртуальная библиотека',
    hint: 'Виртуальная библиотека: показывать только книги, подходящие под сохранённый поиск',
    all: 'Все книги',
    createFromSearch: 'Создать из текущего поиска…',
    create: 'Создать…',
    edit: (name: string) => `Изменить «${name}»…`,
    remove: (name: string) => `Удалить «${name}»…`,
    removeConfirm: (name: string) => `Удалить виртуальную библиотеку «${name}»?\n\nКниги останутся в библиотеке.`,
    status: (name: string) => `Виртуальная библиотека: ${name}`,
  },

  searchDialog: {
    savedTitle: 'Сохранённый поиск',
    virtualTitle: 'Виртуальная библиотека',
    name: 'Название',
    query: 'Поиск',
    queryHint: 'Как в строке поиска: author:, tag:, or, not, скобки, search:имя',
    invalidName: 'Укажите название',
    invalidQuery: 'Укажите поиск',
    save: 'Сохранить',
    cancel: 'Отмена',
    close: 'Закрыть',
  },

  columns: {
    title: 'Название',
    authors: 'Авторы',
    series: 'Серия',
    rating: 'Рейтинг',
    tags: 'Теги',
    formats: 'Форматы',
    size: 'Размер',
    added: 'Добавлена',
    publisher: 'Издатель',
    published: 'Издана',
    language: 'Язык',
  },

  table: {
    label: 'Список книг',
    empty: 'В библиотеке пока нет книг. Нажмите «Добавить» или перетащите файлы и папки в окно.',
    nothingFound: 'Ничего не найдено',
    resetSearch: 'Сбросить поиск',
    columnsMenu: 'Столбцы',
    resetColumns: 'Сбросить столбцы',
    headerHint: 'Щелчок — сортировка, перетаскивание — порядок, правая кнопка — выбор столбцов',
  },

  library: {
    unavailable: 'Не удалось открыть библиотеку',
    choose: 'Выбрать другую папку…',
  },

  import: {
    filterName: 'Книги (EPUB, FB2, FB2.ZIP, PDF)',
    scanning: 'Поиск книг…',
    progress: (done: number, total: number) => `Импорт: ${num(done)} из ${num(total)}`,
    cancel: 'Остановить импорт',
    added: (n: number) => `Добавлено ${num(n)} ${books(n)}`,
    merged: (n: number) => `новых форматов: ${num(n)}`,
    duplicates: (n: number) => `уже были в библиотеке: ${num(n)}`,
    failed: (n: number) => `ошибок: ${num(n)}`,
    nothing: 'Книг для импорта не найдено',
    cancelled: 'Импорт остановлен',
    errorsButton: (n: number) => `Ошибки импорта: ${num(n)}`,
    reportTitle: 'Не удалось импортировать',
    reportClose: 'Закрыть',
    dropHint: 'Отпустите, чтобы добавить книги',
    dropFormats: 'EPUB, FB2, FB2.ZIP и PDF — файлы и папки',
  },

  jobs: {
    titles: {
      bulkEdit: 'Изменение книг',
      catalogRename: 'Переименование',
      catalogRemove: 'Удаление из книг',
      other: 'Задание',
    } as Record<string, string>,
    progress: (title: string, done: number, total: number) =>
      total > 0 ? `${title}: ${num(done)} из ${num(total)}` : `${title}…`,
    queued: (n: number) => `ещё ${num(n)} в очереди`,
    cancel: 'Остановить',
    done: (title: string) => `${title}: готово`,
    cancelled: (title: string) => `${title}: остановлено`,
    failed: (title: string, error: string) => `${title}: ${error}`,
  },

  remove: {
    title: 'Удаление книг',
    confirm: (n: number) => `Удалить ${num(n)} ${books(n)} из библиотеки?\n\nФайлы будут перемещены в Корзину.`,
    ok: 'Удалить',
    cancel: 'Отмена',
    done: (n: number) => `Удалено: ${num(n)} ${books(n)}`,
    trashFailed: (n: number) => `Не удалось переместить в Корзину папок: ${num(n)}. Они остались в папке библиотеки.`,
  },

  grid: {
    label: 'Обложки книг',
  },

  details: {
    label: 'Подробности о книге',
    empty: 'Выберите книгу, чтобы увидеть подробности',
    read: 'Читать',
    series: 'Серия',
    tags: 'Теги',
    formats: 'Форматы',
    rating: 'Рейтинг',
    size: 'Размер',
    added: 'Добавлена',
    published: 'Издана',
    publisher: 'Издатель',
    language: 'Язык',
    isbn: 'ISBN',
    description: 'Описание',
    alsoSelected: (n: number) => `И ещё ${num(n)} ${books(n)} в выделении`,
    readFormat: (format: string, file: string) => `Читать в формате ${format}\n${file}`,
  },

  status: {
    total: (n: number) => `Всего: ${num(n)} ${books(n)}`,
    found: (n: number, total: number) => `Найдено: ${num(n)} из ${num(total)}`,
    selected: (n: number) => `Выбрано: ${num(n)}`,
    toggleFilters: 'Показать или скрыть фильтры',
    toggleDetails: 'Показать или скрыть подробности',
    viewTable: 'Таблица',
    viewTableHint: 'Показать книги таблицей',
    viewGrid: 'Сетка',
    viewGridHint: 'Показать сетку обложек',
    view: 'Вид списка книг',
    themeToLight: 'Светлая тема',
    themeToDark: 'Тёмная тема',
  },

  layout: {
    resizeFilters: 'Ширина панели фильтров',
    resizeDetails: 'Ширина панели подробностей',
  },

  settings: {
    title: 'Настройки',
    theme: 'Тема',
    themeLight: 'Светлая',
    themeDark: 'Тёмная',
    themeSystem: 'Как в системе',
    library: 'Папка библиотеки',
    choose: 'Выбрать…',
    libraryHint: 'Книги копируются сюда по схеме «Автор/Название», как в Calibre. Можно выбрать пустую папку или папку другой библиотеки BurmaReader.',
    switched: 'Библиотека открыта',
    close: 'Закрыть',
  },

  reader: {
    loading: 'Открываю книгу…',
    openFailed: 'Не удалось открыть книгу',
    contents: 'Оглавление и закладки',
    contentsHint: 'Оглавление (Ctrl+T) и закладки (Ctrl+B)',
    toc: 'Оглавление',
    bookmarks: 'Закладки',
    noToc: 'В книге нет оглавления',
    noBookmarks: 'Закладок пока нет. Ctrl+D или кнопка с закладкой отмечают текущую страницу.',
    addBookmark: 'Добавить закладку (Ctrl+D)',
    removeBookmark: 'Убрать закладку (Ctrl+D)',
    deleteBookmark: 'Удалить закладку',
    back: 'Назад (Alt+←)',
    forward: 'Вперёд (Alt+→)',
    prev: 'Предыдущая страница',
    next: 'Следующая страница',
    settings: 'Настройки текста',
    fullscreen: 'Полный экран (F11)',
    exitFullscreen: 'Выйти из полноэкранного режима (F11)',
    position: 'Положение в книге',
    page: (n: number) => `Страница ${num(n)}`,
    pageOf: (n: number, total: number) => `Страница ${num(n)} из ${num(total)}`,
    percent: (fraction: number) => `${percentFormat.format(fraction)}`,
    text: {
      theme: 'Тема',
      themeAuto: 'Как в программе',
      themeLight: 'Светлая',
      themeSepia: 'Сепия',
      themeDark: 'Тёмная',
      font: 'Шрифт',
      fontBook: 'Как в книге',
      fontSize: 'Размер шрифта',
      smaller: 'Меньше (Ctrl+−)',
      larger: 'Больше (Ctrl++)',
      lineHeight: 'Межстрочный интервал',
      margin: 'Поля по бокам',
      marginY: 'Поля сверху и снизу',
      maxWidth: 'Ширина строки',
      columns: 'Колонки',
      oneColumn: 'Одна',
      twoColumns: 'Две в широком окне',
      flow: 'Листать',
      paginated: 'Страницами',
      scrolled: 'Прокруткой',
      justify: 'Выравнивать по ширине',
      hyphenate: 'Переносы слов',
      zoom: 'Масштаб',
      fitPage: 'Страница целиком',
      fitWidth: 'По ширине',
      reset: 'Сбросить',
      close: 'Закрыть',
    },
  },

  editor: {
    title: 'Изменить метаданные',
    bulkTitle: (n: number) => `Изменить метаданные: ${num(n)} ${books(n)}`,
    close: 'Закрыть',
    fields: {
      title: 'Название',
      authors: 'Авторы',
      series: 'Серия',
      seriesIndex: '№',
      rating: 'Рейтинг',
      tags: 'Теги',
      publisher: 'Издатель',
      language: 'Язык',
      published: 'Издана',
      isbn: 'ISBN',
      description: 'Описание',
    },
    authorsHint: 'Несколько авторов — через &',
    tagsHint: 'Через запятую',
    publishedHint: 'ГГГГ-ММ-ДД',
    cover: 'Обложка',
    coverChoose: 'Выбрать файл…',
    coverRemove: 'Убрать обложку',
    coverHint: 'Обложка меняется сразу, без «Сохранить»',
    coverFilter: 'Изображения',
    ratingClear: 'Без оценки',
    previous: 'Предыдущая',
    next: 'Следующая',
    navHint: 'Изменения сохраняются при переходе',
    cancel: 'Отмена',
    save: 'Сохранить',
    bulkDone: (n: number) => `Изменено: ${num(n)} ${books(n)}`,
    notMoved: (n: number) =>
      n === 1
        ? 'Метаданные сохранены, но файлы книги заняты другой программой: папка не переименована'
        : `Метаданные сохранены, но у ${num(n)} ${booksGenitive(n)} файлы заняты другой программой: папки не переименованы`,
    invalid: {
      title: 'Укажите название',
      authors: 'Укажите хотя бы одного автора',
      seriesIndex: 'Номер в серии — число не меньше 0',
      seriesStart: 'Начальный номер — число не меньше 0',
    },
    bulk: {
      hint: 'Пустые поля не меняются',
      clearSeries: 'Убрать из серии',
      numberFrom: 'Пронумеровать с',
      ratingKeep: 'Не менять',
      addTags: 'Добавить теги',
      removeTags: 'Убрать теги',
      clearPublisher: 'Очистить',
    },
  },

  /** Подписи форматов там, где код в базе не совпадает с привычным названием. */
  formatLabels: {
    FBZ: 'FB2.ZIP',
  } as Record<string, string>,

  /** Тексты ошибок ядра по их коду (src-tauri/src/error.rs). */
  errors: {
    db: 'Ошибка базы данных',
    io: 'Ошибка чтения или записи файла',
    invalid_book: 'Файл повреждён или это не книга',
    invalid_image: 'Не удалось прочитать обложку',
    unsupported_format: 'Формат не поддерживается',
    calibre_library: 'В этой папке библиотека Calibre. Выберите другую папку: импорт из Calibre появится позже.',
    library_too_new: 'Библиотека создана более новой версией BurmaReader',
    library_unavailable: 'Библиотека недоступна',
    import_running: 'Дождитесь окончания импорта',
    jobs_running: 'Дождитесь окончания фоновых заданий',
    cancelled: 'Остановлено',
    not_found: 'Книга не найдена',
    invalid_input: 'Недопустимое значение',
    other: 'Что-то пошло не так',
  } as Record<string, string>,

  units: {
    bytes: ['Б', 'КБ', 'МБ', 'ГБ'],
  },
};

export type Strings = typeof ru;
