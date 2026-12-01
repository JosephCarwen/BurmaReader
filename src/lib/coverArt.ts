/** Обложка из названия и авторов («Создать» в редакторе): JPEG 600×900, рисуется на canvas. */

const WIDTH = 600;
const HEIGHT = 900;
const MARGIN = 70;
const TITLE_FONT = "'Georgia', 'Times New Roman', serif";
const AUTHOR_FONT = "'Segoe UI', sans-serif";

/** Стабильное число из строки: у одной книги — один и тот же цвет. */
function hash(s: string): number {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 16777619);
  return h >>> 0;
}

/** Слова по строкам не шире width. */
function wrap(ctx: CanvasRenderingContext2D, text: string, width: number): string[] {
  const lines: string[] = [];
  let line = '';
  for (const word of text.split(/\s+/).filter(Boolean)) {
    const next = line ? `${line} ${word}` : word;
    if (line && ctx.measureText(next).width > width) {
      lines.push(line);
      line = word;
    } else {
      line = next;
    }
  }
  if (line) lines.push(line);
  return lines;
}

export async function generateCover(title: string, authors: string): Promise<Uint8Array> {
  const canvas = document.createElement('canvas');
  canvas.width = WIDTH;
  canvas.height = HEIGHT;
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('canvas');
  const hue = hash(title + authors) % 360;
  const background = ctx.createLinearGradient(0, 0, WIDTH, HEIGHT);
  background.addColorStop(0, `hsl(${hue} 42% 34%)`);
  background.addColorStop(1, `hsl(${(hue + 35) % 360} 48% 16%)`);
  ctx.fillStyle = background;
  ctx.fillRect(0, 0, WIDTH, HEIGHT);
  ctx.strokeStyle = 'rgb(255 255 255 / 0.35)';
  ctx.lineWidth = 3;
  ctx.strokeRect(36, 36, WIDTH - 72, HEIGHT - 72);

  ctx.fillStyle = '#fff';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  // Название: шрифт уменьшается, пока не уместится в пять строк.
  let size = 66;
  let lines: string[];
  for (;;) {
    ctx.font = `600 ${size}px ${TITLE_FONT}`;
    lines = wrap(ctx, title, WIDTH - 2 * MARGIN);
    if (lines.length <= 5 || size <= 30) break;
    size -= 6;
  }
  const lineHeight = size * 1.2;
  const titleTop = HEIGHT * 0.4 - (lines.length * lineHeight) / 2;
  lines.slice(0, 6).forEach((line, i) => ctx.fillText(line, WIDTH / 2, titleTop + i * lineHeight + lineHeight / 2));

  const separator = titleTop + lines.length * lineHeight + 34;
  ctx.fillRect(WIDTH / 2 - 60, separator, 120, 2);

  ctx.font = `500 28px ${AUTHOR_FONT}`;
  ctx.letterSpacing = '2px';
  wrap(ctx, authors.toUpperCase(), WIDTH - 2 * MARGIN)
    .slice(0, 3)
    .forEach((line, i) => ctx.fillText(line, WIDTH / 2, separator + 50 + i * 38));

  const blob = await new Promise<Blob>((resolve, reject) =>
    canvas.toBlob((b) => (b ? resolve(b) : reject(new Error('toBlob'))), 'image/jpeg', 0.92),
  );
  return new Uint8Array(await blob.arrayBuffer());
}
