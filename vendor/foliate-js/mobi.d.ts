import type { Book } from './types';

/** То, что mobi.js читает из файла: куски по смещениям (Blob подходит). */
export interface MobiFile {
  slice(start?: number, end?: number): { arrayBuffer(): Promise<ArrayBuffer> };
}

export function isMOBI(file: MobiFile): Promise<boolean>;

export class MOBI {
  constructor(options: { unzlib: (data: Uint8Array) => Uint8Array | Promise<Uint8Array> });
  /** Книга MOBI 6 — с полем mobi6Version (правка BurmaReader), KF8 — без него. */
  open(file: MobiFile): Promise<Book & { mobi6Version?: number }>;
}
