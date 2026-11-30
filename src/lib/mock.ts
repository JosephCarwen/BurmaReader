/**
 * Заглушечные данные для этапа 1. Книги генерируются детерминированно по индексу
 * и не хранятся в памяти: так таблица и сетка уже работают как на реальной
 * библиотеке, где строки приходят из Rust порциями.
 */

export interface Book {
  index: number;
  id: number;
  title: string;
  authors: string[];
  series: string | null;
  seriesIndex: number | null;
  tags: string[];
  rating: number;
  formats: string[];
  sizeBytes: number;
  added: Date;
  description: string;
}

export const MOCK_BOOK_COUNT = 10_000;

const AUTHORS = [
  'Лев Толстой', 'Фёдор Достоевский', 'Антон Чехов', 'Александр Пушкин', 'Николай Гоголь',
  'Иван Тургенев', 'Михаил Лермонтов', 'Иван Гончаров', 'Александр Куприн', 'Иван Бунин',
  'Жюль Верн', 'Артур Конан Дойл', 'Чарльз Диккенс', 'Марк Твен', 'Джейн Остин',
  'Герберт Уэллс', 'Александр Дюма', 'Виктор Гюго', 'Эдгар По', 'Оскар Уайльд',
];

const TITLE_HEADS = [
  'Тайна', 'Песня', 'Хроники', 'Тень', 'Дорога', 'Сад', 'Голос', 'Письма', 'Остров', 'Память',
  'Время', 'Сказание', 'Дневник', 'Пламя', 'Город', 'Карта', 'Ключ', 'Свет', 'Легенда', 'Возвращение',
];

const TITLE_TAILS = [
  'старого маяка', 'северного ветра', 'забытого города', 'последнего лета', 'тихой реки',
  'далёких звёзд', 'зимней ночи', 'потерянного времени', 'серебряного леса', 'красной луны',
  'морской глубины', 'утреннего тумана', 'горного перевала', 'пустого дома', 'долгой дороги',
  'белых ночей', 'ушедшего века', 'шумного порта', 'ночного поезда', 'первого снега',
];

const SERIES = [
  'Хроники маяка', 'Северная сага', 'Дом у реки', 'Звёздный путь капитана Орлова',
  'Записки сыщика', 'Тайны старого города', 'Морские рассказы', 'Летние истории',
];

const TAGS = [
  'классика', 'фантастика', 'детектив', 'приключения', 'история', 'поэзия',
  'роман', 'повесть', 'философия', 'научпоп', 'драма', 'юмор',
];

const FORMATS = ['EPUB', 'FB2', 'PDF'];

const SENTENCES = [
  'История начинается в маленьком городе, где всё давно идёт своим чередом.',
  'Герой получает письмо, которое переворачивает его жизнь.',
  'Старые тайны выходят на свет, и прошлое оказывается ближе, чем казалось.',
  'Путешествие через полстраны становится испытанием дружбы.',
  'Автор с мягкой иронией описывает нравы своего времени.',
  'Каждая глава открывает новую грань знакомых персонажей.',
  'Книга о выборе, памяти и цене, которую приходится платить за свободу.',
  'Неторопливое повествование сменяется напряжённой развязкой.',
];

/** Быстрый детерминированный генератор псевдослучайных чисел (mulberry32). */
function rng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function pick<T>(r: () => number, list: readonly T[]): T {
  return list[Math.floor(r() * list.length)];
}

function pickSome<T>(r: () => number, list: readonly T[], max: number): T[] {
  const count = 1 + Math.floor(r() * max);
  const out = new Set<T>();
  while (out.size < count) out.add(pick(r, list));
  return [...out];
}

const ADDED_FROM = Date.UTC(2019, 0, 1);
const ADDED_SPAN = Date.UTC(2026, 10, 1) - ADDED_FROM;

export function getBook(index: number): Book {
  const r = rng(index * 2654435761 + 1);
  const hasSeries = r() < 0.3;
  const authors = r() < 0.08 ? pickSome(r, AUTHORS, 2) : [pick(r, AUTHORS)];
  return {
    index,
    id: index + 1,
    title: `${pick(r, TITLE_HEADS)} ${pick(r, TITLE_TAILS)}`,
    authors,
    series: hasSeries ? pick(r, SERIES) : null,
    seriesIndex: hasSeries ? 1 + Math.floor(r() * 9) : null,
    tags: pickSome(r, TAGS, 3),
    rating: Math.floor(r() * 6),
    formats: pickSome(r, FORMATS, 2),
    sizeBytes: Math.floor(150_000 + r() * r() * 30_000_000),
    added: new Date(ADDED_FROM + r() * ADDED_SPAN),
    description: Array.from({ length: 3 + Math.floor(r() * 3) }, () => pick(r, SENTENCES)).join(' '),
  };
}

export interface FilterItem {
  /** Подпись в дереве. */
  label: string;
  /** Что подставляется в строку поиска после префикса. */
  value: string;
  count: number;
}

export type FilterCategoryKey = 'authors' | 'series' | 'tags' | 'formats' | 'rating';

export interface FilterCategory {
  key: FilterCategoryKey;
  /** Префикс запроса, например "author:". */
  prefix: string;
  items: FilterItem[];
}

function fakeCounts<T>(list: readonly T[], seed: number, label: (v: T) => string, value: (v: T) => string): FilterItem[] {
  const r = rng(seed);
  return list.map((v) => ({ label: label(v), value: value(v), count: 5 + Math.floor(r() * 900) }));
}

const collator = new Intl.Collator('ru');
const byName = (a: string, b: string) => collator.compare(a, b);
const lastName = (fullName: string) => fullName.slice(fullName.lastIndexOf(' ') + 1);

const quoted = (s: string) => (/\s/.test(s) ? `"${s}"` : s);

export function getFilterCategories(noRatingLabel: string, stars: (n: number) => string): FilterCategory[] {
  const authors = [...AUTHORS].sort((a, b) => byName(lastName(a), lastName(b)));
  return [
    { key: 'authors', prefix: 'author:', items: fakeCounts(authors, 1, (a) => a, quoted) },
    { key: 'series', prefix: 'series:', items: fakeCounts([...SERIES].sort(byName), 2, (s) => s, quoted) },
    { key: 'tags', prefix: 'tag:', items: fakeCounts([...TAGS].sort(byName), 3, (s) => s, quoted) },
    { key: 'formats', prefix: 'format:', items: fakeCounts(FORMATS, 4, (f) => f, (f) => f.toLowerCase()) },
    {
      key: 'rating',
      prefix: 'rating:',
      items: fakeCounts([5, 4, 3, 2, 1, 0], 5, (n) => (n === 0 ? noRatingLabel : stars(n)), (n) => String(n)),
    },
  ];
}
