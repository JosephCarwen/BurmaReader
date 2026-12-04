/**
 * Кодирование картинки в PNG вне потока окна: canvas.toBlob кодирует в потоке окна, и страница скана
 * в 35 млн точек останавливала окно на 0,7 с. Картинка приходит как ImageBitmap (передаётся без копии).
 */
interface Job {
  id: number;
  bitmap: ImageBitmap;
}

self.onmessage = async (e: MessageEvent<Job>) => {
  const { id, bitmap } = e.data;
  try {
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
    const context = canvas.getContext('bitmaprenderer');
    if (!context) throw new Error('bitmaprenderer is not supported');
    context.transferFromImageBitmap(bitmap);
    postMessage({ id, blob: await canvas.convertToBlob({ type: 'image/png' }) });
  } catch (err) {
    bitmap.close();
    postMessage({ id, error: String(err) });
  }
};
