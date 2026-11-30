import { api, type UiStats } from './api';

/** Кадр дольше этого считается заметной задержкой интерфейса. */
const LONG_FRAME_MS = 50;
const IPC_PING_MS = 200;

/**
 * Следит за отзывчивостью интерфейса во время импорта: паузы между кадрами (поток интерфейса
 * WebView) и время ответа ядра на лёгкую команду. Возвращает функцию остановки со статистикой.
 */
export function startUiMonitor(): () => UiStats {
  const started = performance.now();
  let frames = 0;
  let maxFrameMs = 0;
  let maxFrameAtMs = 0;
  let longFrames = 0;
  let last = performance.now();
  let stopped = false;
  let raf = 0;
  const onFrame = (time: number) => {
    if (frames > 0) {
      const gap = time - last;
      if (gap > maxFrameMs) {
        maxFrameMs = gap;
        maxFrameAtMs = time - started;
      }
      if (gap > LONG_FRAME_MS) longFrames++;
    }
    last = time;
    frames++;
    if (!stopped) raf = requestAnimationFrame(onFrame);
  };
  raf = requestAnimationFrame(onFrame);

  let maxIpcMs = 0;
  let ipcCalls = 0;
  let inFlight = false;
  const timer = setInterval(async () => {
    if (inFlight) return;
    inFlight = true;
    const start = performance.now();
    try {
      await api.libraryInfo();
    } catch {
      // замер, ошибки не важны
    }
    maxIpcMs = Math.max(maxIpcMs, performance.now() - start);
    ipcCalls++;
    inFlight = false;
  }, IPC_PING_MS);

  return () => {
    stopped = true;
    cancelAnimationFrame(raf);
    clearInterval(timer);
    return { frames, maxFrameMs, maxFrameAtMs, longFrames, maxIpcMs, ipcCalls };
  };
}
