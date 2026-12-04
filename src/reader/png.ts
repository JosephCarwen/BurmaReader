/**
 * Картинки в PNG: для буфера обмена (Chromium кладёт туда картинки только из PNG) и для сохранения
 * в файл. Размер — полный, как у самой картинки.
 */

const SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
/** Сторона SVG без собственного размера, px. */
const SVG_SIZE = 1024;

type JobResult = { id: number; blob?: Blob; error?: string };

/** Поток кодирования PNG (png.worker.ts): запускается на время работы, без заданий его нет. */
let worker: Worker | null = null;
let nextJob = 0;
const jobs = new Map<number, { resolve: (blob: Blob) => void; reject: (err: Error) => void }>();

function stopWorker(): void {
  worker?.terminate();
  worker = null;
}

function startWorker(): Worker {
  const started = new Worker(new URL('./png.worker.ts', import.meta.url), { type: 'module' });
  started.onmessage = (e: MessageEvent<JobResult>) => {
    const { id, blob, error } = e.data;
    const job = jobs.get(id);
    jobs.delete(id);
    if (blob) job?.resolve(blob);
    else job?.reject(new Error(error ?? 'PNG encoding failed'));
    if (jobs.size === 0) stopWorker();
  };
  started.onerror = (e) => {
    for (const job of jobs.values()) job.reject(new Error(e.message || 'PNG worker failed'));
    jobs.clear();
    stopWorker();
  };
  return started;
}

/** ImageBitmap → PNG в отдельном потоке; bitmap передаётся туда без копии (здесь им больше не пользоваться). */
export function bitmapPng(bitmap: ImageBitmap): Promise<Blob> {
  const target = (worker ??= startWorker());
  const id = nextJob++;
  return new Promise((resolve, reject) => {
    jobs.set(id, { resolve, reject });
    target.postMessage({ id, bitmap }, [bitmap]);
  });
}

interface Decoded {
  source: CanvasImageSource;
  width: number;
  height: number;
  release(): void;
}

async function loadImage(src: string, release = () => {}): Promise<Decoded> {
  const img = new Image();
  img.src = src;
  try {
    await img.decode();
  } catch (err) {
    release();
    throw err;
  }
  return { source: img, width: img.naturalWidth || SVG_SIZE, height: img.naturalHeight || SVG_SIZE, release };
}

async function decode(blob: Blob): Promise<Decoded> {
  try {
    const bitmap = await createImageBitmap(blob);
    return { source: bitmap, width: bitmap.width, height: bitmap.height, release: () => bitmap.close() };
  } catch {
    // SVG createImageBitmap не принимает — через <img>.
    const url = URL.createObjectURL(blob);
    return loadImage(url, () => URL.revokeObjectURL(url));
  }
}

async function drawPng(image: Decoded): Promise<Blob> {
  if (image.source instanceof ImageBitmap) return bitmapPng(image.source);
  // <img> (SVG) — сначала на холст нужного размера.
  const canvas = document.createElement('canvas');
  canvas.width = image.width;
  canvas.height = image.height;
  let bitmap: ImageBitmap;
  try {
    canvas.getContext('2d')?.drawImage(image.source, 0, 0, image.width, image.height);
    bitmap = await createImageBitmap(canvas);
  } finally {
    image.release();
    // Память холста освобождается сразу, не дожидаясь сборки мусора.
    canvas.width = 0;
    canvas.height = 0;
  }
  return bitmapPng(bitmap);
}

/** Картинка в PNG: PNG остаётся как есть, остальное перекодируется без потерь в полном размере. */
export async function toPng(blob: Blob): Promise<Blob> {
  const head = new Uint8Array(await blob.slice(0, SIGNATURE.length).arrayBuffer());
  if (SIGNATURE.every((byte, i) => head[i] === byte)) {
    return blob.type === 'image/png' ? blob : new Blob([blob], { type: 'image/png' });
  }
  return drawPng(await decode(blob));
}

/**
 * Картинка по адресу в PNG. Адреса blob: и data: (картинки EPUB) fetch не открыть — CSP разрешает
 * их только картинкам, — поэтому их рисует <img>.
 */
export async function imagePng(src: string): Promise<Blob> {
  if (/^(blob|data):/i.test(src)) return drawPng(await loadImage(src));
  const res = await fetch(src);
  if (!res.ok) throw new Error(`${res.status} ${src}`);
  return toPng(await res.blob());
}
