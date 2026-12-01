import { CMD, cmd } from "@/lib/tauri";
import {
  buildWaveformColumns,
  type WaveformColumn,
} from "@/components/transcription/subtitle-editor/waveform";

interface NativeWaveformPeaks {
  durationMs: number;
  mins: number[];
  maxs: number[];
}

export interface LoadedWaveform {
  columns: WaveformColumn[];
  durationMs: number;
}

const MAX_CLIENT_CACHE = 16;
const clientCache = new Map<string, LoadedWaveform>();

function putCache(key: string, value: LoadedWaveform) {
  clientCache.delete(key);
  clientCache.set(key, value);
  if (clientCache.size > MAX_CLIENT_CACHE) {
    const oldest = clientCache.keys().next().value;
    if (oldest !== undefined) clientCache.delete(oldest);
  }
}

/**
 * 优先走 Rust 原生 symphonia 流式峰值提取（几十毫秒完成、常量内存、带服务端缓存）；
 * 若格式暂不被 symphonia 覆盖或处于浏览器单测环境，平滑回退到 Web Audio 解码。
 */
export async function loadAudioWaveform(
  mediaPath: string | null,
  mediaSrc: string | null,
  maxBuckets: number,
  signal?: AbortSignal,
): Promise<LoadedWaveform | null> {
  const safeBuckets = Math.max(64, Math.min(16_000, Math.round(maxBuckets)));
  const cacheKey = `${mediaPath || mediaSrc || ""}:${safeBuckets}`;
  const cached = clientCache.get(cacheKey);
  if (cached) return cached;

  if (mediaPath) {
    try {
      const native = await cmd<NativeWaveformPeaks>(CMD.extractAudioWaveform, {
        filePath: mediaPath,
        maxBuckets: safeBuckets,
      });
      if (signal?.aborted) return null;
      if (native && Array.isArray(native.mins) && native.mins.length > 0) {
        const len = Math.min(native.mins.length, native.maxs.length);
        const columns: WaveformColumn[] = new Array(len);
        for (let i = 0; i < len; i += 1) {
          columns[i] = { min: native.mins[i], max: native.maxs[i] };
        }
        const loaded = { columns, durationMs: native.durationMs || 0 };
        putCache(cacheKey, loaded);
        return loaded;
      }
    } catch {
      if (signal?.aborted) return null;
    }
  }

  if (!mediaSrc) return null;
  const response = await fetch(mediaSrc, { signal });
  const bytes = await response.arrayBuffer();
  if (signal?.aborted) return null;
  const audioContext = new AudioContext();
  try {
    const buffer = await audioContext.decodeAudioData(bytes.slice(0));
    if (signal?.aborted) return null;
    const columns = await buildWaveformColumns(buffer, safeBuckets, signal);
    if (signal?.aborted) return null;
    const loaded = { columns, durationMs: Math.round(buffer.duration * 1000) };
    putCache(cacheKey, loaded);
    return loaded;
  } finally {
    void audioContext.close().catch(() => {});
  }
}
