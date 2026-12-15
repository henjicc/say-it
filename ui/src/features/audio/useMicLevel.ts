import { useEffect, useState } from "react";
import { CMD, cmd } from "@/lib/tauri";

/** 电平是 RMS，说话时通常只有零点零几，放大后换算成 0～1 的条长。 */
export const micLevelFraction = (value: number) => Math.min(1, value * 1.4);

interface Subscriber {
  deviceName: string;
  processed: boolean;
  onLevel: (level: number) => void;
  onError: (error: string) => void;
}

const subscribers = new Set<Subscriber>();
let syncChain: Promise<void> = Promise.resolve();
let syncScheduled = false;
let micOwned = false;
let activeDevice: string | null = null;
let lastStartError = "";
let lastStartAttempt = 0;
let pollTimer = 0;
let polling = false;
let visibilityBound = false;

function isPageHidden(): boolean {
  return typeof document !== "undefined" && document.hidden;
}

function handleVisibilityChange() {
  if (subscribers.size === 0) return;
  if (isPageHidden()) {
    stopPolling();
    for (const sub of subscribers) sub.onLevel(0);
    scheduleSync();
  } else {
    scheduleSync();
    ensurePolling();
  }
}

function ensureVisibilityListener() {
  if (visibilityBound || typeof document === "undefined") return;
  visibilityBound = true;
  document.addEventListener("visibilitychange", handleVisibilityChange);
}

function notifyError(error: string) {
  lastStartError = error;
  for (const sub of subscribers) sub.onError(error);
}

function desiredDeviceName(): string | null {
  let latest: string | null = null;
  for (const sub of subscribers) latest = sub.deviceName;
  return latest;
}

function stopPolling() {
  if (pollTimer) {
    window.clearTimeout(pollTimer);
    pollTimer = 0;
  }
  polling = false;
}

function ensurePolling() {
  if (polling || subscribers.size === 0 || isPageHidden()) return;
  polling = true;
  void pollTick();
}

async function pollTick() {
  if (subscribers.size === 0 || isPageHidden()) {
    stopPolling();
    return;
  }

  // 申请失败（例如被听写或音频调校占用）时每 500ms 重试一次，其余每 50ms 读电平。
  if (!micOwned && performance.now() - lastStartAttempt >= 500) {
    scheduleSync();
  }

  let needRaw = false;
  let needProcessed = false;
  for (const sub of subscribers) {
    if (sub.processed) needProcessed = true;
    else needRaw = true;
  }

  const [rawLevel, processedLevel] = await Promise.all([
    needRaw ? cmd<number>(CMD.getBackendMicLevel).catch(() => 0) : Promise.resolve(0),
    needProcessed ? cmd<number>(CMD.getBackendMicLevel, { processed: true }).catch(() => 0) : Promise.resolve(0),
  ]);

  if (subscribers.size === 0 || isPageHidden()) {
    stopPolling();
    return;
  }

  for (const sub of subscribers) {
    sub.onLevel((sub.processed ? processedLevel : rawLevel) || 0);
  }

  pollTimer = window.setTimeout(() => void pollTick(), 50);
}

/**
 * 串行同步后端 Legacy 麦克风租约：
 * - 多处同时挂载（如专业模式音频页多处电平表）共享同一租约，单处卸载不会误停另一处；
 * - 切换设备时 React 同步完成「旧卸载 + 新挂载」，微任务合并后直接切换到新设备，
 *   避免旧的 releaseBackendMic 异步竞态把刚启动的新设备停掉。
 */
function scheduleSync() {
  if (syncScheduled) return;
  syncScheduled = true;
  queueMicrotask(() => {
    syncScheduled = false;
    syncChain = syncChain.then(async () => {
      if (subscribers.size === 0 || isPageHidden()) {
        if (micOwned) {
          micOwned = false;
          activeDevice = null;
          lastStartAttempt = 0;
          lastStartError = "";
          await cmd(CMD.releaseBackendMic).catch(() => undefined);
        }
        return;
      }

      const desired = desiredDeviceName() ?? "";
      if (micOwned && activeDevice === desired) return;

      lastStartAttempt = performance.now();
      try {
        await cmd(CMD.startBackendMic, { deviceName: desired || undefined });
        if (subscribers.size === 0 || isPageHidden()) {
          micOwned = false;
          activeDevice = null;
          await cmd(CMD.releaseBackendMic).catch(() => undefined);
          return;
        }
        micOwned = true;
        activeDevice = desired;
        notifyError("");
      } catch (error) {
        micOwned = false;
        activeDevice = null;
        notifyError(String(error));
      }
    });
  });
}

/**
 * 每 50ms 读一次麦克风电平。预览优先级最低：听写、试听等占着麦克风时申请会失败，
 * 但电平照常读共用的采集；`startError` 是最近一次申请失败的原因，成功后清空。
 * 传入 `processed: true` 时走与实时语音输入相同的 DSP 处理（降噪/EQ/响度归一化 + 底噪压制）。
 */
export function useMicLevel(deviceName: string, options?: { processed?: boolean }) {
  const processed = options?.processed === true;
  const [level, setLevel] = useState(0);
  const [startError, setStartError] = useState(lastStartError);

  useEffect(() => {
    setLevel(0);
    const sub: Subscriber = {
      deviceName,
      processed,
      onLevel: setLevel,
      onError: setStartError,
    };
    subscribers.add(sub);
    ensureVisibilityListener();
    setStartError(lastStartError);
    scheduleSync();
    ensurePolling();

    return () => {
      subscribers.delete(sub);
      if (subscribers.size === 0) stopPolling();
      scheduleSync();
    };
  }, [deviceName, processed]);

  return { level, startError };
}
