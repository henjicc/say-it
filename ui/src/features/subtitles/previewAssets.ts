import { currentMonitor, primaryMonitor } from "@tauri-apps/api/window";

export const SUBTITLE_BACKDROP_SRC = "/subtitle-preview-backdrop.webp";

export interface MonitorLogicalSize {
  width: number;
  height: number;
}

let cachedMonitorSize: MonitorLogicalSize | null = null;
let preloadedBackdrop: HTMLImageElement | null = null;

export function getCachedMonitorSize(): MonitorLogicalSize | null {
  return cachedMonitorSize;
}

export function fallbackMonitorLogicalSize(): MonitorLogicalSize {
  if (typeof window !== "undefined" && window.screen?.width > 0 && window.screen?.height > 0) {
    return { width: window.screen.width, height: window.screen.height };
  }
  return { width: 1920, height: 1080 };
}

export async function queryMonitorLogicalSize(): Promise<MonitorLogicalSize | null> {
  try {
    const monitor = (await currentMonitor()) ?? (await primaryMonitor());
    if (!monitor) return null;
    const scale = monitor.scaleFactor > 0 ? monitor.scaleFactor : 1;
    const width = Math.round(monitor.size.width / scale);
    const height = Math.round(monitor.size.height / scale);
    if (width > 0 && height > 0) {
      cachedMonitorSize = { width, height };
      return cachedMonitorSize;
    }
  } catch {
    /* 浏览器/单测环境没有 Tauri 窗口时沿用 fallback */
  }
  return null;
}

/** 启动空闲期预解码预览底图并缓存显示器逻辑尺寸，避免首次或久置后切到实时字幕时主线程解码卡顿与比例跳变。 */
export async function prefetchSubtitlePreviewAssets(): Promise<void> {
  if (typeof Image !== "undefined" && !preloadedBackdrop) {
    const img = new Image();
    img.decoding = "async";
    img.src = SUBTITLE_BACKDROP_SRC;
    preloadedBackdrop = img;
    void img.decode?.().catch(() => undefined);
  }
  await queryMonitorLogicalSize();
}
