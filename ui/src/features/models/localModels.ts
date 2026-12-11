import { create } from "zustand";
import { useShallow } from "zustand/react/shallow";
import {
  refreshPluginConsumers,
  type OfficialModelPack,
  type PluginSnapshot,
  type PluginSummary,
} from "@/features/plugins/pluginInstaller";
import { CMD, EVT, cmd, on } from "@/lib/tauri";

/** 按点分数字段比较模型包版本号，只有目录版本更高才算有更新。 */
export function isNewerModelVersion(candidate: string, installed: string) {
  const parse = (raw: string) => raw.trim().replace(/^v/i, "").split(".").map((part) => Number(part) || 0);
  const left = parse(candidate);
  const right = parse(installed);
  for (let index = 0; index < Math.max(left.length, right.length); index += 1) {
    const difference = (left[index] ?? 0) - (right[index] ?? 0);
    if (difference !== 0) return difference > 0;
  }
  return false;
}

export interface AvailableModelUpdate {
  plugin: PluginSummary;
  pack: OfficialModelPack;
}

/**
 * 列出已安装且官方目录有更高版本、且未被忽略该版本的本地模型。
 * 正在通过更新流程下载权重的模型即使清单已先行切到新版本号也保留在列表中，避免下载中途从更新弹窗消失。
 */
export function computeAvailableModelUpdates(
  snapshot: PluginSnapshot | undefined,
  packs: readonly OfficialModelPack[] | undefined,
  ignoredModelVersions?: Record<string, string>,
  updatingIds?: readonly string[],
): AvailableModelUpdate[] {
  if (!snapshot || !packs?.length) return [];
  const results: AvailableModelUpdate[] = [];
  for (const plugin of snapshot.plugins) {
    if (plugin.runtimeKind !== "model-pack") continue;
    if (plugin.modelPack?.state === "superseded") continue;
    const pack = packs.find((entry) => entry.id === plugin.id);
    if (!pack) continue;
    const isUpdating = Boolean(updatingIds?.includes(plugin.id));
    const isPausedCurrentVersion = plugin.modelPack?.state === "partial" && pack.version === plugin.version;
    if (!isUpdating && !isPausedCurrentVersion) {
      if (!isNewerModelVersion(pack.version, plugin.version)) continue;
      if (ignoredModelVersions?.[plugin.id] === pack.version) continue;
    }
    results.push({ plugin, pack });
  }
  return results;
}

function packState(snapshot: PluginSnapshot | undefined, id: string) {
  return snapshot?.plugins.find((plugin) => plugin.id === id)?.modelPack?.state;
}

/**
 * 依次装好这几个模型包；已装好的跳过，清单已装但权重没下完的续传（后端按 Range 接着下）。
 * update 时一律重装官方清单包，用于目录里有更新版本的情况。
 */
export async function installLocalPacks(
  ids: readonly string[],
  update = false,
  onActiveChange?: (id: string | null) => void,
  shouldStop?: () => boolean,
): Promise<PluginSnapshot> {
  let snapshot = await cmd<PluginSnapshot>(CMD.listProviderPlugins);
  try {
    for (const id of ids) {
      if (shouldStop?.()) break;
      const installed = snapshot.plugins.find((plugin) => plugin.id === id);
      if (installed?.modelPack?.state === "ready" && !update) continue;
      onActiveChange?.(id);
      snapshot = installed?.modelPack && !update
        ? await cmd<PluginSnapshot>(CMD.downloadProviderModelPack, { pluginId: id })
        : await cmd<PluginSnapshot>(CMD.installOfficialModelPack, { packId: id });
      const after = snapshot.plugins.find((plugin) => plugin.id === id)?.modelPack?.state;
      if (shouldStop?.() || after !== "ready") break;
    }
  } finally {
    onActiveChange?.(null);
  }
  await refreshPluginConsumers();
  return snapshot;
}

interface LocalModelsState {
  snapshot?: PluginSnapshot;
  /** 官方模型目录。 */
  packs?: OfficialModelPack[];
  /** 这个窗口已经联网刷新过官方目录；之前的 packs 可能是本次运行早先读到的。 */
  packsFresh: boolean;
  downloaded: Record<string, number>;
  /** 正在安装的那几个包；没有在装时为空。同一时刻只装一批。 */
  installing: readonly string[];
  /** 正在执行「更新」的包 ID（用于下载中途保留在更新弹窗内）。 */
  updatingIds: readonly string[];
  /** 串行安装批次中当前真正正在下载的那个包 ID。 */
  activeInstallingId: string | null;
  /** 正在执行暂停或取消的包 ID。 */
  cancellingId: string | null;
  /** 读插件快照失败；下一次读到快照时清掉。 */
  loadError: string;
  /** 读官方模型目录失败；只有重新读目录才会清掉。 */
  packsError: string;
  /** 最近一次安装失败，以及是哪几个包。 */
  installError?: { ids: readonly string[]; message: string };
  /** 读插件快照、模型目录并订阅进度；目录先用本次运行读到过的，再联网刷新一次。重复调用只刷新快照。 */
  load: () => Promise<void>;
  /** 仅读取本地插件快照与后端已缓存目录，不发网络请求。 */
  hydrateCached: () => Promise<void>;
  /** 强制联网刷新官方模型目录并同步插件快照（用于手动「检查更新」）。 */
  reloadCatalog: () => Promise<OfficialModelPack[]>;
  /** 收到后端后台检查推送的新目录时写入状态。 */
  applyCatalog: (packs: OfficialModelPack[]) => void;
  /** 只刷新插件快照。 */
  refresh: () => Promise<void>;
  install: (ids: readonly string[], update?: boolean) => Promise<void>;
  /** 暂停下载并保留已下载断点，后续可继续下载。 */
  pause: (id: string) => Promise<void>;
  /** 取消下载并清理未完成的临时文件。 */
  cancel: (id: string) => Promise<void>;
}

let subscribed = false;
let pollTimer = 0;
let batchCancelled = false;
const POLL_MS = 2000;

/**
 * 插件快照与本地模型下载状态，引导和「本地模型」页共用。放在组件之外：下载由后端执行，
 * 期间切到别的页面、返回上一步或关掉重开，回来仍能接上进度，也不会再发起一轮撞上后端下载租约的安装。
 * 进度事件只更新字节数；是否下完以快照为准：本窗口发起的看 install() 的返回，
 * 别处发起的（例如窗口重建前开始的下载）在下载中低频轮询。
 */
export const useLocalModels = create<LocalModelsState>((set, get) => {
  const ensureProgressSubscribed = () => {
    if (subscribed) return;
    subscribed = true;
    void on<{ pluginId: string; packDownloadedBytes: number; state?: string }>(EVT.modelPackProgress, (event) => {
      set((state) => {
        if (event.state === "cancelled") {
          const { [event.pluginId]: _, ...rest } = state.downloaded;
          return { downloaded: rest };
        }
        return { downloaded: { ...state.downloaded, [event.pluginId]: event.packDownloadedBytes } };
      });
    }).catch(() => {
      subscribed = false;
    });
  };
  const refresh = async () => {
    const snapshot = await cmd<PluginSnapshot>(CMD.listProviderPlugins);
    set({ snapshot, loadError: "" });
    window.clearTimeout(pollTimer);
    const external = get().installing.length === 0
      && snapshot.plugins.some((plugin) => plugin.modelPack?.state === "downloading");
    if (external) pollTimer = window.setTimeout(() => void refresh().catch(() => undefined), POLL_MS);
  };
  const hydrateCached = async () => {
    ensureProgressSubscribed();
    try {
      await refresh();
    } catch (reason) {
      set({ loadError: `读取插件列表失败：${String(reason)}` });
    }
    if (!get().packs) {
      try {
        const cached = await cmd<OfficialModelPack[] | null>(CMD.cachedOfficialModelPacks);
        if (Array.isArray(cached)) set({ packs: cached });
      } catch {
        /* 仅缓存读取，失败不报错 */
      }
    }
  };
  const stopDownload = async (id: string, deletePartial: boolean) => {
    batchCancelled = true;
    const { activeInstallingId, installing } = get();
    const targetId = activeInstallingId && installing.includes(id) && activeInstallingId !== id
      ? activeInstallingId
      : id;
    set((state) => ({
      cancellingId: targetId,
      installError: state.installError?.ids.includes(targetId) || state.installError?.ids.includes(id)
        ? undefined
        : state.installError,
    }));
    try {
      await cmd<boolean>(CMD.cancelProviderModelDownload, { pluginId: targetId, deletePartial });
      if (deletePartial) {
        set((state) => {
          const { [targetId]: _, ...rest } = state.downloaded;
          return { downloaded: rest };
        });
      }
      if (get().installing.length === 0) {
        await refresh().catch(() => undefined);
      }
    } catch (reason) {
      set({ installError: { ids: [targetId], message: `${deletePartial ? "取消" : "暂停"}下载失败：${String(reason)}` } });
    } finally {
      set((state) => (state.cancellingId === targetId ? { cancellingId: null } : {}));
    }
  };
  return {
    downloaded: {},
    packsFresh: false,
    installing: [],
    updatingIds: [],
    activeInstallingId: null,
    cancellingId: null,
    loadError: "",
    packsError: "",
    refresh,
    hydrateCached,
    load: async () => {
      await hydrateCached();
      if (get().packsFresh) return;
      try {
        set({ packs: await cmd<OfficialModelPack[]>(CMD.listOfficialModelPacks), packsFresh: true, packsError: "" });
      } catch (reason) {
        set({ packsError: `读取官方模型列表失败：${String(reason)}` });
      }
    },
    reloadCatalog: async () => {
      ensureProgressSubscribed();
      await refresh().catch(() => undefined);
      const packs = await cmd<OfficialModelPack[]>(CMD.listOfficialModelPacks);
      if (Array.isArray(packs)) {
        set({ packs, packsFresh: true, packsError: "" });
        return packs;
      }
      return get().packs ?? [];
    },
    applyCatalog: (packs) => {
      ensureProgressSubscribed();
      set({ packs, packsFresh: true, packsError: "" });
      void refresh().catch(() => undefined);
    },
    install: async (ids, update) => {
      if (get().installing.length) return;
      ensureProgressSubscribed();
      batchCancelled = false;
      // 上一轮留下的字节数不能当作这一轮的进度，否则重下或更新时进度条一开始就是满的。
      set((state) => ({
        installing: ids,
        updatingIds: update ? ids : [],
        activeInstallingId: ids[0] ?? null,
        installError: undefined,
        downloaded: Object.fromEntries(Object.entries(state.downloaded).filter(([id]) => !ids.includes(id))),
      }));
      try {
        const snapshot = await installLocalPacks(
          ids,
          update,
          (activeId) => set({ activeInstallingId: activeId }),
          () => batchCancelled,
        );
        set({ snapshot });
      } catch (reason) {
        set({ installError: { ids, message: `下载失败：${String(reason)}` } });
      } finally {
        set({ installing: [], updatingIds: [], activeInstallingId: null });
      }
      await refresh().catch(() => undefined);
    },
    pause: (id) => stopDownload(id, false),
    cancel: (id) => stopDownload(id, true),
  };
});

/** 这几个包合计的下载进度：已就绪的按全量计，其余按最近一次进度事件计。 */
export function useLocalModelProgress(ids: readonly string[]) {
  const { snapshot, packs, downloaded, installing, installError } = useLocalModels(
    useShallow((s) => ({
      snapshot: s.snapshot,
      packs: s.packs,
      downloaded: s.downloaded,
      installing: s.installing,
      installError: s.installError,
    })),
  );
  const mine = (others: readonly string[]) => others.some((id) => ids.includes(id));
  const wanted = ids.map((id) => packs?.find((pack) => pack.id === id));
  const ready = ids.length > 0 && ids.every((id) => packState(snapshot, id) === "ready");
  const total = wanted.reduce((sum, pack) => sum + (pack?.sizeBytes ?? 0), 0);
  const done = wanted.reduce(
    (sum, pack) => {
      if (!pack) return sum;
      const summary = snapshot?.plugins.find((plugin) => plugin.id === pack.id)?.modelPack;
      if (summary?.state === "ready") return sum + pack.sizeBytes;
      return sum + (downloaded[pack.id] ?? summary?.downloadedBytes ?? summary?.readyBytes ?? 0);
    },
    0,
  );
  const hasPartial = ids.some((id) => packState(snapshot, id) === "partial");
  return {
    ready,
    hasPartial,
    downloading: mine(installing) || ids.some((id) => packState(snapshot, id) === "downloading"),
    /** 引导里别的选项正在下载，这一个要等它下完才能开始。 */
    busyElsewhere: installing.length > 0 && !mine(installing),
    /** 目录已读到，但里面没有其中某个还没装过的包；装过清单的不需要目录也能续传。 */
    unavailable: Boolean(packs) && ids.some((id, index) => !wanted[index] && !packState(snapshot, id)),
    installError: installError && mine(installError.ids) ? installError.message : "",
    total,
    done,
  };
}
