import type { Book, Loader, Resolved } from './types';

/** Файл из манифеста OPF. */
export interface ManifestItem {
  id: string;
  href: string;
  mediaType: string;
}

export class EPUB implements Book {
  constructor(loader: Loader);
  sections: Book['sections'];
  resources: { getItemByHref(href: string): ManifestItem | undefined };
  init(): Promise<this>;
  resolveHref(href: string): Resolved | null | Promise<Resolved | null>;
  resolveCFI(cfi: string): Resolved;
  /** BurmaReader: файл (или часть файла) тем же загрузчиком, что у разделов; адрес blob. */
  loadItem(item: ManifestItem): Promise<string>;
  unloadItem(item: ManifestItem): void;
}
