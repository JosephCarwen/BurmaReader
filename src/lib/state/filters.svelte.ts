/** Дерево фильтров: авторы, серии, теги, форматы, оценки, статусы и полки со счётчиками. Нужен и редактору (подсказки). */
import { api, type BuiltinFilterKey, type FilterCategoryData, type FilterKey, type ReadStatus } from '../api';
import { isCustomKey } from '../columns';
import { fmt, t } from '../i18n';
import { exact, fold } from '../text';
import { library } from './library.svelte';

export interface FilterItem {
  label: string;
  /** Подпись для поиска по дереву. */
  folded: string;
  count: number;
  /** Условие для строки поиска. */
  clause: string;
  stars: boolean;
}

export interface FilterCategory {
  key: FilterKey;
  items: FilterItem[];
}

/** Во время импорта дерево перечитывается не чаще раза в этот срок. */
const RELOAD_INTERVAL_MS = 1000;

const PREFIXES: Record<BuiltinFilterKey, string> = {
  authors: 'author:',
  series: 'series:',
  tags: 'tag:',
  publishers: 'publisher:',
  formats: 'format:',
  rating: 'rating:',
  status: 'status:',
  shelves: 'shelf:',
  saved: 'search:',
};

function toItem(key: FilterKey, name: string, count: number): FilterItem {
  switch (key) {
    case 'formats': {
      const label = fmt.formatLabel(name);
      return { label, folded: fold(label), count, clause: PREFIXES[key] + name.toLowerCase(), stars: false };
    }
    case 'status': {
      const label = t.readStatus[name as ReadStatus] ?? name;
      return { label, folded: fold(label), count, clause: PREFIXES[key] + name, stars: false };
    }
    case 'rating': {
      const stars = name !== '0';
      const label = stars ? fmt.stars(Number(name)) : t.filters.noRating;
      return { label, folded: fold(label), count, clause: PREFIXES[key] + name, stars };
    }
    default: {
      // Свой столбец: `#имя:"=значение"`.
      const prefix = isCustomKey(key) ? `${key}:` : PREFIXES[key];
      return { label: name, folded: fold(name), count, clause: prefix + exact(name), stars: false };
    }
  }
}

class FiltersState {
  /** Большие массивы: без глубокой реактивности, заменяются целиком. */
  categories = $state.raw<FilterCategory[]>([]);
  /** Имена для подсказок в редакторе. */
  names = $derived({
    authors: this.#names('authors'),
    series: this.#names('series'),
    tags: this.#names('tags'),
    shelves: this.#names('shelves'),
  });

  #lastLoad = -Infinity;
  #timer: ReturnType<typeof setTimeout> | undefined;

  #names(key: FilterKey): string[] {
    return this.categories.find((c) => c.key === key)?.items.map((i) => i.label) ?? [];
  }

  /** Перечитать после изменений (не чаще раза в RELOAD_INTERVAL_MS). */
  schedule(): void {
    if (this.#timer) return;
    const wait = Math.max(0, this.#lastLoad + RELOAD_INTERVAL_MS - performance.now());
    if (wait === 0) {
      void this.load();
      return;
    }
    this.#timer = setTimeout(() => {
      this.#timer = undefined;
      void this.load();
    }, wait);
  }

  /** Загрузить сейчас. Ошибки не выбрасывает: дерево остаётся прежним. */
  load(): Promise<void> {
    this.#lastLoad = performance.now();
    return api
      .filterTree()
      .then((data: FilterCategoryData[]) => {
        this.categories = data.map((c) => ({ key: c.key, items: c.items.map((i) => toItem(c.key, i.name, i.count)) }));
      })
      .catch((err) => console.error('filter_tree', err));
  }
}

export const filters = new FiltersState();

// Первая загрузка — в main.ts вместе со списком книг (до показа окна); дальше дерево
// перечитывается при изменениях библиотеки, даже если панель фильтров скрыта.
$effect.root(() => {
  $effect(() => {
    if (library.dataVersion > 0) filters.schedule();
  });
});
