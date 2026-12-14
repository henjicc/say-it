import { create } from "zustand";
import { useShallow } from "zustand/react/shallow";
import { t } from "@/i18n";
import {
  computeAvailableModelUpdates,
  computeAvailablePluginUpdates,
  useLocalModels,
  type AvailableModelUpdate,
  type AvailablePluginUpdate,
} from "@/features/models/localModels";
import type { OfficialModelPack, OfficialProviderPlugin } from "@/features/plugins/pluginInstaller";
import {
  CMD,
  EVT,
  cmd,
  cmdSilent,
  on,
  type AvailableUpdate,
  type UpdaterChannel,
  type UpdaterSnapshot,
} from "@/lib/tauri";

export interface UnifiedUpdateSummary {
  /** 可提醒的软件更新（已排除被忽略版本，包含可下载与已就绪）。 */
  appUpdate: AvailableUpdate | null;
  /** 可提醒的本地模型更新（仅已安装且有更高目录版本、且未忽略该版本，以及正在更新下载中的项）。 */
  modelUpdates: AvailableModelUpdate[];
  /** 可提醒的官方 JS 插件更新（仅已安装且有更高目录版本、且未忽略该版本）。 */
  pluginUpdates: AvailablePluginUpdate[];
  /** 用于去重浮卡展示的稳定签名；无可用更新时为空字符串。 */
  signature: string;
  /** 是否存在任意未忽略的软件、本地模型或官方插件更新。 */
  hasAny: boolean;
}

export function buildUnifiedUpdateSummary(
  updaterSnapshot: UpdaterSnapshot | null,
  modelUpdates: AvailableModelUpdate[],
  pluginUpdates: AvailablePluginUpdate[] = [],
): UnifiedUpdateSummary {
  const available = updaterSnapshot?.available ?? null;
  const appUpdate =
    available
    && (updaterSnapshot?.phase === "available" || updaterSnapshot?.phase === "ready")
    && updaterSnapshot.ignoredVersion !== available.version
      ? available
      : null;

  const parts: string[] = [];
  if (appUpdate) parts.push(`app:${appUpdate.version}`);
  if (modelUpdates.length > 0) {
    const modelSig = [...modelUpdates]
      .map((item) => `${item.plugin.id}@${item.pack.version}`)
      .sort()
      .join(",");
    parts.push(`models:${modelSig}`);
  }
  if (pluginUpdates.length > 0) {
    const pluginSig = [...pluginUpdates]
      .map((item) => `${item.plugin.id}@${item.official.version}`)
      .sort()
      .join(",");
    parts.push(`plugins:${pluginSig}`);
  }
  return {
    appUpdate,
    modelUpdates,
    pluginUpdates,
    signature: parts.join("|"),
    hasAny: parts.length > 0,
  };
}

export function useAvailableUpdates(): UnifiedUpdateSummary {
  const updaterSnapshot = useUpdaterStore((s) => s.snapshot);
  const { localSnapshot, packs, officialPlugins, updatingIds } = useLocalModels(
    useShallow((s) => ({
      localSnapshot: s.snapshot,
      packs: s.packs,
      officialPlugins: s.officialPlugins,
      updatingIds: s.updatingIds,
    })),
  );
  const modelUpdates = computeAvailableModelUpdates(
    localSnapshot,
    packs,
    updaterSnapshot?.ignoredModelVersions,
    updatingIds,
  );
  const pluginUpdates = computeAvailablePluginUpdates(
    localSnapshot,
    officialPlugins,
    updaterSnapshot?.ignoredModelVersions,
  );
  return buildUnifiedUpdateSummary(updaterSnapshot, modelUpdates, pluginUpdates);
}

interface UpdaterStoreState {
  snapshot: UpdaterSnapshot | null;
  modalOpen: boolean;
  dismissedSignature: string | null;
  busyAction: string | null;
  actionError: string | null;
  catalogCheckError: string | null;
  applySnapshot: (snapshot: UpdaterSnapshot) => void;
  refresh: () => Promise<UpdaterSnapshot | null>;
  checkForUpdates: (manual?: boolean) => Promise<UpdaterSnapshot | null>;
  downloadUpdate: () => Promise<void>;
  cancelDownload: () => Promise<void>;
  installUpdate: () => Promise<void>;
  revealFile: () => Promise<void>;
  setAutoCheck: (autoCheck: boolean) => Promise<void>;
  setChannel: (channel: UpdaterChannel) => Promise<void>;
  ignoreVersion: (version: string) => Promise<void>;
  ignoreModelVersion: (packId: string, version: string) => Promise<void>;
  dismissFloatingCard: (signature: string) => void;
  openModal: () => void;
  closeModal: () => void;
}

export const useUpdaterStore = create<UpdaterStoreState>((set, get) => ({
  snapshot: null,
  modalOpen: false,
  dismissedSignature: null,
  busyAction: null,
  actionError: null,
  catalogCheckError: null,

  applySnapshot: (snapshot) => {
    set((prev) => ({
      snapshot,
      actionError: snapshot.phase === "error" ? prev.actionError : null,
    }));
  },

  refresh: async () => {
    try {
      const snapshot = await cmd<UpdaterSnapshot>(CMD.getUpdaterStatus);
      get().applySnapshot(snapshot);
      return snapshot;
    } catch {
      return null;
    }
  },

  checkForUpdates: async (manual = true) => {
    set({ actionError: null, catalogCheckError: null });
    try {
      const catalogErrors: string[] = [];
      const [snapshot] = await Promise.all([
        cmd<UpdaterSnapshot>(CMD.checkForUpdates, { manual }),
        manual
          ? useLocalModels.getState().reloadCatalog().catch((error) => {
              catalogErrors.push(t("common.updater.checkModelsFailed", { error: String(error) }));
              return null;
            })
          : Promise.resolve(null),
        manual
          ? useLocalModels.getState().reloadOfficialPlugins().catch((error) => {
              catalogErrors.push(t("common.updater.checkPluginsFailed", { error: String(error) }));
              return null;
            })
          : Promise.resolve(null),
      ]);
      get().applySnapshot(snapshot);
      set({ catalogCheckError: catalogErrors.length > 0 ? catalogErrors.join(t("common.semicolonSep")) : null });
      if (manual) {
        const local = useLocalModels.getState();
        const modelUpdates = computeAvailableModelUpdates(
          local.snapshot,
          local.packs,
          snapshot.ignoredModelVersions,
          local.updatingIds,
        );
        const pluginUpdates = computeAvailablePluginUpdates(
          local.snapshot,
          local.officialPlugins,
          snapshot.ignoredModelVersions,
        );
        const summary = buildUnifiedUpdateSummary(snapshot, modelUpdates, pluginUpdates);
        if (summary.hasAny) {
          set({
            modalOpen: true,
            dismissedSignature: summary.signature,
          });
          void cmdSilent(CMD.dismissAppUpdatePrompt, { version: summary.signature });
        }
      }
      return snapshot;
    } catch (error) {
      set({ actionError: String(error) });
      return null;
    }
  },

  downloadUpdate: async () => {
    set({ actionError: null });
    try {
      const snapshot = await cmd<UpdaterSnapshot>(CMD.downloadAppUpdate);
      get().applySnapshot(snapshot);
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  cancelDownload: async () => {
    set({ actionError: null });
    try {
      const snapshot = await cmd<UpdaterSnapshot>(CMD.cancelAppUpdateDownload);
      get().applySnapshot(snapshot);
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  installUpdate: async () => {
    set({ busyAction: "installing", actionError: null });
    try {
      await cmd(CMD.installAppUpdate);
    } catch (error) {
      set({ actionError: String(error) });
    } finally {
      set({ busyAction: null });
    }
  },

  revealFile: async () => {
    set({ actionError: null });
    try {
      await cmd(CMD.revealAppUpdateFile);
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  setAutoCheck: async (autoCheck) => {
    set({ actionError: null });
    try {
      await cmd(CMD.updateAppSettings, { domain: "updater", value: { autoCheck } });
      await get().refresh();
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  setChannel: async (channel) => {
    const current = get().snapshot;
    if (current) {
      if (current.phase === "downloading" || current.phase === "verifying" || current.phase === "checking") {
        return;
      }
      if (current.effectiveChannel === channel && current.channelPreference === channel) {
        return;
      }
    }
    set({ actionError: null });
    try {
      await cmd(CMD.updateAppSettings, {
        domain: "updater",
        value: { channel, ignoredVersion: null },
      });
      await get().checkForUpdates(false);
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  ignoreVersion: async (version) => {
    set({ actionError: null });
    try {
      await cmd(CMD.updateAppSettings, {
        domain: "updater",
        value: { ignoredVersion: version },
      });
      const next = await get().refresh();
      const local = useLocalModels.getState();
      const remainingModels = computeAvailableModelUpdates(
        local.snapshot,
        local.packs,
        next?.ignoredModelVersions,
        local.updatingIds,
      );
      const remainingPlugins = computeAvailablePluginUpdates(
        local.snapshot,
        local.officialPlugins,
        next?.ignoredModelVersions,
      );
      if (remainingModels.length === 0 && remainingPlugins.length === 0) {
        set({ modalOpen: false });
      }
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  ignoreModelVersion: async (packId, version) => {
    let nextIgnored: Record<string, string> = {};
    // 同步乐观合并，避免连续快速忽略多个模型时后者读取旧快照覆盖前者。
    set((prev) => {
      nextIgnored = { ...(prev.snapshot?.ignoredModelVersions ?? {}), [packId]: version };
      return {
        actionError: null,
        snapshot: prev.snapshot
          ? { ...prev.snapshot, ignoredModelVersions: nextIgnored }
          : prev.snapshot,
      };
    });
    try {
      await cmd(CMD.updateAppSettings, {
        domain: "updater",
        value: { ignoredModelVersions: nextIgnored },
      });
      const next = await get().refresh();
      const local = useLocalModels.getState();
      const remainingModels = computeAvailableModelUpdates(
        local.snapshot,
        local.packs,
        next?.ignoredModelVersions ?? nextIgnored,
        local.updatingIds,
      );
      const remainingPlugins = computeAvailablePluginUpdates(
        local.snapshot,
        local.officialPlugins,
        next?.ignoredModelVersions ?? nextIgnored,
      );
      const summary = buildUnifiedUpdateSummary(next ?? get().snapshot, remainingModels, remainingPlugins);
      if (!summary.hasAny) {
        set({ modalOpen: false });
      }
    } catch (error) {
      set({ actionError: String(error) });
      await get().refresh();
    }
  },

  dismissFloatingCard: (signature) => {
    set({ dismissedSignature: signature });
    if (signature) {
      void cmdSilent(CMD.dismissAppUpdatePrompt, { version: signature });
    }
  },

  openModal: () => {
    const snapshot = get().snapshot;
    const local = useLocalModels.getState();
    const modelUpdates = computeAvailableModelUpdates(
      local.snapshot,
      local.packs,
      snapshot?.ignoredModelVersions,
      local.updatingIds,
    );
    const pluginUpdates = computeAvailablePluginUpdates(
      local.snapshot,
      local.officialPlugins,
      snapshot?.ignoredModelVersions,
    );
    const summary = buildUnifiedUpdateSummary(snapshot, modelUpdates, pluginUpdates);
    set({
      modalOpen: true,
      actionError: null,
      dismissedSignature: summary.signature || get().dismissedSignature,
    });
    if (summary.signature) {
      void cmdSilent(CMD.dismissAppUpdatePrompt, { version: summary.signature });
    }
  },

  closeModal: () => {
    set({ modalOpen: false });
  },
}));

export async function subscribeUpdaterEvents(): Promise<() => void> {
  const results = await Promise.allSettled([
    on<UpdaterSnapshot>(EVT.updaterStateChanged, (snapshot) => {
      useUpdaterStore.getState().applySnapshot(snapshot);
    }),
    on<OfficialModelPack[]>(EVT.officialModelCatalogUpdated, (packs) => {
      if (Array.isArray(packs)) {
        useLocalModels.getState().applyCatalog(packs);
      }
    }),
    on<OfficialProviderPlugin[]>(EVT.officialPluginCatalogUpdated, (plugins) => {
      if (Array.isArray(plugins)) {
        useLocalModels.getState().applyOfficialPlugins(plugins);
      }
    }),
  ]);
  const unlisteners: Array<() => void> = [];
  let firstError: unknown = null;
  for (const result of results) {
    if (result.status === "fulfilled") unlisteners.push(result.value);
    else if (firstError === null) firstError = result.reason;
  }
  if (firstError !== null) {
    unlisteners.forEach((stop) => stop());
    throw firstError;
  }
  return () => {
    unlisteners.forEach((stop) => stop());
  };
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function formatUpdateSource(source?: "cnb" | "github" | null): string {
  if (source === "cnb") return t("common.updater.sourceCnb");
  if (source === "github") return "GitHub";
  return "";
}
