import { SvelteSet } from 'svelte/reactivity';
import type { ColumnKey } from '../columns';
import { getBook, MOCK_BOOK_COUNT, type Book } from '../mock';

export type SortDirection = 'asc' | 'desc';

/**
 * Состояние списка книг: размер выборки, выделение, текущая строка, поиск, сортировка.
 * На этапе 1 строки берутся из заглушки; на этапе 3 их будет отдавать ядро порциями.
 */
class LibraryState {
  total = $state(MOCK_BOOK_COUNT);
  /** id выделенных книг. */
  readonly selected = new SvelteSet<number>();
  /** Строка, от которой считается выделение с Shift. */
  anchorIndex = $state<number | null>(null);
  /** Текущая строка (фокус клавиатуры, панель подробностей). */
  currentIndex = $state<number | null>(null);
  query = $state('');
  sortColumn = $state<ColumnKey>('title');
  sortDirection = $state<SortDirection>('asc');

  currentBook: Book | null = $derived(this.currentIndex === null ? null : getBook(this.currentIndex));

  bookAt(index: number): Book {
    return getBook(index);
  }

  selectOnly(index: number): void {
    this.selected.clear();
    this.selected.add(this.bookAt(index).id);
    this.anchorIndex = index;
    this.currentIndex = index;
  }

  toggle(index: number): void {
    const id = this.bookAt(index).id;
    if (this.selected.has(id)) this.selected.delete(id);
    else this.selected.add(id);
    this.anchorIndex = index;
    this.currentIndex = index;
  }

  /** Выделяет строки от якоря до index. additive — добавить к текущему выделению (Ctrl+Shift). */
  selectRange(index: number, additive: boolean): void {
    const anchor = this.anchorIndex ?? index;
    if (!additive) this.selected.clear();
    const [from, to] = anchor <= index ? [anchor, index] : [index, anchor];
    for (let i = from; i <= to; i++) this.selected.add(this.bookAt(i).id);
    this.anchorIndex = anchor;
    this.currentIndex = index;
  }

  /** Выделение мышью: Ctrl — переключить, Shift — диапазон, Ctrl+Shift — добавить диапазон. */
  click(index: number, e: MouseEvent): void {
    const ctrl = e.ctrlKey || e.metaKey;
    if (e.shiftKey) this.selectRange(index, ctrl);
    else if (ctrl) this.toggle(index);
    else this.selectOnly(index);
  }

  selectAll(): void {
    for (let i = 0; i < this.total; i++) this.selected.add(this.bookAt(i).id);
  }

  clearSelection(): void {
    this.selected.clear();
    this.anchorIndex = null;
    this.currentIndex = null;
  }

  toggleSort(column: ColumnKey): void {
    if (this.sortColumn === column) {
      this.sortDirection = this.sortDirection === 'asc' ? 'desc' : 'asc';
    } else {
      this.sortColumn = column;
      this.sortDirection = 'asc';
    }
  }
}

export const library = new LibraryState();
