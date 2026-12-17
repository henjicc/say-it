import { create } from "zustand";
import { useShallow } from "zustand/react/shallow";
import {
  refreshPluginConsumers,
  type OfficialModelPack,
  type OfficialProviderPlugin,
  type PluginSnapshot,
  type PluginSummary,
} from "@/features/plugins/pluginInstaller";
import { CMD, EVT, cmd, on } from "@/lib/tauri";
import { t } from "@/i18n";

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

export interface AvailablePluginUpdate {
  plugin: PluginSummary;
  official: OfficialProviderPlugin;
}

/** 列出已安装且官方插件目录有更高版本、且未被忽略该版本的官方 JS 插件。 */
export function computeAvailablePluginUpdates(
  snapshot: PluginSnapshot | undefined,
  officialPlugins: readonly OfficialProviderPlugin[] | undefined,
  ignoredVersions?: Record<string, string>,
): AvailablePluginUpdate[] {
  if (!snapshot || !officialPlugins?.length) return [];
  const results: AvailablePluginUpdate[] = [];
  for (const plugin of snapshot.plugins) {
    if (plugin.runtimeKind === "model-pack") continue;
    const official = officialPlugins.find((entry) => entry.id === plugin.id);
    if (!official) continue;
    if (!isNewerModelVersion(official.version, plugin.version)) continue;
    if (ignoredVersions?.[plugin.id] === official.version) continue;
    results.push({ plugin, official });
  }
  return results;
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
 * 装好一个模型包；已装好的跳过，清单已装但权重没下完的续传（后端按 Range 接着下）。
 * update 时一律重装官方清单包，用于目录里有更新版本的情况。
 */
export async function installLocalPack(id: string, update = false): Promise<void> {
  const snapshot = await cmd<PluginSnapshot>(CMD.listProviderPlugins);
  const installed = snapshot.plugins.find((plugin) => plugin.id === id);
  if (installed?.modelPack?.state === "ready" && !update) return;
  if (installed?.modelPack && !update) await cmd<PluginSnapshot>(CMD.downloadProviderModelPack, { pluginId: id });
  else await cmd<PluginSnapshot>(CMD.installOfficialModelPack, { packId: id });
  await refreshPluginConsumers();
}

/** 同时下载的模型包上限，超出的排队，有空位时按点击顺序开始。 */
export const MAX_PARALLEL_DOWNLOADS = 3;

const without = <T,>(list: readonly T[], ...ids: readonly T[]) => list.filter((item) => !ids.includes(item));

interface LocalModelsState {
  snapshot?: PluginSnapshot;
  /** 官方模型目录。 */
  packs?: OfficialModelPack[];
  /** 这个窗口已经联网刷新过官方目录；之前的 packs 可能是本次运行早先读到的。 */
  packsFresh: boolean;
  /** 官方 JS 插件目录。 */
  officialPlugins?: OfficialProviderPlugin[];
  /** 这个窗口已经联网刷新过官方插件目录。 */
  officialPluginsFresh: boolean;
  /** 正在下载安装的官方 JS 插件 ID。 */
  installingPlugins: readonly string[];
  /** 读官方插件目录失败；只有重新读目录才会清掉。 */
  officialPluginsError: string;
  /** 各官方插件最近一次安装/更新失败的原因。 */
  pluginInstallErrors: Record<string, string>;
  downloaded: Record<string, number>;
  /** 正在下载或排队等待的包；没有时为空。同时下载的不超过 MAX_PARALLEL_DOWNLOADS 个。 */
  installing: readonly string[];
  /** 正在执行「更新」的包 ID（用于下载中途保留在更新弹窗内）。 */
  updatingIds: readonly string[];
  /** installing 里已经开始下载的包；其余在排队。 */
  activeInstallingIds: readonly string[];
  /** 正在执行暂停或取消的包 ID。 */
  cancellingIds: readonly string[];
  /** 读插件快照失败；下一次读到快照时清掉。 */
  loadError: string;
  /** 读官方模型目录失败；只有重新读目录才会清掉。 */
  packsError: string;
  /** 各包最近一次下载失败的原因，重新下载时清掉。 */
  installErrors: Record<string, string>;
  /** 读插件快照、模型目录并订阅进度；目录先用本次运行读到过的，再联网刷新一次。重复调用只刷新快照。 */
  load: () => Promise<void>;
  /** 读插件快照并拉取官方插件目录。 */
  loadOfficialPlugins: () => Promise<void>;
  /** 强制联网刷新官方插件目录（用于手动检查更新与重试）。 */
  reloadOfficialPlugins: () => Promise<OfficialProviderPlugin[]>;
  /** 收到后端后台检查推送的新插件目录时写入状态。 */
  applyOfficialPlugins: (plugins: OfficialProviderPlugin[]) => void;
  /** 安装或更新官方 JS 插件。 */
  installOfficialPlugin: (id: string) => Promise<boolean>;
  /** 仅读取本地插件快照与后端已缓存目录，不发网络请求。 */
  hydrateCached: () => Promise<void>;
  /** 强制联网刷新官方模型目录并同步插件快照（用于手动「检查更新」）。 */
  reloadCatalog: () => Promise<OfficialModelPack[]>;
  /** 收到后端后台检查推送的新目录时写入状态。 */
  applyCatalog: (packs: OfficialModelPack[]) => void;
  /** 只刷新插件快照。 */
  refresh: () => Promise<void>;
  install: (ids: readonly string[], update?: boolean) => Promise<void>;
  /** 暂停下载并保留已下载断点，后续可继续下载；还在排队的直接移出队列。 */
  pause: (id: string) => Promise<void>;
  /** 取消下载并清理未完成的临时文件；还在排队的直接移出队列。 */
  cancel: (id: string) => Promise<void>;
}

let subscribed = false;
let pollTimer = 0;
/** 排队等待开始的下载，按点击顺序。 */
let queue: Array<{ id: string; update: boolean; done: () => void }> = [];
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
    if (EVT.pluginRegistryChanged) {
      void on(EVT.pluginRegistryChanged, () => {
        void refresh().catch(() => undefined);
      }).catch(() => undefined);
    }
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
      set({ loadError: t("models.local.loadPluginsFailed", { reason: String(reason) }) });
    }
    if (!get().packs) {
      try {
        const cached = await cmd<OfficialModelPack[] | null>(CMD.cachedOfficialModelPacks);
        if (Array.isArray(cached)) set({ packs: cached });
      } catch {
        /* 仅缓存读取，失败不报错 */
      }
    }
    if (!get().officialPlugins) {
      try {
        const cached = await cmd<OfficialProviderPlugin[] | null>(CMD.cachedOfficialProviderPlugins);
        if (Array.isArray(cached)) set({ officialPlugins: cached });
      } catch {
        /* 仅缓存读取，失败不报错 */
      }
    }
  };
  const stopDownload = async (id: string, deletePartial: boolean) => {
    const { installing, activeInstallingIds } = get();
    if (installing.includes(id) && !activeInstallingIds.includes(id)) {
      // 还在排队，没向后端发起过下载：移出队列即可。
      queue.find((job) => job.id === id)?.done();
      queue = queue.filter((job) => job.id !== id);
      set((state) => ({ installing: without(state.installing, id), updatingIds: without(state.updatingIds, id) }));
      return;
    }
    set((state) => {
      const { [id]: _, ...errors } = state.installErrors;
      return { cancellingIds: [...state.cancellingIds, id], installErrors: errors };
    });
    try {
      await cmd<boolean>(CMD.cancelProviderModelDownload, { pluginId: id, deletePartial });
      if (deletePartial) {
        set((state) => {
          const { [id]: _, ...rest } = state.downloaded;
          return { downloaded: rest };
        });
      }
      if (get().installing.length === 0) {
        await refresh().catch(() => undefined);
      }
    } catch (reason) {
      set((state) => ({
        installErrors: {
          ...state.installErrors,
          [id]: deletePartial
            ? t("models.local.cancelDownloadFailed", { reason: String(reason) })
            : t("models.local.pauseDownloadFailed", { reason: String(reason) }),
        },
      }));
    } finally {
      set((state) => ({ cancellingIds: without(state.cancellingIds, id) }));
    }
  };
  /** 一个包下完（成功、失败、暂停、取消都算）：腾出位置，让排队的接着开始。 */
  const finish = (id: string) => {
    set((state) => ({
      installing: without(state.installing, id),
      updatingIds: without(state.updatingIds, id),
      activeInstallingIds: without(state.activeInstallingIds, id),
    }));
    pump();
  };
  const run = async ({ id, update, done }: (typeof queue)[number]) => {
    try {
      await installLocalPack(id, update);
    } catch (reason) {
      set((state) => ({ installErrors: { ...state.installErrors, [id]: t("models.local.downloadFailed", { reason: String(reason) }) } }));
    }
    await refresh().catch(() => undefined);
    finish(id);
    done();
  };
  const pump = () => {
    while (get().activeInstallingIds.length < MAX_PARALLEL_DOWNLOADS && queue.length > 0) {
      const job = queue.shift()!;
      set((state) => ({ activeInstallingIds: [...state.activeInstallingIds, job.id] }));
      void run(job);
    }
  };
  return {
    downloaded: {},
    packsFresh: false,
    officialPluginsFresh: false,
    installingPlugins: [],
    officialPluginsError: "",
    pluginInstallErrors: {},
    installing: [],
    updatingIds: [],
    activeInstallingIds: [],
    cancellingIds: [],
    installErrors: {},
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
        set({ packsError: t("models.local.loadOfficialPacksFailed", { reason: String(reason) }) });
      }
    },
    loadOfficialPlugins: async () => {
      await hydrateCached();
      if (get().officialPluginsFresh) return;
      try {
        const plugins = await cmd<OfficialProviderPlugin[]>(CMD.listOfficialProviderPlugins);
        set({
          officialPlugins: Array.isArray(plugins) ? plugins : [],
          officialPluginsFresh: true,
          officialPluginsError: "",
        });
      } catch (reason) {
        set({ officialPluginsError: t("models.local.loadOfficialPluginsFailed", { reason: String(reason) }) });
      }
    },
    reloadOfficialPlugins: async () => {
      await refresh().catch(() => undefined);
      const plugins = await cmd<OfficialProviderPlugin[]>(CMD.listOfficialProviderPlugins);
      if (Array.isArray(plugins)) {
        set({ officialPlugins: plugins, officialPluginsFresh: true, officialPluginsError: "" });
        return plugins;
      }
      return get().officialPlugins ?? [];
    },
    applyOfficialPlugins: (plugins) => {
      set({ officialPlugins: plugins, officialPluginsFresh: true, officialPluginsError: "" });
      void refresh().catch(() => undefined);
    },
    installOfficialPlugin: async (id) => {
      if (get().installingPlugins.includes(id)) return false;
      set((state) => {
        const { [id]: _, ...rest } = state.pluginInstallErrors;
        return { installingPlugins: [...state.installingPlugins, id], pluginInstallErrors: rest };
      });
      try {
        const snapshot = await cmd<PluginSnapshot>(CMD.installOfficialProviderPlugin, { pluginId: id });
        set({ snapshot, loadError: "" });
        await refreshPluginConsumers();
        return true;
      } catch (reason) {
        set((state) => ({
          pluginInstallErrors: { ...state.pluginInstallErrors, [id]: t("models.local.installFailed", { reason: String(reason) }) },
        }));
        return false;
      } finally {
        set((state) => ({ installingPlugins: without(state.installingPlugins, id) }));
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
    install: async (ids, update = false) => {
      const fresh = ids.filter((id) => !get().installing.includes(id));
      if (fresh.length === 0) return;
      ensureProgressSubscribed();
      // 上一轮留下的字节数不能当作这一轮的进度，否则重下或更新时进度条一开始就是满的。
      set((state) => ({
        installing: [...state.installing, ...fresh],
        updatingIds: update ? [...state.updatingIds, ...fresh] : state.updatingIds,
        installErrors: Object.fromEntries(Object.entries(state.installErrors).filter(([id]) => !fresh.includes(id))),
        downloaded: Object.fromEntries(Object.entries(state.downloaded).filter(([id]) => !fresh.includes(id))),
      }));
      const finished = fresh.map((id) => new Promise<void>((done) => queue.push({ id, update, done })));
      pump();
      await Promise.all(finished);
    },
    pause: (id) => stopDownload(id, false),
    cancel: (id) => stopDownload(id, true),
  };
});

/** 这几个包合计的下载进度：已就绪的按全量计，其余按最近一次进度事件计。 */
export function useLocalModelProgress(ids: readonly string[]) {
  const { snapshot, packs, downloaded, installing, installErrors } = useLocalModels(
    useShallow((s) => ({
      snapshot: s.snapshot,
      packs: s.packs,
      downloaded: s.downloaded,
      installing: s.installing,
      installErrors: s.installErrors,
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
    /** 目录已读到，但里面没有其中某个还没装过的包；装过清单的不需要目录也能续传。 */
    unavailable: Boolean(packs) && ids.some((id, index) => !wanted[index] && !packState(snapshot, id)),
    installError: ids.map((id) => installErrors[id]).find(Boolean) ?? "",
    total,
    done,
  };
}
