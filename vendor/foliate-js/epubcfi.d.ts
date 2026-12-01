export const isCFI: RegExp;
/** Сравнивает две позиции CFI: −1, 0 или 1. */
export function compare(a: string, b: string): number;
/** Начало (или конец, toEnd) диапазона CFI. */
export function collapse(cfi: string, toEnd?: boolean): string;
export const fake: { fromIndex(index: number): string };

/** Шаг пути CFI: номер узла (чётный — элемент) и необязательные id и смещение. */
export interface CFIStep {
  index: number;
  id?: string | null;
  offset?: number | null;
}
/** Путь CFI, разбитый по «!» (первая часть — до элемента itemref в OPF). */
export type CFIPath = CFIStep[][];
export function parse(cfi: string): CFIPath | { parent: CFIPath; start: CFIPath; end: CFIPath };
