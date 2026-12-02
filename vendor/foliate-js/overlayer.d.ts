/** Слой рисунков поверх документа раздела: выделения и найденное (overlayer.js). */

/** Рисует фигуру по прямоугольникам диапазона (в координатах документа раздела). */
export type DrawFunction<O> = (rects: DOMRectList | DOMRect[], options: O) => SVGElement;

export interface StrokeOptions {
  color?: string;
  /** Толщина линии подчёркивания, px. */
  width?: number;
  writingMode?: string;
}

export class Overlayer {
  readonly element: SVGSVGElement;
  add<O>(key: string, range: Range | ((root: Node) => Range), draw: DrawFunction<O>, options: O): void;
  remove(key: string): void;
  redraw(): void;
  /** Ключ и диапазон рисунка под точкой (координаты документа раздела); [] — ничего нет. */
  hitTest(point: { x: number; y: number }): [string, Range] | [];
  static highlight: DrawFunction<StrokeOptions>;
  static underline: DrawFunction<StrokeOptions>;
  static strikethrough: DrawFunction<StrokeOptions>;
  static squiggly: DrawFunction<StrokeOptions>;
  static outline: DrawFunction<StrokeOptions>;
}
