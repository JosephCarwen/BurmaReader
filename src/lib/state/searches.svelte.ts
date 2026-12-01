/** Сохранённые поиски и виртуальные библиотеки (src-tauri/src/library/searches.rs). */
import { api, type NamedSearch, type SearchKind } from '../api';
import { library } from './library.svelte';

class SearchesState {
  saved = $state.raw<NamedSearch[]>([]);
  virtualLibraries = $state.raw<NamedSearch[]>([]);
  /** Текущая виртуальная библиотека. */
  current = $state<string | null>(null);

  async load(): Promise<void> {
    try {
      const info = await api.searches();
      this.saved = info.saved;
      this.virtualLibraries = info.virtualLibraries;
      this.current = info.current;
    } catch (err) {
      console.error('searches', err);
    }
  }

  /** Сохраняет; previous — прежнее имя при переименовании. Возвращает имя, как сохранено. */
  async save(kind: SearchKind, name: string, query: string, previous: string | null = null): Promise<string> {
    const saved = await api.saveSearch(kind, name, query, previous);
    await this.load();
    return saved;
  }

  async remove(kind: SearchKind, name: string): Promise<void> {
    await api.removeSearch(kind, name);
    await this.load();
  }

  /** Выбирает виртуальную библиотеку (null — все книги). */
  async useVirtual(name: string | null): Promise<void> {
    await api.setVirtualLibrary(name);
    this.current = name;
    await library.rescope();
  }
}

export const searches = new SearchesState();

// Перечитываются вместе с остальными данными библиотеки (в том числе после смены библиотеки).
$effect.root(() => {
  $effect(() => {
    if (library.dataVersion > 0) void searches.load();
  });
});
