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

export const ru = {
  locale,
  appName: 'BurmaReader',

  toolbar: {
    label: 'Основные действия',
    add: 'Добавить',
    addHint: 'Добавить книги в библиотеку',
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
      { prefix: 'author:', description: 'книги автора', example: 'author:Чехов' },
      { prefix: 'series:', description: 'книги серии', example: 'series:"Хроники маяка"' },
      { prefix: 'tag:', description: 'книги с тегом', example: 'tag:фантастика' },
      { prefix: 'format:', description: 'книги в формате', example: 'format:epub' },
      { prefix: 'rating:', description: 'книги с оценкой', example: 'rating:>=4' },
    ],
    quotesHint: 'Значение с пробелами берите в кавычки: author:"Лев Толстой"',
    keysHint: '↑↓ — выбрать, Tab — вставить, Esc — закрыть',
  },

  filters: {
    title: 'Фильтры',
    authors: 'Авторы',
    series: 'Серии',
    tags: 'Теги',
    formats: 'Форматы',
    rating: 'Рейтинг',
    noRating: 'Без оценки',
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
  },

  table: {
    label: 'Список книг',
    empty: 'В библиотеке пока нет книг. Нажмите «Добавить» или перетащите файлы в окно.',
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
    description: 'Описание',
    alsoSelected: (n: number) => `И ещё ${num(n)} ${books(n)} в выделении`,
  },

  status: {
    total: (n: number) => `Всего: ${num(n)} ${books(n)}`,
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
    libraryNotSet: 'не выбрана',
    choose: 'Выбрать…',
    libraryLater: 'Выбор папки библиотеки появится вместе с импортом книг.',
    close: 'Закрыть',
  },

  stub: {
    add: 'Импорт книг появится на этапе 2',
    edit: 'Редактор метаданных появится на этапе 3',
    read: 'Читалка появится на этапе 4',
    remove: 'Удаление книг появится на этапе 2',
  },

  units: {
    bytes: ['Б', 'КБ', 'МБ', 'ГБ'],
  },
};

export type Strings = typeof ru;
