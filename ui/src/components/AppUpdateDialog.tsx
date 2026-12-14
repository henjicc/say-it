import { useEffect } from "react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { Download, LoaderCircle, Pause, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Meter } from "@/components/ui/Meter";
import { Modal } from "@/components/ui/Modal";
import { Pill } from "@/components/ui/Pill";
import { Tooltip } from "@/components/ui/Tooltip";
import { useLocalModels } from "@/features/models/localModels";
import { CMD, cmd } from "@/lib/tauri";
import { isMacOS } from "@/lib/platform";
import {
  formatBytes,
  formatUpdateSource,
  useAvailableUpdates,
  useUpdaterStore,
} from "@/store/useUpdaterStore";

function formatDate(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

function formatVersion(version: string): string {
  const trimmed = version.trim();
  return /^v/i.test(trimmed) ? trimmed : `v${trimmed}`;
}

/**
 * 统一更新弹窗：分「软件本体」「本地模型」与「官方插件」展示，各自独立下载、校验与忽略。
 */
export function AppUpdateDialog({ suppressed = false }: { suppressed?: boolean }) {
  const snapshot = useUpdaterStore((s) => s.snapshot);
  const modalOpen = useUpdaterStore((s) => s.modalOpen);
  const busyAction = useUpdaterStore((s) => s.busyAction);
  const actionError = useUpdaterStore((s) => s.actionError);
  const closeModal = useUpdaterStore((s) => s.closeModal);
  const downloadUpdate = useUpdaterStore((s) => s.downloadUpdate);
  const cancelDownload = useUpdaterStore((s) => s.cancelDownload);
  const installUpdate = useUpdaterStore((s) => s.installUpdate);
  const revealFile = useUpdaterStore((s) => s.revealFile);
  const ignoreVersion = useUpdaterStore((s) => s.ignoreVersion);
  const ignoreModelVersion = useUpdaterStore((s) => s.ignoreModelVersion);
  const dismissFloatingCard = useUpdaterStore((s) => s.dismissFloatingCard);

  const { appUpdate, modelUpdates, pluginUpdates, signature } = useAvailableUpdates();
  const localSnapshot = useLocalModels((s) => s.snapshot);
  const installingModels = useLocalModels((s) => s.installing);
  const updatingModelIds = useLocalModels((s) => s.updatingIds);
  const activeInstallingIds = useLocalModels((s) => s.activeInstallingIds);
  const cancellingModelIds = useLocalModels((s) => s.cancellingIds);
  const downloadedModels = useLocalModels((s) => s.downloaded);
  const installModelErrors = useLocalModels((s) => s.installErrors);
  const installPacks = useLocalModels((s) => s.install);
  const pauseModelPack = useLocalModels((s) => s.pause);
  const cancelModelPack = useLocalModels((s) => s.cancel);
  const installingPlugins = useLocalModels((s) => s.installingPlugins);
  const pluginInstallErrors = useLocalModels((s) => s.pluginInstallErrors);
  const installOfficialPlugin = useLocalModels((s) => s.installOfficialPlugin);

  const open = !suppressed && modalOpen;

  // 若从托盘冷启动先打开了弹窗，等快照水合拿到签名后再标记已阅，关窗后不会立刻再弹浮卡。
  useEffect(() => {
    if (open && signature) {
      dismissFloatingCard(signature);
    }
  }, [dismissFloatingCard, open, signature]);

  if (!open) return null;

  const phase = snapshot?.phase ?? "idle";
  const downloading = phase === "downloading";
  const verifying = phase === "verifying";
  const ready = phase === "ready";
  const available = snapshot?.available ?? null;
  const showAppSection = Boolean(
    snapshot
    && available
    && (downloading || verifying || Boolean(appUpdate)),
  );
  const showModelSection = modelUpdates.length > 0;
  const showPluginSection = pluginUpdates.length > 0;
  const hasSecondarySection = showModelSection || showPluginSection;
  const loading = !snapshot || (localSnapshot === undefined && !showAppSection);

  const totalBytes = snapshot?.totalBytes || available?.sizeBytes || 0;
  const percent = totalBytes > 0
    ? Math.min(100, Math.round(((snapshot?.downloadedBytes ?? 0) / totalBytes) * 100))
    : 0;
  const errorText = actionError || snapshot?.error || "";
  const sourceLabel = formatUpdateSource(snapshot?.source);
  const pubDate = available ? formatDate(available.pubDate) : "";

  const openReleasePage = () => {
    if (!available || !/^https?:\/\//i.test(available.releaseUrl)) return;
    void cmd(CMD.openExternalLink, { url: available.releaseUrl }).catch(() => {});
  };

  const anyModelDownloading =
    installingModels.length > 0
    || installingPlugins.length > 0
    || modelUpdates.some((item) => item.plugin.modelPack?.state === "downloading");
  const isBackgroundBusy = downloading || verifying || anyModelDownloading;

  const modelDownloadState = (id: string, sizeBytes: number) => {
    const modelPack = modelUpdates.find((item) => item.plugin.id === id)?.plugin.modelPack;
    const isQueued = installingModels.includes(id) && !activeInstallingIds.includes(id);
    if (isQueued) return { kind: "queued" as const };
    const isActive = activeInstallingIds.includes(id) || modelPack?.state === "downloading";
    if (!isActive) return { kind: "idle" as const };
    const skipSnapshotFallback = updatingModelIds.includes(id) || modelPack?.state === "ready";
    const done = downloadedModels[id] ?? (skipSnapshotFallback ? 0 : (modelPack?.downloadedBytes ?? modelPack?.readyBytes ?? 0));
    const progress = sizeBytes > 0 ? Math.min(1, done / sizeBytes) : 0;
    return { kind: "downloading" as const, progress };
  };

  const title = showAppSection && !hasSecondarySection && available
    ? (
      <span className="inline-flex items-center gap-2">
        <span>发现新版本 {formatVersion(available.version)}</span>
        {available.prerelease && <Pill className="px-2 py-px text-[11px]">测试版</Pill>}
      </span>
    )
    : showModelSection && !showAppSection && !showPluginSection
      ? "本地模型更新"
      : showPluginSection && !showAppSection && !showModelSection
        ? "官方插件更新"
        : "检查更新";

  const footer = showAppSection && !hasSecondarySection && available ? (
    <div className="flex w-full flex-wrap items-center justify-between gap-2">
      <div className="flex items-center gap-1">
        {phase === "available" && (
          <Button size="sm" variant="text" onClick={() => void ignoreVersion(available.version)}>
            忽略此版本
          </Button>
        )}
        {ready && (
          <Button size="sm" variant="text" onClick={() => void revealFile()}>
            打开所在文件夹
          </Button>
        )}
        <Button size="sm" variant="text" onClick={openReleasePage}>
          网页下载
        </Button>
      </div>
      <div className="flex items-center gap-2">
        {downloading ? (
          <>
            <Button size="sm" variant="text" onClick={() => void cancelDownload()}>
              取消下载
            </Button>
            <Button size="sm" onClick={closeModal}>
              后台下载
            </Button>
          </>
        ) : verifying ? (
          <Button size="sm" variant="primary" disabled>
            正在校验…
          </Button>
        ) : ready ? (
          <>
            <Button size="sm" onClick={closeModal}>
              稍后安装
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={busyAction === "installing"}
              onClick={() => void installUpdate()}
            >
              {busyAction === "installing"
                ? "正在启动…"
                : isMacOS
                  ? "打开安装包"
                  : "立即安装并退出"}
            </Button>
          </>
        ) : (
          <>
            <Button size="sm" onClick={closeModal}>
              稍后再说
            </Button>
            <Button size="sm" variant="primary" onClick={() => void downloadUpdate()}>
              {errorText ? "重试下载" : "下载安装包"}
            </Button>
          </>
        )}
      </div>
    </div>
  ) : (
    <div className="flex w-full items-center justify-between gap-3">
      {isBackgroundBusy
        ? <span className="text-xs text-[var(--color-fg-subtle)]">关闭窗口不影响后台下载进度</span>
        : <span />}
      <Button size="sm" onClick={closeModal}>关闭</Button>
    </div>
  );

  return (
    <Modal
      open={open}
      onClose={closeModal}
      title={title}
      footer={footer}
      className="max-w-lg"
    >
      <div className="flex flex-col gap-5">
        {loading && (
          <p role="status" className="py-6 text-center text-xs text-[var(--color-fg-subtle)]">
            正在读取更新信息…
          </p>
        )}

        {!loading && !showAppSection && !hasSecondarySection && (
          <div className="py-6 text-center">
            <p className="text-sm font-medium text-[var(--color-fg)]">全部已是最新版本</p>
            <p className="mt-1 text-xs text-[var(--color-fg-subtle)]">
              软件本体{snapshot ? `（${formatVersion(snapshot.currentVersion)}）` : ""}、已安装的本地模型与官方插件均暂无更新。
            </p>
          </div>
        )}

        {showAppSection && available && snapshot && (
          <section className="flex flex-col gap-3">
            {hasSecondarySection && (
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <h4 className="text-xs font-semibold text-[var(--color-fg)]">软件本体</h4>
                  {available.prerelease && <Pill className="px-1.5 py-px text-[11px]">测试版</Pill>}
                </div>
                <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">
                  {formatVersion(snapshot.currentVersion)} → {formatVersion(available.version)}
                </span>
              </div>
            )}

            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs tabular-nums text-[var(--color-fg-subtle)]">
              {!hasSecondarySection && <span>当前 {formatVersion(snapshot.currentVersion)} → {formatVersion(available.version)}</span>}
              {pubDate && <span>发布于 {pubDate}</span>}
              <span>安装包 {formatBytes(available.sizeBytes)}</span>
              {sourceLabel && <span>源：{sourceLabel}</span>}
            </div>

            <div className="select-text text-[13px] leading-relaxed text-[var(--color-fg-muted)]">
              <Markdown
                remarkPlugins={[remarkGfm]}
                disallowedElements={["img", "iframe", "script", "object", "embed", "form", "input"]}
                urlTransform={(url) => (/^https?:\/\//i.test(String(url ?? "").trim()) ? String(url).trim() : "")}
                components={{
                  h2: ({ children }) => <h4 className="mb-2 mt-4 first:mt-0 text-[13.5px] font-semibold text-[var(--color-fg)]">{children}</h4>,
                  h3: ({ children }) => <h5 className="mb-1.5 mt-3.5 first:mt-0 text-[13px] font-semibold text-[var(--color-fg)]">{children}</h5>,
                  p: ({ children }) => <p className="mb-2 last:mb-0">{children}</p>,
                  ul: ({ children }) => <ul className="mb-2 list-disc space-y-1 pl-4 last:mb-0">{children}</ul>,
                  ol: ({ children }) => <ol className="mb-2 list-decimal space-y-1 pl-4 last:mb-0">{children}</ol>,
                  li: ({ children }) => <li className="leading-relaxed">{children}</li>,
                  a: ({ href, children }) => {
                    const safeHref = href && /^https?:\/\//i.test(href) ? href : undefined;
                    return (
                      <a
                        href={safeHref}
                        rel="noopener noreferrer"
                        onClick={(event) => {
                          event.preventDefault();
                          if (safeHref) {
                            void cmd(CMD.openExternalLink, { url: safeHref }).catch(() => {});
                          }
                        }}
                        onAuxClick={(event) => {
                          event.preventDefault();
                          if (safeHref) {
                            void cmd(CMD.openExternalLink, { url: safeHref }).catch(() => {});
                          }
                        }}
                        className="text-[var(--color-accent-text)] underline-offset-2 hover:underline"
                      >
                        {children}
                      </a>
                    );
                  },
                  code: ({ children }) => (
                    <code className="rounded-[var(--radius-xs)] bg-[var(--color-surface-strong)] px-1 py-0.5 font-mono text-[12px] text-[var(--color-fg)]">
                      {children}
                    </code>
                  ),
                }}
              >
                {available.notes}
              </Markdown>
            </div>

            {(downloading || verifying || ready) && (
              <div className="flex flex-col gap-1.5">
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--color-surface-strong)]">
                  <div
                    className="h-full rounded-full bg-[var(--color-accent)] transition-[width] duration-150"
                    style={{ width: `${ready || verifying ? 100 : percent}%` }}
                  />
                </div>
                <div className="flex items-center justify-between text-xs tabular-nums text-[var(--color-fg-subtle)]">
                  <span>
                    {ready
                      ? "安装包已下载并校验通过"
                      : verifying
                        ? "正在校验 SHA-256 完整性…"
                        : `正在下载${sourceLabel ? `（${sourceLabel}）` : ""}…`}
                  </span>
                  <span>
                    {ready
                      ? formatBytes(available.sizeBytes)
                      : `${formatBytes(snapshot.downloadedBytes)} / ${formatBytes(totalBytes)} (${percent}%)`}
                  </span>
                </div>
              </div>
            )}

            {hasSecondarySection && (
              <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                <div className="flex items-center gap-1">
                  {phase === "available" && (
                    <Button size="sm" variant="text" onClick={() => void ignoreVersion(available.version)}>
                      忽略此版本
                    </Button>
                  )}
                  {ready && (
                    <Button size="sm" variant="text" onClick={() => void revealFile()}>
                      打开所在文件夹
                    </Button>
                  )}
                  <Button size="sm" variant="text" onClick={openReleasePage}>
                    网页下载
                  </Button>
                </div>
                <div className="flex items-center gap-2">
                  {downloading ? (
                    <Button size="sm" variant="text" onClick={() => void cancelDownload()}>
                      取消下载
                    </Button>
                  ) : verifying ? (
                    <Button size="sm" variant="primary" disabled>
                      正在校验…
                    </Button>
                  ) : ready ? (
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={busyAction === "installing"}
                      onClick={() => void installUpdate()}
                    >
                      {busyAction === "installing"
                        ? "正在启动…"
                        : isMacOS
                          ? "打开安装包"
                          : "立即安装并退出"}
                    </Button>
                  ) : (
                    <Button size="sm" variant="primary" onClick={() => void downloadUpdate()}>
                      {errorText ? "重试下载" : "下载安装包"}
                    </Button>
                  )}
                </div>
              </div>
            )}
          </section>
        )}

        {showModelSection && (
          <section className={showAppSection ? "flex flex-col gap-3 border-t border-[var(--color-line)] pt-4" : "flex flex-col gap-3"}>
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <h4 className="text-xs font-semibold text-[var(--color-fg)]">本地模型</h4>
                <span className="text-xs text-[var(--color-fg-subtle)]">仅列已安装且有新版本的模型</span>
              </div>
              {modelUpdates.length > 1 && (
                <Button
                  size="sm"
                  variant="link"
                  onClick={() => void installPacks(modelUpdates.map((item) => item.plugin.id), true)}
                >
                  全部更新
                </Button>
              )}
            </div>

            <div className="divide-y divide-[var(--color-line-soft)]">
              {modelUpdates.map(({ plugin, pack }) => {
                const state = modelDownloadState(plugin.id, pack.sizeBytes);
                const isPausedCurrent = plugin.modelPack?.state === "partial" && plugin.version === pack.version;
                const pausedBytes = plugin.modelPack ? (plugin.modelPack.downloadedBytes ?? plugin.modelPack.readyBytes) : 0;
                const rowError = installModelErrors[plugin.id] ?? "";
                return (
                  <div key={plugin.id} className="space-y-2 py-2.5 first:pt-0 last:pb-0">
                    <div className="flex flex-wrap items-start justify-between gap-3">
                      <div className="min-w-0 flex-1 space-y-0.5">
                        <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                          <span className="text-[13px] font-medium text-[var(--color-fg)]">{plugin.name}</span>
                          <span className="text-xs tabular-nums text-[var(--color-accent-text)]">
                            {isPausedCurrent
                              ? formatVersion(plugin.version)
                              : `${formatVersion(plugin.version)} → ${formatVersion(pack.version)}`}
                          </span>
                          <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">
                            {isPausedCurrent && state.kind === "idle"
                              ? `已暂停 · ${formatBytes(pausedBytes)} / ${formatBytes(pack.sizeBytes)}`
                              : formatBytes(pack.sizeBytes)}
                          </span>
                        </div>
                        {pack.notes?.trim() && (
                          <p className="text-xs leading-relaxed text-[var(--color-fg-subtle)]">{pack.notes.trim()}</p>
                        )}
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5">
                        {state.kind === "queued" ? (
                          <span className="text-xs text-[var(--color-fg-subtle)]">排队中…</span>
                        ) : state.kind === "downloading" ? (
                          <div className="flex items-center gap-1">
                            <span className="mr-1 text-xs tabular-nums text-[var(--color-fg-subtle)]">
                              {pack.sizeBytes > 0 ? `${Math.round(state.progress * 100)}%` : "准备中…"}
                            </span>
                            <Tooltip content="暂停下载">
                              <IconButton
                                size="sm"
                                variant="text"
                                title=""
                                disabled={cancellingModelIds.includes(plugin.id)}
                                label={`暂停更新${plugin.name}`}
                                onClick={() => void pauseModelPack(plugin.id)}
                              >
                                <Pause className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                              </IconButton>
                            </Tooltip>
                            <Tooltip content="取消下载">
                              <IconButton
                                size="sm"
                                variant="dangerText"
                                title=""
                                disabled={cancellingModelIds.includes(plugin.id)}
                                label={`取消更新${plugin.name}`}
                                onClick={() => void cancelModelPack(plugin.id)}
                              >
                                <X className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                              </IconButton>
                            </Tooltip>
                          </div>
                        ) : (
                          <>
                            {!isPausedCurrent && (
                              <Button
                                size="sm"
                                variant="text"
                                aria-label={`忽略${plugin.name}此版本`}
                                onClick={() => void ignoreModelVersion(plugin.id, pack.version)}
                              >
                                忽略
                              </Button>
                            )}
                            <Button
                              size="sm"
                              variant="primary"
                              aria-label={isPausedCurrent ? `继续下载${plugin.name}` : `更新${plugin.name}`}
                              onClick={() => void installPacks([plugin.id], !isPausedCurrent)}
                            >
                              <Download className="h-3.5 w-3.5" aria-hidden />
                              {isPausedCurrent ? "继续下载" : "更新"}
                            </Button>
                          </>
                        )}
                      </div>
                    </div>
                    {state.kind === "downloading" && (
                      <div className="flex items-center gap-2.5">
                        <Meter
                          value={state.progress}
                          label={`${plugin.name}更新进度`}
                          className="min-w-0 flex-1"
                        />
                        <span className="shrink-0 text-xs tabular-nums text-[var(--color-fg-subtle)]">
                          {pack.sizeBytes > 0
                            ? `${formatBytes(state.progress * pack.sizeBytes)} / ${formatBytes(pack.sizeBytes)}`
                            : "准备中…"}
                        </span>
                      </div>
                    )}
                    {rowError && (
                      <p role="alert" className="break-words text-xs text-[var(--color-err)]">{rowError}</p>
                    )}
                  </div>
                );
              })}
            </div>
          </section>
        )}

        {showPluginSection && (
          <section className={(showAppSection || showModelSection) ? "flex flex-col gap-3 border-t border-[var(--color-line)] pt-4" : "flex flex-col gap-3"}>
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <h4 className="text-xs font-semibold text-[var(--color-fg)]">官方插件</h4>
                <span className="text-xs text-[var(--color-fg-subtle)]">仅列已安装且有新版本的官方插件</span>
              </div>
              {pluginUpdates.length > 1 && (
                <Button
                  size="sm"
                  variant="link"
                  disabled={installingPlugins.length > 0}
                  onClick={() => void (async () => {
                    for (const item of pluginUpdates) {
                      await installOfficialPlugin(item.plugin.id);
                    }
                  })()}
                >
                  全部更新
                </Button>
              )}
            </div>

            <div className="divide-y divide-[var(--color-line-soft)]">
              {pluginUpdates.map(({ plugin, official }) => {
                const busy = installingPlugins.includes(plugin.id);
                const rowError = pluginInstallErrors[plugin.id] ?? "";
                return (
                  <div key={plugin.id} className="space-y-2 py-2.5 first:pt-0 last:pb-0">
                    <div className="flex flex-wrap items-start justify-between gap-3">
                      <div className="min-w-0 flex-1 space-y-0.5">
                        <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                          <span className="text-[13px] font-medium text-[var(--color-fg)]">{plugin.name}</span>
                          <span className="text-xs tabular-nums text-[var(--color-accent-text)]">
                            {`${formatVersion(plugin.version)} → ${formatVersion(official.version)}`}
                          </span>
                          {official.sizeBytes > 0 && (
                            <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">
                              {formatBytes(official.sizeBytes)}
                            </span>
                          )}
                        </div>
                        {official.notes?.trim() && (
                          <p className="text-xs leading-relaxed text-[var(--color-fg-subtle)]">{official.notes.trim()}</p>
                        )}
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5">
                        <Button
                          size="sm"
                          variant="text"
                          disabled={busy}
                          aria-label={`忽略${plugin.name}此版本`}
                          onClick={() => void ignoreModelVersion(plugin.id, official.version)}
                        >
                          忽略
                        </Button>
                        <Button
                          size="sm"
                          variant="primary"
                          disabled={busy}
                          aria-label={`更新${plugin.name}`}
                          onClick={() => void installOfficialPlugin(plugin.id)}
                        >
                          {busy
                            ? <LoaderCircle className="h-3.5 w-3.5 animate-spin" aria-hidden />
                            : <Download className="h-3.5 w-3.5" aria-hidden />}
                          {busy ? "更新中…" : "更新"}
                        </Button>
                      </div>
                    </div>
                    {rowError && (
                      <p role="alert" className="break-words text-xs text-[var(--color-err)]">{rowError}</p>
                    )}
                  </div>
                );
              })}
            </div>
          </section>
        )}

        {errorText && (
          <p role="alert" className="text-xs leading-relaxed text-[var(--color-err)]">
            {errorText}
          </p>
        )}
      </div>
    </Modal>
  );
}
