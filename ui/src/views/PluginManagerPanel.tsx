import { useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { ChevronDown, Download, LoaderCircle, Pause, Trash2, X } from "lucide-react";
import { Meter } from "@/components/ui/Meter";
import { ProviderIcon } from "@/components/ui/ProviderIcon";
import { InspectorBody, InspectorHeader } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Group } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Modal } from "@/components/ui/Modal";
import { Pill } from "@/components/ui/Pill";
import { Tooltip } from "@/components/ui/Tooltip";
import { Switch } from "@/components/ui/Switch";
import { Tabs } from "@/components/ui/Tabs";
import { cn } from "@/lib/cn";
import {
  refreshPluginConsumers,
  type OfficialModelPack,
  type OfficialProviderPlugin,
  type PluginSnapshot,
  type PluginSummary,
} from "@/features/plugins/pluginInstaller";
import {
  hardwareFit,
  LOCAL_MODEL_NEEDS,
  localModelDescription,
  localModelKind,
  localModelRank,
  LOCAL_MODEL_KINDS,
  recommendedPlan,
  useHardware,
  type HardwareSummary,
  type LocalModelFeature,
  type LocalModelKind,
} from "@/features/models/localModelNeeds";
import { CMD, EVT, cmd, on } from "@/lib/tauri";
import { isNewerModelVersion, useLocalModels } from "@/features/models/localModels";
import { t, useT, type MessageKey } from "@/i18n";
import { usePluginImportStore } from "@/store/usePluginImportStore";
import { notify } from "@/store/useToastStore";

const TRUST_KEY: Record<PluginSummary["trust"], MessageKey> = {
  trusted: "models.plugins.trust.trusted",
  "signed-untrusted": "models.plugins.trust.signedUntrusted",
  "integrity-only": "models.plugins.trust.integrityOnly",
  unsigned: "models.plugins.trust.unsigned",
};

const PERMISSION_KEY: Record<string, MessageKey> = {
  network: "models.plugins.permission.network",
  localNetwork: "models.plugins.permission.localNetwork",
  browserSession: "models.plugins.permission.browserSession",
  cookies: "models.plugins.permission.cookies",
};

const CAPABILITY_KEY: Record<string, MessageKey> = {
  asr: "models.plugins.capability.asr",
  llm: "models.plugins.capability.llm",
  translation: "models.plugins.capability.translation",
  "speech-translation": "models.plugins.capability.speechTranslation",
  ocr: "models.plugins.capability.ocr",
  customization: "models.plugins.capability.customization",
};

const MODEL_STATE_KEY: Record<string, MessageKey> = {
  superseded: "models.plugins.state.superseded",
  pending: "models.plugins.state.pending",
  partial: "models.plugins.state.partial",
  corrupt: "models.plugins.state.corrupt",
  downloading: "models.plugins.state.downloading",
};

function formatVersion(version?: string) {
  const trimmed = version?.trim();
  if (!trimmed) return "";
  return /^v/i.test(trimmed) ? trimmed : `v${trimmed}`;
}

function formatMb(mb: number) {
  return mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${mb} MB`;
}

function formatBytes(value: number) {
  if (value >= 1024 ** 3) return `${(value / 1024 ** 3).toFixed(1)} GB`;
  if (value >= 1024 ** 2) return `${(value / 1024 ** 2).toFixed(1)} MB`;
  return `${Math.max(0, value / 1024).toFixed(1)} KB`;
}

type ModelMode = "off" | "on_demand" | "pinned";

interface PendingRelease {
  plugin: PluginSummary;
  targetMode: "off" | "on_demand";
}

function modelMode(plugin: PluginSummary): ModelMode {
  if (!plugin.enabled) return "off";
  return plugin.modelPack?.keepLoaded ? "pinned" : "on_demand";
}

/**
 * 插件与模型包的各项操作；快照和模型下载状态在 useLocalModels 里，与引导共用，
 * 下载期间切走再回来也能接上进度。withOfficialCatalog 时同时读取官方模型目录。
 */
function usePluginManager(
  withOfficialCatalog: "models" | "plugins" | false,
  onConfigureProvider?: (providerId: string) => void,
) {
  const snapshot = useLocalModels((state) => state.snapshot);
  const loadError = useLocalModels((state) => state.loadError);
  const packsError = useLocalModels((state) => state.packsError);
  const officialPacks = useLocalModels((state) => state.packs);
  const downloaded = useLocalModels((state) => state.downloaded);
  const installing = useLocalModels((state) => state.installing);
  const updatingIds = useLocalModels((state) => state.updatingIds);
  const activeInstallingIds = useLocalModels((state) => state.activeInstallingIds);
  const cancellingIds = useLocalModels((state) => state.cancellingIds);
  const installErrors = useLocalModels((state) => state.installErrors);
  const installPacks = useLocalModels((state) => state.install);
  const pausePack = useLocalModels((state) => state.pause);
  const cancelPack = useLocalModels((state) => state.cancel);
  const [busyPluginId, setBusyPluginId] = useState("");
  const [scanning, setScanning] = useState(false);
  const [pendingUninstall, setPendingUninstall] = useState<PluginSummary>();
  const [pendingRelease, setPendingRelease] = useState<PendingRelease>();
  /** 启用、常驻、卸载失败的原因，显示在对应那一行下面；下载失败在 installErrors 里。 */
  const [rowErrors, setRowErrors] = useState<Record<string, string>>({});
  const enqueueImport = usePluginImportStore((state) => state.enqueue);
  const setSnapshot = (next: PluginSnapshot) => useLocalModels.setState({ snapshot: next });
  const officialPlugins = useLocalModels((state) => state.officialPlugins);
  const officialPluginsError = useLocalModels((state) => state.officialPluginsError);
  const installingPlugins = useLocalModels((state) => state.installingPlugins);
  const pluginInstallErrors = useLocalModels((state) => state.pluginInstallErrors);
  const { refresh, load, loadOfficialPlugins, reloadOfficialPlugins, installOfficialPlugin } = useLocalModels.getState();
  const loadSnapshot = withOfficialCatalog === "models"
    ? load
    : withOfficialCatalog === "plugins"
      ? loadOfficialPlugins
      : refresh;

  const clearRowError = (id: string) => setRowErrors(({ [id]: _, ...rest }) => rest);
  const failRow = (id: string, error: unknown) => setRowErrors((current) => ({ ...current, [id]: String(error) }));

  useEffect(() => {
    void loadSnapshot().catch((error) => useLocalModels.setState({ loadError: t("models.local.loadPluginsFailed", { reason: String(error) }) }));
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void on(EVT.pluginRegistryChanged, () => {
      if (disposed) return;
      void refresh().catch((error) => notify(t("models.local.refreshPluginsFailed", { reason: String(error) }), "err"));
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch((error) => console.error("订阅插件注册表变化失败", error));
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const reload = async () => {
    // 重新扫描会对已安装文件逐个复核 SHA256，模型包动辄数百 MB，耗时以秒计，按钮在此期间显示进行中。
    if (scanning) return;
    setScanning(true);
    setRowErrors({});
    useLocalModels.setState({ installErrors: {} });
    try {
      setSnapshot(await cmd<PluginSnapshot>(CMD.reloadProviderPlugins));
      await refreshPluginConsumers();
      await refresh();
      notify(t("models.plugins.rescanned"));
    } catch (error) {
      notify(t("models.plugins.rescanFailed", { reason: String(error) }), "err");
    } finally {
      setScanning(false);
    }
  };

  /** 这一行的下载进度（0～1）；没有在下载时为空。 */
  const downloadProgress = (id: string, totalBytes: number): number | undefined => {
    const pack = snapshot?.plugins.find((plugin) => plugin.id === id)?.modelPack;
    if (!installing.includes(id) && pack?.state !== "downloading") return undefined;
    // 更新已就绪模型在拉清单准备阶段不回退读旧版字节数，避免进度条瞬间跳满再回落。
    const skipSnapshotFallback = updatingIds.includes(id) || pack?.state === "ready";
    const done = downloaded[id] ?? (skipSnapshotFallback ? 0 : (pack?.downloadedBytes ?? pack?.readyBytes ?? 0));
    return totalBytes ? Math.min(1, done / totalBytes) : 0;
  };
  const isQueuedDownload = (id: string): boolean => {
    const pack = snapshot?.plugins.find((plugin) => plugin.id === id)?.modelPack;
    return installing.includes(id) && !activeInstallingIds.includes(id) && pack?.state !== "downloading";
  };

  const install = async () => {
    const selected = await open({
      multiple: false,
      title: t("models.plugins.selectPackageTitle"),
      filters: [{ name: t("models.plugins.packageFilterName"), extensions: ["sayit"] }],
    });
    if (typeof selected === "string") enqueueImport([selected]);
  };

  const setEnabled = async (plugin: PluginSummary, enabled: boolean) => {
    setBusyPluginId(plugin.id);
    clearRowError(plugin.id);
    try {
      const next = await cmd<PluginSnapshot>(CMD.setProviderPluginEnabled, { pluginId: plugin.id, enabled });
      setSnapshot(next);
      await refreshPluginConsumers();
    } catch (error) {
      failRow(plugin.id, t("models.plugins.updateStatusFailed", { reason: String(error) }));
    } finally {
      setBusyPluginId("");
    }
  };

  const setMode = async (plugin: PluginSummary, nextMode: ModelMode) => {
    const pack = plugin.modelPack;
    if (!pack) return;
    if (nextMode !== "pinned" && pack.keepLoaded && plugin.enabled) {
      setPendingRelease({ plugin, targetMode: nextMode });
      return;
    }

    setBusyPluginId(plugin.id);
    clearRowError(plugin.id);
    let consumersDirty = false;
    try {
      if (nextMode === "off") {
        if (pack.keepLoaded) {
          setSnapshot(await cmd<PluginSnapshot>(CMD.setProviderModelKeepLoaded, { pluginId: plugin.id, keepLoaded: false, releaseNow: false }));
        }
        if (plugin.enabled) {
          setSnapshot(await cmd<PluginSnapshot>(CMD.setProviderPluginEnabled, { pluginId: plugin.id, enabled: false }));
          consumersDirty = true;
        }
      } else if (nextMode === "on_demand") {
        if (pack.keepLoaded) {
          setSnapshot(await cmd<PluginSnapshot>(CMD.setProviderModelKeepLoaded, { pluginId: plugin.id, keepLoaded: false, releaseNow: false }));
        }
        if (!plugin.enabled) {
          setSnapshot(await cmd<PluginSnapshot>(CMD.setProviderPluginEnabled, { pluginId: plugin.id, enabled: true }));
          consumersDirty = true;
        }
      } else {
        if (!plugin.enabled) {
          setSnapshot(await cmd<PluginSnapshot>(CMD.setProviderPluginEnabled, { pluginId: plugin.id, enabled: true }));
          consumersDirty = true;
        }
        if (!pack.keepLoaded) {
          setSnapshot(await cmd<PluginSnapshot>(CMD.setProviderModelKeepLoaded, { pluginId: plugin.id, keepLoaded: true, releaseNow: false }));
        }
      }
      if (consumersDirty) await refreshPluginConsumers();
    } catch (error) {
      if (consumersDirty) await refreshPluginConsumers();
      failRow(
        plugin.id,
        nextMode === "pinned"
          ? t("models.plugins.updateResidencyFailed", { reason: String(error) })
          : t("models.plugins.updateStatusFailed", { reason: String(error) }),
      );
    } finally {
      setBusyPluginId("");
    }
  };

  const confirmRelease = async (pending: PendingRelease, releaseNow = false) => {
    setBusyPluginId(pending.plugin.id);
    clearRowError(pending.plugin.id);
    try {
      setSnapshot(await cmd<PluginSnapshot>(CMD.setProviderModelKeepLoaded, {
        pluginId: pending.plugin.id,
        keepLoaded: false,
        releaseNow,
      }));
      if (pending.targetMode === "off" && pending.plugin.enabled) {
        setSnapshot(await cmd<PluginSnapshot>(CMD.setProviderPluginEnabled, {
          pluginId: pending.plugin.id,
          enabled: false,
        }));
        await refreshPluginConsumers();
      }
      setPendingRelease(undefined);
    } catch (error) {
      failRow(pending.plugin.id, t("models.plugins.updateResidencyFailed", { reason: String(error) }));
    } finally {
      setBusyPluginId("");
    }
  };

  const uninstall = async (plugin: PluginSummary) => {
    setBusyPluginId(plugin.id);
    clearRowError(plugin.id);
    try {
      setSnapshot(await cmd<PluginSnapshot>(CMD.uninstallProviderPlugin, { pluginId: plugin.id }));
      await refreshPluginConsumers();
      await refresh();
    } catch (error) {
      failRow(plugin.id, t("models.plugins.uninstallFailed", { reason: String(error) }));
      await refresh();
    } finally {
      setBusyPluginId("");
      setPendingUninstall(undefined);
    }
  };

  const installOfficialJsPlugin = async (id: string, name: string, isUpdate = false) => {
    clearRowError(id);
    const ok = await installOfficialPlugin(id);
    if (ok) {
      if (isUpdate) {
        notify(t("models.plugins.updatedToast", { name }));
        return;
      }
      const installed = useLocalModels.getState().snapshot?.plugins.find((entry) => entry.id === id);
      const providerId = installed?.providerId || id;
      if (onConfigureProvider) {
        notify(t("models.plugins.installedConfigureToast", { name }), "info", {
          label: t("models.plugins.goConfigure"),
          onClick: () => onConfigureProvider(providerId),
        });
      } else {
        notify(t("models.plugins.installedSourcesToast", { name }));
      }
    }
  };

  return {
    snapshot, loadError, packsError, officialPlugins, officialPluginsError, installingPlugins, busyPluginId, cancellingIds, scanning, rowErrors, officialPacks, pendingUninstall, setPendingUninstall, pendingRelease, setPendingRelease,
    reload, install, setEnabled, setMode, confirmRelease, uninstall, downloadProgress, isQueuedDownload, installOfficialJsPlugin,
    /** 重新扫描会重建模型清单，期间不能发起下载。 */
    downloadBusy: scanning,
    downloadError: (id: string) => installErrors[id],
    pluginInstallError: (id: string) => pluginInstallErrors[id],
    download: (id: string, update = false) => {
      clearRowError(id);
      void installPacks([id], update);
    },
    pause: (id: string) => {
      clearRowError(id);
      void pausePack(id);
    },
    cancel: (id: string) => {
      clearRowError(id);
      void cancelPack(id);
    },
    retryLoad: load,
    retryLoadPlugins: () => void reloadOfficialPlugins().catch((reason) => {
      useLocalModels.setState({ officialPluginsError: t("models.local.loadOfficialPluginsFailed", { reason: String(reason) }) });
    }),
  };
}

type Manager = ReturnType<typeof usePluginManager>;

/** 模型在这台电脑上合不合适：首选的标「推荐」，跑不动的写明原因，其余不出字。 */
function ModelFit({ pluginId, hardware }: { pluginId: string; hardware: HardwareSummary | undefined }) {
  const tr = useT();
  const plan = recommendedPlan(hardware);
  if (plan && (plan.asr === pluginId || plan.polish === pluginId)) return <Pill className="px-2 py-px text-[11px]">{tr("models.plugins.recommended")}</Pill>;
  const fit = hardwareFit(LOCAL_MODEL_NEEDS[pluginId], hardware);
  return fit && !fit.ok ? <span className="text-xs text-[var(--color-warn)]">{fit.text}</span> : null;
}

/** 下载中的进度条与暂停/取消控制，切到别的页面再回来也接得上。 */
function DownloadMeter({ name, progress, totalBytes, busy, onPause, onCancel }: {
  name: string;
  progress: number;
  totalBytes: number;
  busy?: boolean;
  onPause: () => void;
  onCancel: () => void;
}) {
  const tr = useT();
  return (
    <div className="flex items-center gap-2">
      <div className="flex w-52 items-center gap-2.5">
        <Meter value={progress} label={tr("models.plugins.downloadProgressAria", { name })} className="flex-1" />
        <span className="flex-none text-xs tabular-nums text-[var(--color-fg-subtle)]">
          {totalBytes ? `${formatBytes(progress * totalBytes)} / ${formatBytes(totalBytes)}` : tr("models.plugins.preparing")}
        </span>
      </div>
      <div className="flex items-center gap-0.5">
        <Tooltip content={tr("models.plugins.pauseDownload")}>
          <IconButton
            size="sm"
            variant="text"
            title=""
            disabled={busy}
            label={tr("models.plugins.pauseDownloadAria", { name })}
            onClick={onPause}
          >
            <Pause className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
          </IconButton>
        </Tooltip>
        <Tooltip content={tr("models.plugins.cancelDownload")}>
          <IconButton
            size="sm"
            variant="dangerText"
            title=""
            disabled={busy}
            label={tr("models.plugins.cancelDownloadAria", { name })}
            onClick={onCancel}
          >
            <X className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
          </IconButton>
        </Tooltip>
      </div>
    </div>
  );
}

function RowDescription({ text }: { text?: string }) {
  return text ? <p className="mt-1 break-words text-xs leading-relaxed text-[var(--color-fg-subtle)]">{text}</p> : null;
}

function RowError({ text }: { text?: string }) {
  return text ? <p role="alert" className="mt-1 break-words text-xs text-[var(--color-err)]">{text}</p> : null;
}

/** 官方在线插件下载与校验阶段的行内加载反馈，避免体积小但网络慢时界面显得毫无响应。 */
function PluginInstallStatus({ label }: { label: string }) {
  return (
    <div role="status" aria-live="polite" className="mt-2 flex items-center gap-2 text-xs text-[var(--color-accent-text)]">
      <LoaderCircle className="h-3.5 w-3.5 flex-none animate-spin" aria-hidden />
      <span className="flex-none">{label}</span>
      <div className="h-1 max-w-[140px] flex-1 overflow-hidden rounded-full bg-[var(--color-surface-strong)]">
        <span className="block h-full w-2/5 animate-pulse rounded-full bg-[var(--color-accent)]" />
      </div>
    </div>
  );
}

const MODE_ORDER: readonly ModelMode[] = ["off", "on_demand", "pinned"];

/** 支持常驻的本地模型三态分段控制器：将启用与常驻收敛为互斥三态，消除控件粘连与无效组合。 */
function ModelModeControl({ plugin, busy, onSelect }: {
  plugin: PluginSummary;
  busy: boolean;
  onSelect: (mode: ModelMode) => void;
}) {
  const tr = useT();
  const pack = plugin.modelPack!;
  const mode = modelMode(plugin);
  const activeIndex = MODE_ORDER.indexOf(mode);
  const buttonRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const pinDisabled = busy || (!pack.keepLoaded && pack.state !== "ready");
  const options: Array<{ key: ModelMode; label: string; disabled: boolean; tip: string }> = [
    { key: "off", label: tr("models.plugins.modeOff"), disabled: busy, tip: tr("models.plugins.modeOffTip") },
    { key: "on_demand", label: tr("models.plugins.modeOnDemand"), disabled: busy, tip: tr("models.plugins.modeOnDemandTip") },
    {
      key: "pinned",
      label: tr("models.plugins.modePinned"),
      disabled: pinDisabled,
      tip: pack.engine === "sherpa-onnx-punctuation"
        ? tr("models.plugins.modePinnedTipPunct")
        : tr("models.plugins.modePinnedTipDefault"),
    },
  ];

  const handleKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>, index: number) => {
    let step: 1 | -1 | undefined;
    let start = index;
    if (event.key === "ArrowRight") { start = (index + 1) % options.length; step = 1; }
    else if (event.key === "ArrowLeft") { start = (index - 1 + options.length) % options.length; step = -1; }
    else if (event.key === "Home") { start = 0; step = 1; }
    else if (event.key === "End") { start = options.length - 1; step = -1; }
    if (!step) return;

    event.preventDefault();
    for (let offset = 0; offset < options.length; offset += 1) {
      const idx = (start + offset * step + options.length) % options.length;
      const target = options[idx];
      if (target && !target.disabled) {
        if (target.key !== mode) onSelect(target.key);
        window.requestAnimationFrame(() => buttonRefs.current[idx]?.focus());
        return;
      }
    }
  };

  return (
    <div
      role="radiogroup"
      aria-label={tr("models.plugins.runModeAria", { name: plugin.name })}
      className="relative inline-grid h-[28px] flex-none grid-cols-3 items-center rounded-[7px] border border-[var(--color-line-soft)] bg-[var(--color-track)] p-[2px]"
    >
      <span
        aria-hidden
        style={{ transform: `translateX(${activeIndex * 46}px)` }}
        className={cn(
          "pointer-events-none absolute top-[2px] left-[2px] h-[22px] w-[46px] rounded-[5px] transition-[transform,background-color,box-shadow] duration-[var(--dur-base)] ease-[var(--ease-out)]",
          mode === "pinned"
            ? "bg-[var(--color-accent-control)] shadow-[0_1px_3px_color-mix(in_srgb,var(--color-accent-control)_30%,transparent)]"
            : "bg-[var(--color-seg-active)] shadow-[var(--shadow-sm)] ring-1 ring-[var(--color-line)]",
        )}
      />
      {options.map((option, index) => {
        const checked = option.key === mode;
        return (
          <Tooltip key={option.key} content={option.tip}>
            <span className="flex h-[22px] w-[46px]">
              <button
                ref={(node) => { buttonRefs.current[index] = node; }}
                type="button"
                role="radio"
                aria-checked={checked}
                tabIndex={checked ? 0 : -1}
                disabled={option.disabled}
                onClick={() => { if (!option.disabled && option.key !== mode) onSelect(option.key); }}
                onKeyDown={(event) => handleKeyDown(event, index)}
                className={cn(
                  "relative z-10 flex h-full w-full items-center justify-center rounded-[5px] text-xs transition-colors duration-[var(--dur-fast)]",
                  "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                  option.disabled
                    ? "cursor-not-allowed opacity-45"
                    : "cursor-pointer",
                  checked
                    ? mode === "pinned"
                      ? "font-medium text-[var(--color-accent-control-contrast)]"
                      : mode === "off"
                        ? "font-medium text-[var(--color-fg-muted)]"
                        : "font-medium text-[var(--color-fg)]"
                    : "text-[var(--color-fg-subtle)] hover:text-[var(--color-fg)]",
                )}
              >
                {option.label}
              </button>
            </span>
          </Tooltip>
        );
      })}
    </div>
  );
}

/** 已安装的一行：模型包或连接器插件。update 是官方目录里更新的版本。 */
function InstalledRow({ plugin, manager, hardware, update, officialPluginUpdate, description, onConfigure }: {
  plugin: PluginSummary;
  manager: Manager;
  hardware?: HardwareSummary;
  update?: OfficialModelPack;
  officialPluginUpdate?: OfficialProviderPlugin;
  description?: string;
  onConfigure?: () => void;
}) {
  const tr = useT();
  const busy = manager.busyPluginId === plugin.id;
  const pack = plugin.modelPack;
  const totalBytes = update?.sizeBytes ?? pack?.totalBytes ?? 0;
  const progress = pack && manager.downloadProgress(plugin.id, totalBytes);
  const isQueued = Boolean(pack && manager.isQueuedDownload(plugin.id));
  const isDownloading = progress !== undefined;
  const isUpdatingJsPlugin = !pack && manager.installingPlugins.includes(plugin.id);
  const rowBusy = busy || isUpdatingJsPlugin;
  const isPartial = pack?.state === "partial";
  const downloadLabel = isPartial ? tr("models.plugins.resumeDownload") : tr("models.plugins.downloadModel");
  const displayName = plugin.name;
  const listSep = tr("models.common.listSeparator");
  const versionText = formatVersion(plugin.version);
  const updateVersionText = update
    ? formatVersion(update.version)
    : officialPluginUpdate
      ? formatVersion(officialPluginUpdate.version)
      : "";
  const dimmed = !plugin.enabled && pack?.state !== "superseded" && !isDownloading;
  const showModeControl = pack?.state !== "superseded" && !isDownloading && !(pack?.state === "partial" && !pack.keepLoaded);
  const downloadedBytes = pack ? (pack.downloadedBytes ?? pack.readyBytes) : 0;
  return (
    <div className="group/model-row -mx-3 rounded-[var(--radius-sm)] px-3 py-3 transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-row-hover)]">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <div className={cn("min-w-0 flex-1 transition-opacity duration-[var(--dur-fast)]", dimmed && "opacity-55")}>
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            {!pack && (
              <ProviderIcon
                provider={{
                  id: plugin.providerId || plugin.id,
                  providerId: plugin.credentialProviderId,
                  kind: `plugin:${plugin.id}`,
                }}
                className="h-4 w-4"
                fallback={null}
              />
            )}
            <p className="text-[13.5px] font-medium text-[var(--color-fg)]">{displayName}</p>
            {(versionText || updateVersionText) && (
              <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">
                {updateVersionText ? (versionText ? `${versionText} → ${updateVersionText}` : updateVersionText) : versionText}
              </span>
            )}
            {pack?.state === "ready" && <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">{formatBytes(pack.totalBytes)}</span>}
            {plugin.trust !== "trusted" && <span className="text-xs text-[var(--color-warn)]">{tr(TRUST_KEY[plugin.trust])}</span>}
            <ModelFit pluginId={plugin.id} hardware={hardware} />
          </div>
          <RowDescription text={description} />
          {plugin.permissions.length > 0 && (
            <p className="mt-1 text-xs text-[var(--color-fg-subtle)]">
              {tr("models.plugins.permissionsLine", {
                permissions: plugin.permissions.map((permission) => (PERMISSION_KEY[permission] ? tr(PERMISSION_KEY[permission]) : permission)).join(listSep),
              })}
            </p>
          )}
          {pack && pack.state !== "ready" && !isDownloading && (
            <p className="mt-1 text-xs text-[var(--color-fg-subtle)]">
              {MODEL_STATE_KEY[pack.state] ? tr(MODEL_STATE_KEY[pack.state]) : pack.state}
              {pack.state !== "superseded" && ` · ${formatBytes(downloadedBytes)} / ${formatBytes(pack.totalBytes)}`}
            </p>
          )}
        </div>
        <div className="flex items-center gap-1.5">
          {isQueued ? (
            <div className="flex items-center gap-1.5">
              <span className="text-xs text-[var(--color-fg-subtle)]">{tr("models.plugins.queued")}</span>
              <Tooltip content={tr("models.plugins.cancelDownload")}>
                <IconButton
                  size="sm"
                  variant="dangerText"
                  title=""
                  disabled={manager.cancellingIds.includes(plugin.id)}
                  label={tr("models.plugins.cancelDownloadAria", { name: displayName })}
                  onClick={() => manager.cancel(plugin.id)}
                >
                  <X className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                </IconButton>
              </Tooltip>
            </div>
          ) : isDownloading ? (
            <DownloadMeter
              name={displayName}
              progress={progress}
              totalBytes={totalBytes}
              busy={manager.cancellingIds.includes(plugin.id)}
              onPause={() => manager.pause(plugin.id)}
              onCancel={() => manager.cancel(plugin.id)}
            />
          ) : (
            <>
              {update && (
                <Button size="sm" variant="link" aria-label={tr("models.plugins.updateAria", { name: displayName })} disabled={manager.downloadBusy || busy} onClick={() => manager.download(plugin.id, true)}>
                  <Download className="h-3.5 w-3.5" aria-hidden />
                  {tr("models.plugins.update")}
                </Button>
              )}
              {officialPluginUpdate && (
                <Button
                  size="sm"
                  variant="link"
                  aria-label={tr("models.plugins.updateAria", { name: displayName })}
                  disabled={manager.downloadBusy || busy || isUpdatingJsPlugin}
                  onClick={() => void manager.installOfficialJsPlugin(plugin.id, displayName, true)}
                >
                  {isUpdatingJsPlugin
                    ? <LoaderCircle className="h-3.5 w-3.5 animate-spin" aria-hidden />
                    : <Download className="h-3.5 w-3.5" aria-hidden />}
                  {isUpdatingJsPlugin ? tr("models.plugins.updating") : tr("models.plugins.update")}
                </Button>
              )}
              {onConfigure && plugin.enabled && (
                <Button size="sm" variant="text" disabled={rowBusy} onClick={onConfigure}>
                  {tr("models.plugins.configure")}
                </Button>
              )}
              {!update && pack?.downloadable && pack.state !== "ready" && (
                <Button
                  size="sm"
                  variant="link"
                  aria-label={tr(isPartial ? "models.plugins.resumeDownloadAria" : "models.plugins.downloadModelAria", { name: displayName })}
                  disabled={manager.downloadBusy || rowBusy}
                  onClick={() => manager.download(plugin.id)}
                >
                  <Download className="h-3.5 w-3.5" aria-hidden />
                  {downloadLabel}
                </Button>
              )}
              {showModeControl && (
                pack?.residency ? (
                  <ModelModeControl
                    plugin={plugin}
                    busy={rowBusy}
                    onSelect={(nextMode) => void manager.setMode(plugin, nextMode)}
                  />
                ) : (
                  <Switch
                    checked={plugin.enabled}
                    disabled={rowBusy}
                    label={tr("models.plugins.enableAria", { name: displayName })}
                    onChange={(enabled) => void manager.setEnabled(plugin, enabled)}
                  />
                )
              )}
              <IconButton
                size="sm"
                variant="dangerText"
                disabled={rowBusy}
                label={tr("models.plugins.uninstallAria", { name: displayName })}
                className="opacity-45 transition-opacity duration-[var(--dur-fast)] group-hover/model-row:opacity-100 focus-visible:opacity-100"
                onClick={() => manager.setPendingUninstall(plugin)}
              >
                <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              </IconButton>
            </>
          )}
        </div>
      </div>
      {pack?.keepLoaded && pack.residency?.state === "loading" && (
        <p role="status" className="mt-1 text-xs text-[var(--color-fg-subtle)]">{tr("models.plugins.loadingMemory")}</p>
      )}
      {!pack?.keepLoaded && plugin.enabled && pack?.residency?.state === "loading" && (
        <p role="status" className="mt-1 text-xs text-[var(--color-fg-subtle)]">{tr("models.plugins.autoLoadingMemory")}</p>
      )}
      {!pack?.keepLoaded && plugin.enabled && pack?.residency?.state === "loaded" && (
        <p role="status" className="mt-1 text-xs text-[var(--color-fg-subtle)]">{tr("models.plugins.autoStandby")}</p>
      )}
      {!pack?.keepLoaded && plugin.enabled && pack?.residency?.state === "yielded" && (
        <p role="status" className="mt-1 text-xs text-[var(--color-warn)]">{tr("models.plugins.yieldedForOthers")}</p>
      )}
      {pack?.keepLoaded && plugin.enabled && pack.state === "ready" && pack.residency?.state === "unloaded" && (
        <p role="status" className="mt-1 text-xs text-[var(--color-fg-subtle)]">{tr("models.plugins.unusedDeferred")}</p>
      )}
      {pack?.residency?.state === "failed" && (
        <p role="alert" className="mt-1 text-xs text-[var(--color-err)]">{tr("models.plugins.residencyLoadFailed", { error: pack.residency.error ?? "" })}</p>
      )}
      {isUpdatingJsPlugin && <PluginInstallStatus label={tr("models.plugins.updatingPluginStatus")} />}
      <RowError text={manager.rowErrors[plugin.id] ?? manager.downloadError(plugin.id) ?? manager.pluginInstallError(plugin.id)} />
    </div>
  );
}

/** 官方目录里还没安装的一行。 */
function AvailableRow({ pack, manager, hardware, description }: {
  pack: OfficialModelPack;
  manager: Manager;
  hardware?: HardwareSummary;
  description?: string;
}) {
  const tr = useT();
  const progress = manager.downloadProgress(pack.id, pack.sizeBytes);
  const isQueued = manager.isQueuedDownload(pack.id);
  const versionText = formatVersion(pack.version);
  const displayName = pack.name;
  return (
    <div className="-mx-3 rounded-[var(--radius-sm)] px-3 py-3 transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-row-hover)]">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <p className="text-[13.5px] font-medium text-[var(--color-fg)]">{displayName}</p>
            {versionText && <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">{versionText}</span>}
            <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">{formatBytes(pack.sizeBytes)}</span>
            <ModelFit pluginId={pack.id} hardware={hardware} />
          </div>
          <RowDescription text={description} />
        </div>
        {isQueued ? (
          <div className="flex items-center gap-1.5">
            <span className="text-xs text-[var(--color-fg-subtle)]">{tr("models.plugins.queued")}</span>
            <Tooltip content={tr("models.plugins.cancelDownload")}>
              <IconButton
                size="sm"
                variant="dangerText"
                title=""
                disabled={manager.cancellingIds.includes(pack.id)}
                label={tr("models.plugins.cancelDownloadAria", { name: displayName })}
                onClick={() => manager.cancel(pack.id)}
              >
                <X className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              </IconButton>
            </Tooltip>
          </div>
        ) : progress !== undefined
          ? (
            <DownloadMeter
              name={displayName}
              progress={progress}
              totalBytes={pack.sizeBytes}
              busy={manager.cancellingIds.includes(pack.id)}
              onPause={() => manager.pause(pack.id)}
              onCancel={() => manager.cancel(pack.id)}
            />
          )
          : (
            <Button size="sm" variant="link" aria-label={tr("models.plugins.downloadAria", { name: displayName })} disabled={manager.downloadBusy} onClick={() => manager.download(pack.id)}>
              <Download className="h-3.5 w-3.5" aria-hidden />
              {tr("models.plugins.download")}
            </Button>
          )}
      </div>
      <RowError text={manager.downloadError(pack.id)} />
    </div>
  );
}

/** 两页共用的收尾：扫描时发现的坏包，以及卸载确认。 */
function ManagerFooter({ manager }: { manager: Manager }) {
  const tr = useT();
  const { pendingUninstall, pendingRelease, busyPluginId, snapshot } = manager;
  const releaseTitle = pendingRelease?.targetMode === "off"
    ? tr("models.plugins.disableAndUnpinTitle")
    : tr("models.plugins.unpinTitle");
  const releaseName = pendingRelease?.plugin.name ?? "";
  const uninstallName = pendingUninstall?.name ?? "";
  return (
    <>
      {snapshot?.errors.map((error) => (
        <p key={error.path} role="alert" className="break-words text-xs text-[var(--color-err)]">
          {tr("models.plugins.scanErrorLine", { path: error.path, message: error.message })}
        </p>
      ))}
      <Modal
        open={Boolean(pendingRelease)}
        onClose={() => !busyPluginId && manager.setPendingRelease(undefined)}
        title={releaseTitle}
        ariaLabel={releaseTitle}
        showCloseButton={false}
        className="max-w-[430px]"
        footer={
          <>
            <Button size="sm" disabled={Boolean(busyPluginId)} onClick={() => manager.setPendingRelease(undefined)}>{tr("models.common.cancel")}</Button>
            <Button size="sm" disabled={Boolean(busyPluginId)} onClick={() => pendingRelease && void manager.confirmRelease(pendingRelease, false)}>
              {pendingRelease?.targetMode === "off" ? tr("models.plugins.disableOnly") : tr("models.plugins.unpinOnly")}
            </Button>
            <Button size="sm" variant="primary" disabled={Boolean(busyPluginId)} onClick={() => pendingRelease && void manager.confirmRelease(pendingRelease, true)}>
              {busyPluginId
                ? tr("models.plugins.processing")
                : pendingRelease?.targetMode === "off"
                  ? tr("models.plugins.disableAndRelease")
                  : tr("models.plugins.releaseNow")}
            </Button>
          </>
        }
      >
        <p className="text-sm leading-relaxed text-[var(--color-fg-subtle)]">
          {tr("models.plugins.releasePrompt", { name: releaseName })}
        </p>
        <RowError text={pendingRelease && manager.rowErrors[pendingRelease.plugin.id]} />
      </Modal>
      <Modal
        open={Boolean(pendingUninstall)}
        onClose={() => !busyPluginId && manager.setPendingUninstall(undefined)}
        title={pendingUninstall?.runtimeKind === "model-pack" ? tr("models.plugins.uninstallModelTitle") : tr("models.plugins.uninstallPluginTitle")}
        showCloseButton={false}
        className="max-w-[430px]"
        footer={
          <>
            <Button size="sm" variant="dangerHover" disabled={Boolean(busyPluginId)} onClick={() => pendingUninstall && void manager.uninstall(pendingUninstall)}>
              {busyPluginId ? tr("models.plugins.uninstalling") : tr("models.plugins.uninstall")}
            </Button>
            <Button size="sm" variant="primary" autoFocus disabled={Boolean(busyPluginId)} onClick={() => manager.setPendingUninstall(undefined)}>{tr("models.common.cancel")}</Button>
          </>
        }
      >
        <p className="text-sm leading-relaxed text-[var(--color-fg-subtle)]">
          {pendingUninstall?.runtimeKind === "model-pack"
            ? tr("models.plugins.uninstallModelPrompt", { name: uninstallName })
            : tr("models.plugins.uninstallPluginPrompt", { name: uninstallName })}
        </p>
      </Modal>
    </>
  );
}

function PackageActions({ manager, primary }: { manager: Manager; primary?: boolean }) {
  const tr = useT();
  return (
    <>
      <Button size="sm" variant="text" disabled={manager.scanning} onClick={() => void manager.reload()}>
        {manager.scanning ? tr("models.plugins.scanning") : tr("models.plugins.rescan")}
      </Button>
      <Button size="sm" variant={primary ? "primary" : undefined} disabled={manager.scanning} onClick={() => void manager.install()}>{tr("models.plugins.installSayit")}</Button>
    </>
  );
}

function ListStatus({ manager, empty }: { manager: Manager; empty: string }) {
  const tr = useT();
  const { snapshot, loadError } = manager;
  return (
    <p role={loadError ? "alert" : undefined} className={`px-3.5 py-7 text-center text-[13px] break-words ${loadError ? "text-[var(--color-err)]" : "text-[var(--color-fg-subtle)]"}`}>
      {snapshot ? empty : loadError || tr("models.plugins.loadingList")}
    </p>
  );
}

type ModelEntry = { id: string; pack?: OfficialModelPack; installed?: PluginSummary };

const FEATURE_FILTER_KEYS: ReadonlyArray<{ key: LocalModelFeature | "all"; labelKey: MessageKey }> = [
  { key: "all", labelKey: "models.common.all" },
  { key: "subtitle", labelKey: "models.plugins.filterSubtitle" },
  { key: "hotword", labelKey: "models.plugins.filterHotword" },
  { key: "cpu", labelKey: "models.plugins.filterCpu" },
];

/** 简易模式「全部模型」里的一类：点标题展开收起；没有推荐可看时默认展开。 */
function KindSection({ label, hint, defaultOpen, children }: {
  label: string;
  hint: string;
  defaultOpen: boolean;
  children: React.ReactNode;
}) {
  const [userOpen, setUserOpen] = useState<boolean>();
  const open = userOpen ?? defaultOpen;
  return (
    <div className="border-t border-[var(--color-line)]">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setUserOpen(!open)}
        className="flex w-full cursor-pointer items-center justify-between gap-3 py-3 text-left"
      >
        <span className="flex min-w-0 items-baseline gap-2">
          <span className="text-[13.5px] font-medium text-[var(--color-fg)]">{label}</span>
          {hint && <span className="truncate text-xs text-[var(--color-fg-subtle)]">{hint}</span>}
        </span>
        <ChevronDown className={cn("h-4 w-4 shrink-0 text-[var(--color-fg-subtle)] transition-transform duration-200", open && "rotate-180")} strokeWidth={1.8} aria-hidden />
      </button>
      {open && <div className="pb-2">{children}</div>}
    </div>
  );
}

/**
 * 本地模型：官方目录与已安装的模型包，按用途分类（语音识别、听写整理、标点补全），组内按推荐程度的固定顺序
 * （LOCAL_MODEL_NEEDS），不认识的归「其他」；切换启用不改变位置。已安装的不等官方目录，先列出来；
 * 下载中的条目留在原位，下完才移到「已下载」。专业模式按类分页签并在每类里分「已下载」「可下载」；
 * 简易模式先给出适合这台电脑的首选，其余折叠在「全部模型」里。
 */
export function LocalModelsPanel({ simple = false }: { simple?: boolean } = {}) {
  const tr = useT();
  const manager = usePluginManager("models");
  const hardware = useHardware(true);
  const [kindKey, setKindKey] = useState<LocalModelKind>("asr");
  const [feature, setFeature] = useState<LocalModelFeature | "all">("all");
  const { snapshot, officialPacks } = manager;
  const officialError = manager.packsError;
  const installedPacks = snapshot?.plugins.filter((plugin) => plugin.runtimeKind === "model-pack") ?? [];
  const catalog = officialPacks ?? [];

  const entries: ModelEntry[] = [
    ...catalog.map((pack) => ({ id: pack.id, pack, installed: installedPacks.find((plugin) => plugin.id === pack.id) })),
    ...installedPacks
      .filter((plugin) => !catalog.some((pack) => pack.id === plugin.id))
      .map((plugin) => ({ id: plugin.id, pack: undefined, installed: plugin })),
  ].sort((a, b) => localModelRank(a.id) - localModelRank(b.id));
  // 还没装、或装了但权重能继续下载的，算「可下载」；其余（已就绪、被内置取代、下不了的）都在「已下载」。
  const isAvailable = ({ installed }: ModelEntry) =>
    !installed || (installed.modelPack?.downloadable === true && !["ready", "superseded"].includes(installed.modelPack.state));

  const renderEntry = ({ id, pack, installed }: ModelEntry, brief = false) => {
    const description = brief ? undefined : localModelDescription(id) ?? installed?.description ?? pack?.description;
    return installed
      ? <InstalledRow key={id} plugin={installed} manager={manager} hardware={hardware} description={description} update={pack && isNewerModelVersion(pack.version, installed.version) ? pack : undefined} />
      : <AvailableRow key={id} pack={pack!} manager={manager} hardware={hardware} description={description} />;
  };

  const kinds = LOCAL_MODEL_KINDS.filter(({ kind }) => entries.some((entry) => localModelKind(entry.id) === kind));
  const activeKind = kinds.find(({ kind }) => kind === kindKey)?.kind ?? kinds[0]?.kind;
  const tabEntries = entries
    .filter((entry) => localModelKind(entry.id) === activeKind)
    .filter((entry) => feature === "all" || activeKind !== "asr" || LOCAL_MODEL_NEEDS[entry.id]?.features.includes(feature));
  const plan = simple ? recommendedPlan(hardware) : undefined;
  const picks = [plan?.asr, plan?.polish].flatMap((id) => {
    const entry = entries.find((candidate) => candidate.id === id);
    return entry ? [entry] : [];
  });

  return (
    <>
      <InspectorHeader
        title={tr("models.plugins.localModelsTitle")}
        right={<PackageActions manager={manager} />}
      />
      <InspectorBody>
        {simple ? (
          <>
            {plan && picks.length > 0 && (
              <Group title={tr("models.plugins.recommendedForDevice")}>
                {picks.map((entry) => (
                  <div key={entry.id}>
                    <p className="pt-1 text-xs text-[var(--color-fg-subtle)]">{LOCAL_MODEL_KINDS.find(({ kind }) => kind === localModelKind(entry.id))!.label}</p>
                    {renderEntry(entry, true)}
                  </div>
                ))}
                <p className="pt-1 text-xs text-[var(--color-fg-subtle)]">
                  {tr("models.plugins.totalFootprint", {
                    size: formatMb(plan.footprintMb),
                    memoryType: hardware?.unifiedMemory || !hardware?.gpuMemoryMb
                      ? tr("models.plugins.memoryRam")
                      : tr("models.plugins.memoryVram"),
                  })}
                  {plan.eased && tr("models.plugins.easedComboSuffix")}
                </p>
              </Group>
            )}
            {kinds.length > 0 && (
              <Group title={tr("models.plugins.allModels")}>
                {kinds.map(({ kind, label, hint }) => (
                  <KindSection key={kind} label={label} hint={hint} defaultOpen={picks.length === 0}>
                    {entries.filter((entry) => localModelKind(entry.id) === kind).map((entry) => renderEntry(entry))}
                  </KindSection>
                ))}
              </Group>
            )}
          </>
        ) : (
          <>
            {activeKind && (
              <div className="flex flex-col gap-3">
                <Tabs<LocalModelKind>
                  ariaLabel={tr("models.plugins.modelCategoriesAria")}
                  tabs={kinds.map(({ kind, label }) => ({ key: kind, label }))}
                  active={activeKind}
                  onChange={setKindKey}
                />
                <p className="text-xs text-[var(--color-fg-subtle)]">{kinds.find(({ kind }) => kind === activeKind)?.hint}</p>
                {activeKind === "asr" && (
                  <Tabs<LocalModelFeature | "all">
                    variant="view"
                    ariaLabel={tr("models.plugins.filterAsrModelsAria")}
                    tabs={FEATURE_FILTER_KEYS.map(({ key, labelKey }) => ({ key, label: tr(labelKey) }))}
                    active={feature}
                    onChange={setFeature}
                  />
                )}
              </div>
            )}
            {tabEntries.some((entry) => !isAvailable(entry)) && <Group title={tr("models.plugins.downloaded")}>{tabEntries.filter((entry) => !isAvailable(entry)).map((entry) => renderEntry(entry))}</Group>}
            {tabEntries.some(isAvailable) && <Group title={tr("models.plugins.available")}>{tabEntries.filter(isAvailable).map((entry) => renderEntry(entry))}</Group>}
          </>
        )}
        {snapshot && (!officialPacks || officialError) && (
          <Group>
            <div className="flex items-center justify-between gap-4 py-3">
              <p role={officialError ? "alert" : "status"} className={`text-xs ${officialError ? "text-[var(--color-err)]" : "text-[var(--color-fg-subtle)]"}`}>
                {officialError || tr("models.plugins.loadingOfficialModels")}
              </p>
              {officialError && <Button size="sm" onClick={() => void manager.retryLoad()}>{tr("models.common.retry")}</Button>}
            </div>
          </Group>
        )}
        {(!snapshot || (officialPacks && entries.length === 0)) && <Group><ListStatus manager={manager} empty={tr("models.plugins.noLocalModels")} /></Group>}
        <ManagerFooter manager={manager} />
      </InspectorBody>
    </>
  );
}

/** 官方插件目录里尚未安装的一行。 */
function AvailablePluginRow({ official, manager }: {
  official: OfficialProviderPlugin;
  manager: Manager;
}) {
  const tr = useT();
  const busy = manager.installingPlugins.includes(official.id);
  const versionText = formatVersion(official.version);
  const capabilityLabels = official.capabilities.map((cap) => (CAPABILITY_KEY[cap] ? tr(CAPABILITY_KEY[cap]) : cap));
  const listSep = tr("models.common.listSeparator");
  return (
    <div className="-mx-3 rounded-[var(--radius-sm)] px-3 py-3 transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-row-hover)]">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <ProviderIcon
              provider={{ id: official.id, kind: `plugin:${official.id}` }}
              className="h-4 w-4"
              fallback={null}
            />
            <p className="text-[13.5px] font-medium text-[var(--color-fg)]">{official.name}</p>
            {versionText && <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">{versionText}</span>}
            {official.sizeBytes > 0 && (
              <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">{formatBytes(official.sizeBytes)}</span>
            )}
            {capabilityLabels.map((label) => (
              <Pill key={label} className="px-2 py-px text-[11px]">{label}</Pill>
            ))}
          </div>
          <RowDescription text={official.description} />
          {official.allowedHosts.length > 0 && (
            <p className="mt-1 text-xs text-[var(--color-fg-subtle)]">
              {tr("models.plugins.allowedHostsLine", { hosts: official.allowedHosts.join(listSep) })}
            </p>
          )}
        </div>
        <Button
          size="sm"
          variant="link"
          aria-label={tr("models.plugins.installAria", { name: official.name })}
          disabled={manager.downloadBusy || busy}
          onClick={() => void manager.installOfficialJsPlugin(official.id, official.name, false)}
        >
          {busy
            ? <LoaderCircle className="h-3.5 w-3.5 animate-spin" aria-hidden />
            : <Download className="h-3.5 w-3.5" aria-hidden />}
          {busy ? tr("models.plugins.installing") : tr("models.plugins.install")}
        </Button>
      </div>
      {busy && <PluginInstallStatus label={tr("models.plugins.installingOfficialStatus")} />}
      <RowError text={manager.pluginInstallError(official.id)} />
    </div>
  );
}

/** 插件：JavaScript 连接器，提供云端或自建服务的模型，支持官方插件一键安装与更新。 */
export function PluginsPanel({ onConfigureProvider, canConfigureProvider }: {
  onConfigureProvider?: (providerId: string) => void;
  canConfigureProvider?: (providerId: string) => boolean;
} = {}) {
  const tr = useT();
  const manager = usePluginManager("plugins", onConfigureProvider);
  const installedPlugins = manager.snapshot?.plugins.filter((plugin) => plugin.runtimeKind !== "model-pack") ?? [];
  const officialCatalog = manager.officialPlugins ?? [];
  const availableOfficial = officialCatalog.filter(
    (item) => !installedPlugins.some((installed) => installed.id === item.id),
  );
  const officialError = manager.officialPluginsError;

  return (
    <>
      <InspectorHeader title={tr("models.plugins.pluginsTitle")} right={<PackageActions manager={manager} primary />} />
      <InspectorBody>
        {installedPlugins.length > 0 && (
          <Group title={tr("models.plugins.installedGroup")}>
            {installedPlugins.map((plugin) => {
              const official = officialCatalog.find((entry) => entry.id === plugin.id);
              const update = official && isNewerModelVersion(official.version, plugin.version) ? official : undefined;
              return (
                <InstalledRow
                  key={plugin.id}
                  plugin={plugin}
                  manager={manager}
                  officialPluginUpdate={update}
                  description={plugin.description || official?.description}
                  onConfigure={
                    onConfigureProvider && plugin.providerId && (!canConfigureProvider || canConfigureProvider(plugin.providerId))
                      ? () => onConfigureProvider(plugin.providerId)
                      : undefined
                  }
                />
              );
            })}
          </Group>
        )}
        {availableOfficial.length > 0 && (
          <Group title={tr("models.plugins.officialPluginsGroup")}>
            {availableOfficial.map((official) => (
              <AvailablePluginRow key={official.id} official={official} manager={manager} />
            ))}
          </Group>
        )}
        {manager.snapshot && (!manager.officialPlugins || officialError) && (
          <Group>
            <div className="flex items-center justify-between gap-4 py-3">
              <p
                role={officialError ? "alert" : "status"}
                className={`text-xs ${officialError ? "text-[var(--color-err)]" : "text-[var(--color-fg-subtle)]"}`}
              >
                {officialError || tr("models.plugins.loadingOfficialPlugins")}
              </p>
              {officialError && <Button size="sm" onClick={() => manager.retryLoadPlugins()}>{tr("models.common.retry")}</Button>}
            </div>
          </Group>
        )}
        {(!manager.snapshot || (manager.officialPlugins && installedPlugins.length === 0 && availableOfficial.length === 0)) && (
          <Group><ListStatus manager={manager} empty={tr("models.plugins.dropEmptyHint")} /></Group>
        )}
        <ManagerFooter manager={manager} />
      </InspectorBody>
    </>
  );
}
