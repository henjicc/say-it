import { useEffect, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { CircleX, LoaderCircle, TriangleAlert } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Modal } from "@/components/ui/Modal";
import { firstAcceptedPath, PLUGIN_PACKAGE_DROP_ROUTE } from "@/features/fileDrop/routes";
import { useLocalModels } from "@/features/models/localModels";
import { installPluginPackage, requiresExplicitTrust } from "@/features/plugins/pluginInstaller";
import { useT, type MessageKey } from "@/i18n";
import { localizeProviderName } from "@/i18n/catalog";
import { CMD, EVT, cmd, emitEvent, on } from "@/lib/tauri";
import { usePluginImportStore } from "@/store/usePluginImportStore";
import { notify } from "@/store/useToastStore";
import { useUiStore } from "@/store/useUiStore";

function fileName(path: string) {
  return path.split(/[\\/]/).pop() || path;
}

function formatBytes(value: number) {
  if (value >= 1024 ** 3) return `${(value / 1024 ** 3).toFixed(1)} GB`;
  if (value >= 1024 ** 2) return `${(value / 1024 ** 2).toFixed(1)} MB`;
  return `${Math.max(1, Math.round(value / 1024))} KB`;
}

type InstallState =
  | { status: "idle" }
  /** progress 是解包进度（0～1）；大模型包解包以秒计，没有进度会像卡住。 */
  | { status: "installing"; progress?: number }
  | { status: "error"; message: string; allowUntrusted: boolean };

export function PluginDropInstaller() {
  const t = useT();
  const [dragActive, setDragActive] = useState(false);
  const sourcePath = usePluginImportStore((state) => state.pendingPaths[0]);
  const enqueue = usePluginImportStore((state) => state.enqueue);
  const finishCurrent = usePluginImportStore((state) => state.finishCurrent);
  const openModels = useUiStore((state) => state.openModels);
  const setView = useUiStore((state) => state.setView);
  const openSimpleMoreFeature = useUiStore((state) => state.openSimpleMoreFeature);
  const [preview, setPreview] = useState<PackagePreview>();
  const [previewError, setPreviewError] = useState("");
  const [trustReason, setTrustReason] = useState("");
  const [installState, setInstallState] = useState<InstallState>({ status: "idle" });
  const installing = installState.status === "installing";

  const close = () => {
    if (installing) return;
    finishCurrent();
  };

  useEffect(() => {
    let active = true;
    setPreview(undefined);
    setPreviewError("");
    setTrustReason("");
    setInstallState({ status: "idle" });
    if (!sourcePath) return;
    void cmd<PackagePreview>(CMD.previewProviderPlugin, { sourcePath })
      .then((value) => {
        if (active) setPreview(value);
      })
      .catch((error) => {
        if (active) setPreviewError(String(error));
      });
    return () => {
      active = false;
    };
  }, [sourcePath]);

  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    const drainPending = () => cmd<string[]>(CMD.takePendingProviderPluginImports)
      .then((paths) => {
        if (!disposed) enqueue(paths);
      })
      .catch((error) => console.error("读取待导入说吧包失败", error));
    void drainPending();
    void on(EVT.providerPluginImportRequested, () => {
      if (!disposed) void drainPending();
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisteners.push(stop);
      })
      .catch((error) => console.error("订阅插件导入事件失败", error));
    return () => {
      disposed = true;
      unlisteners.forEach((stop) => stop());
    };
  }, [enqueue]);

  useEffect(() => {
    if (!installing) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void on<{ extractedBytes: number; totalBytes: number }>(EVT.pluginInstallProgress, (event) => {
      if (disposed) return;
      setInstallState((current) => current.status === "installing" && event.totalBytes
        ? { status: "installing", progress: event.extractedBytes / event.totalBytes }
        : current);
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch((error) => console.error("订阅插件安装进度失败", error));
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [installing]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    getCurrentWebview()
      .onDragDropEvent((event) => {
        const payload = event.payload;
        if (payload.type === "enter") {
          setDragActive(Boolean(firstAcceptedPath(payload.paths, PLUGIN_PACKAGE_DROP_ROUTE)));
          return;
        }
        if (payload.type === "leave") {
          setDragActive(false);
          return;
        }
        if (payload.type === "drop") {
          setDragActive(false);
          const pluginPath = firstAcceptedPath(payload.paths, PLUGIN_PACKAGE_DROP_ROUTE);
          if (pluginPath) enqueue([pluginPath]);
        }
      })
      .then((cleanup) => {
        if (disposed) cleanup();
        else unlisten = cleanup;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const install = async (allowUntrusted: boolean) => {
    if (!sourcePath) return;
    setInstallState({ status: "installing" });
    setTrustReason("");
    try {
      const snapshot = await installPluginPackage(sourcePath, {
        allowUnsigned: allowUntrusted,
        trustSigningKey: allowUntrusted,
        expectedArchiveStamp: preview?.archiveStamp,
      });
      // 装完后给出清晰引导：同声传译插件直接跳到「更多功能 → 同声传译」，清单模型包自动续传权重，其余回到对应列表。
      finishCurrent();
      const isLiveInterpret = Boolean(preview?.capabilities.includes("speech-translation"));
      if (isLiveInterpret) {
        openSimpleMoreFeature("liveInterpret");
        setView("assistant");
        const sharedProvider = preview?.credentialProviderId
          ? localizeProviderName(preview.credentialProviderId, preview.credentialProviderId)
          : undefined;
        notify(
          sharedProvider
            ? t("models.pluginDrop.installedLiveInterpretShared", {
                provider: sharedProvider,
                models: preview?.modelLabels.join(listSep) || preview?.name || fileName(sourcePath),
              })
            : t("models.pluginDrop.installedLiveInterpret", {
                models: preview?.modelLabels.join(listSep) || preview?.name || fileName(sourcePath),
              }),
        );
      } else {
        const installedPack = preview?.packageKind === "model-pack"
          ? snapshot.plugins.find((item) => item.id === preview.pluginId)
          : undefined;
        const needsDownload = Boolean(
          installedPack?.modelPack
          && installedPack.modelPack.state !== "ready"
          && installedPack.modelPack.downloadable,
        );
        openModels(preview?.packageKind === "model-pack" ? "local" : "plugins");
        if (needsDownload && installedPack) {
          void useLocalModels.getState().install([installedPack.id]);
          notify(t("models.pluginDrop.installedManifestDownloading", { name: preview?.name ?? fileName(sourcePath) }), "info");
        } else {
          notify(t("models.pluginDrop.installed", { name: preview?.name ?? fileName(sourcePath) }));
        }
      }
      void emitEvent(EVT.pluginRegistryChanged).catch((error) => {
        console.error("刷新插件目录失败", error);
      });
    } catch (error) {
      if (!allowUntrusted && requiresExplicitTrust(error)) {
        setInstallState({ status: "idle" });
        setTrustReason(String(error));
      } else {
        setInstallState({ status: "error", message: String(error), allowUntrusted });
      }
    }
  };

  const packageName = preview?.name || t("models.pluginDrop.selectedPlugin");
  const installLabel = preview?.packageKind === "model-pack"
    ? t("models.pluginDrop.installModelPack")
    : t("models.pluginDrop.installPlugin");
  const listSep = t("models.common.listSeparator");

  return (
    <>
      {dragActive && (
        <div className="pointer-events-none fixed inset-0 z-[calc(var(--z-modal)+1)] grid place-items-center bg-[var(--accent-soft)] p-8">
          <div className="rounded-[var(--radius-xl)] border border-dashed border-[var(--color-accent)] bg-[var(--color-overlay)] px-7 py-5 text-center shadow-[var(--shadow-popover)]">
            <p className="text-base font-medium text-[var(--color-fg)]">{t("models.pluginDrop.dropTitle")}</p>
            <p className="mt-1 text-sm text-[var(--color-fg-subtle)]">{t("models.pluginDrop.dropSubtitle")}</p>
          </div>
        </div>
      )}
      {sourcePath && (
        <Modal
          open
          onClose={close}
          title={trustReason ? t("models.pluginDrop.confirmSourceTitle") : t("models.pluginDrop.installPlugin")}
          showCloseButton={false}
          className="max-w-[460px]"
          footer={
            installState.status === "error" ? (
              <>
                <Button size="sm" onClick={close}>{t("models.common.close")}</Button>
                <Button size="sm" variant="primary" autoFocus onClick={() => void install(installState.allowUntrusted)}>{t("models.pluginDrop.retryInstall")}</Button>
              </>
            ) : previewError ? (
              <Button size="sm" autoFocus onClick={close}>{t("models.common.close")}</Button>
            ) : installing ? (
              <Button size="sm" variant="primary" disabled>
                <LoaderCircle className="h-3.5 w-3.5 animate-spin" aria-hidden />
                {t("models.pluginDrop.installing")}
              </Button>
            ) : (
              <>
                <Button size="sm" autoFocus onClick={close}>{t("models.common.cancel")}</Button>
                {preview && (
                  <Button size="sm" variant={trustReason ? "danger" : "primary"} onClick={() => void install(Boolean(trustReason))}>
                    {trustReason ? t("models.pluginDrop.trustAndInstall") : installLabel}
                  </Button>
                )}
              </>
            )
          }
        >
          {installState.status === "error" ? (
            <div role="alert">
              <div className="flex items-start gap-3">
                <CircleX className="mt-0.5 h-8 w-8 flex-none text-[var(--color-err)]" aria-hidden />
                <div className="min-w-0">
                  <h4 className="text-base font-semibold text-[var(--color-fg)]">{t("models.pluginDrop.installFailedTitle")}</h4>
                  <p className="mt-1 text-sm leading-relaxed text-[var(--color-fg-muted)]">{t("models.pluginDrop.installFailedHint")}</p>
                </div>
              </div>
              <p className="mt-4 max-h-32 overflow-y-auto break-words rounded-[var(--radius-md)] bg-[color-mix(in_srgb,var(--color-err)_12%,transparent)] px-3 py-2.5 text-xs leading-relaxed text-[var(--color-err)]">
                {installState.message}
              </p>
            </div>
          ) : installing ? (
            <div role="status" aria-live="polite" className="flex items-start gap-3">
              <LoaderCircle className="mt-0.5 h-7 w-7 flex-none animate-spin text-[var(--color-accent-text)]" aria-hidden />
              <div className="min-w-0">
                <h4 className="text-sm font-semibold text-[var(--color-fg)]">{t("models.pluginDrop.installing")}</h4>
                <p className="mt-1 break-words text-sm leading-relaxed text-[var(--color-fg-muted)]">
                  {packageName}{installState.progress !== undefined && ` · ${Math.floor(installState.progress * 100)}%`}
                </p>
              </div>
            </div>
          ) : previewError ? (
            <div role="alert">
              <div className="flex items-start gap-3">
                <CircleX className="mt-0.5 h-8 w-8 flex-none text-[var(--color-err)]" aria-hidden />
                <div className="min-w-0">
                  <h4 className="text-base font-semibold text-[var(--color-fg)]">{t("models.pluginDrop.cannotInstallTitle")}</h4>
                  <p className="mt-1 text-sm leading-relaxed text-[var(--color-fg-muted)]">{t("models.pluginDrop.cannotInstallHint")}</p>
                </div>
              </div>
              <p className="mt-4 max-h-32 overflow-y-auto break-words rounded-[var(--radius-md)] bg-[color-mix(in_srgb,var(--color-err)_12%,transparent)] px-3 py-2.5 text-xs leading-relaxed text-[var(--color-err)]">
                {previewError}
              </p>
            </div>
          ) : trustReason ? (
            <div role="alert">
              <div className="flex items-start gap-3">
                <TriangleAlert className="mt-0.5 h-7 w-7 flex-none text-[var(--color-warn)]" aria-hidden />
                <div className="min-w-0">
                  <h4 className="text-sm font-semibold text-[var(--color-fg)]">{t("models.pluginDrop.untrustedTitle")}</h4>
                  <p className="mt-1 text-sm leading-relaxed text-[var(--color-fg-muted)]">
                    {t("models.pluginDrop.untrustedHint")}
                  </p>
                </div>
              </div>
              <p className="mt-4 break-words rounded-[var(--radius-md)] bg-[color-mix(in_srgb,var(--color-warn)_10%,transparent)] px-3 py-2.5 text-xs leading-relaxed text-[var(--color-warn)]">
                {trustReason}
              </p>
            </div>
          ) : preview ? (
            <>
              <div className="flex flex-wrap items-center gap-2">
                <span className="rounded-[var(--radius-sm)] bg-[var(--accent-soft)] px-2 py-1 text-xs text-[var(--color-accent-text)]">
                  {preview.packageKind === "model-pack" ? t("models.pluginDrop.localModelPack") : t("models.pluginDrop.onlinePlugin")}
                </span>
                <p className="text-sm font-medium text-[var(--color-fg)]">{preview.name}</p>
                <span className="text-xs text-[var(--color-fg-subtle)]">v{preview.version}</span>
              </div>
              {preview.description && (
                <p className="mt-2.5 break-words text-xs leading-relaxed text-[var(--color-fg-muted)]">{preview.description}</p>
              )}
              <dl className="mt-4 grid grid-cols-[76px_1fr] gap-x-3 gap-y-2 text-sm">
                <dt className="text-[var(--color-fg-subtle)]">{t("models.pluginDrop.capabilities")}</dt>
                <dd className="text-[var(--color-fg)]">
                  {preview.capabilities.map((cap) => (CAPABILITY_KEY[cap] ? t(CAPABILITY_KEY[cap]) : cap)).join(listSep) || t("models.common.none")}
                </dd>
                <dt className="text-[var(--color-fg-subtle)]">{t("models.pluginDrop.models")}</dt>
                <dd className="text-[var(--color-fg)]">{preview.modelLabels.join(listSep) || t("models.pluginDrop.noExplicitModels")}</dd>
                {preview.credentialProviderId && (
                  <>
                    <dt className="text-[var(--color-fg-subtle)]">{t("models.pluginDrop.sharedKey")}</dt>
                    <dd className="text-[var(--color-fg)]">
                      {t("models.pluginDrop.sharedKeyValue", {
                        provider: localizeProviderName(preview.credentialProviderId, preview.credentialProviderId),
                      })}
                    </dd>
                  </>
                )}
                <dt className="text-[var(--color-fg-subtle)]">{t("models.pluginDrop.signature")}</dt>
                <dd className="text-[var(--color-fg)]">{t(TRUST_KEY[preview.trust])}</dd>
              </dl>
              {(preview.missingWeightBytes ?? 0) > 0 && (
                <p role="status" className="mt-4 break-words rounded-[var(--radius-md)] bg-[color-mix(in_srgb,var(--color-warn)_10%,transparent)] px-3 py-2.5 text-xs leading-relaxed text-[var(--color-warn)]">
                  {t("models.pluginDrop.manifestOnlyHint", { size: formatBytes(preview.missingWeightBytes ?? 0) })}
                </p>
              )}
              <p className="mt-4 break-all text-xs text-[var(--color-fg-subtle)]">{fileName(sourcePath)}</p>
              <p className="mt-3 text-xs leading-relaxed text-[var(--color-fg-subtle)]">{t("models.pluginDrop.replaceExistingHint")}</p>
            </>
          ) : (
            <div role="status" aria-live="polite" className="flex items-center gap-3 py-1">
              <LoaderCircle className="h-5 w-5 animate-spin text-[var(--color-accent-text)]" aria-hidden />
              <p className="text-sm text-[var(--color-fg-muted)]">{t("models.pluginDrop.verifying")}</p>
            </div>
          )}
        </Modal>
      )}
    </>
  );
}

interface PackagePreview {
  sourcePath: string;
  pluginId: string;
  packageKind: "provider-plugin" | "model-pack";
  name: string;
  description?: string;
  version: string;
  capabilities: string[];
  modelLabels: string[];
  trust: "trusted" | "signed-untrusted" | "integrity-only" | "unsigned";
  signingKeyId?: string;
  credentialProviderId?: string;
  missingWeightBytes?: number;
  archiveStamp: string;
}

const TRUST_KEY: Record<PackagePreview["trust"], MessageKey> = {
  trusted: "models.pluginDrop.trust.trusted",
  "signed-untrusted": "models.pluginDrop.trust.signedUntrusted",
  "integrity-only": "models.pluginDrop.trust.integrityOnly",
  unsigned: "models.pluginDrop.trust.unsigned",
};

const CAPABILITY_KEY: Record<string, MessageKey> = {
  asr: "models.pluginDrop.capability.asr",
  ocr: "models.pluginDrop.capability.ocr",
  translation: "models.pluginDrop.capability.translation",
  "speech-translation": "models.pluginDrop.capability.speechTranslation",
  customization: "models.pluginDrop.capability.customization",
  punctuation: "models.pluginDrop.capability.punctuation",
  polish: "models.pluginDrop.capability.polish",
};
