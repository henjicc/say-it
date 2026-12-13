import { useEffect } from "react";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { Pill } from "@/components/ui/Pill";
import { Switch } from "@/components/ui/Switch";
import { Tabs } from "@/components/ui/Tabs";
import type { UpdaterChannel } from "@/lib/tauri";
import { isMacOS } from "@/lib/platform";
import { formatBytes, formatUpdateSource, useAvailableUpdates, useUpdaterStore } from "@/store/useUpdaterStore";

export function SettingsUpdateSection() {
  const snapshot = useUpdaterStore((s) => s.snapshot);
  const actionError = useUpdaterStore((s) => s.actionError);
  const catalogCheckError = useUpdaterStore((s) => s.catalogCheckError);
  const busyAction = useUpdaterStore((s) => s.busyAction);
  const refresh = useUpdaterStore((s) => s.refresh);
  const checkForUpdates = useUpdaterStore((s) => s.checkForUpdates);
  const cancelDownload = useUpdaterStore((s) => s.cancelDownload);
  const installUpdate = useUpdaterStore((s) => s.installUpdate);
  const setAutoCheck = useUpdaterStore((s) => s.setAutoCheck);
  const setChannel = useUpdaterStore((s) => s.setChannel);
  const openModal = useUpdaterStore((s) => s.openModal);
  const { appUpdate, modelUpdates, pluginUpdates } = useAvailableUpdates();
  const extraUpdatesCount = modelUpdates.length + pluginUpdates.length;
  const extraUpdatesText = [
    modelUpdates.length > 0 ? `${modelUpdates.length} 个本地模型` : "",
    pluginUpdates.length > 0 ? `${pluginUpdates.length} 个官方插件` : "",
  ].filter(Boolean).join("与");

  useEffect(() => {
    if (!snapshot) void refresh();
  }, [refresh, snapshot]);

  const phase = snapshot?.phase ?? "idle";
  const checking = phase === "checking";
  const downloading = phase === "downloading";
  const verifying = phase === "verifying";
  const ready = phase === "ready";
  const activeAvailable = (downloading || verifying || ready) ? (snapshot?.available ?? null) : appUpdate;
  const totalBytes = snapshot?.totalBytes || activeAvailable?.sizeBytes || 0;
  const percent = totalBytes > 0
    ? Math.min(100, Math.round(((snapshot?.downloadedBytes ?? 0) / totalBytes) * 100))
    : 0;
  const errorText = actionError || snapshot?.error || catalogCheckError || "";
  const sourceLabel = formatUpdateSource(snapshot?.source);

  const statusMessage = errorText
    ? <span role="alert" className="text-[var(--color-err)]">{errorText}</span>
    : ready && activeAvailable
      ? `v${activeAvailable.version} 安装包已就绪，点击即可安装`
      : activeAvailable && phase === "available"
        ? extraUpdatesCount > 0
          ? `发现新版本 v${activeAvailable.version} 及 ${extraUpdatesText}更新`
          : `发现新版本 v${activeAvailable.version}（${formatBytes(activeAvailable.sizeBytes)}）`
        : extraUpdatesCount > 0
          ? phase === "upToDate"
            ? `软件已是最新 · ${extraUpdatesText}可更新`
            : `发现 ${extraUpdatesText}可更新`
          : phase === "upToDate"
            ? `软件、本地模型与插件均已是当前通道最新${sourceLabel ? ` · ${sourceLabel}` : ""}`
            : undefined;

  return (
    <Group title="软件更新">
      <Row
        label="当前版本"
        message={statusMessage}
      >
        <span className="inline-flex items-center gap-1.5 text-[13px] tabular-nums text-[var(--color-fg-muted)]">
          <span>{snapshot ? `v${snapshot.currentVersion}` : "读取中…"}</span>
          {snapshot?.currentVersion.includes("-") && (
            <Pill className="px-1.5 py-px text-[11px]">测试版</Pill>
          )}
        </span>
        {downloading ? (
          <>
            <Button size="sm" onClick={openModal}>
              下载中 {percent}%
            </Button>
            <Button size="sm" variant="text" onClick={() => void cancelDownload()}>
              取消
            </Button>
          </>
        ) : verifying ? (
          <Button size="sm" disabled>
            正在校验…
          </Button>
        ) : ready && activeAvailable ? (
          <>
            <Button size="sm" onClick={openModal}>
              查看日志
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={busyAction === "installing"}
              onClick={() => void installUpdate()}
            >
              {isMacOS ? "打开安装包" : "立即安装"}
            </Button>
          </>
        ) : activeAvailable ? (
          <Button size="sm" variant="primary" onClick={openModal}>
            {extraUpdatesCount > 0 ? "查看更新" : `查看 v${activeAvailable.version}`}
          </Button>
        ) : extraUpdatesCount > 0 ? (
          <Button size="sm" variant="primary" onClick={openModal}>
            {modelUpdates.length > 0 && pluginUpdates.length > 0
              ? `查看 ${extraUpdatesCount} 项更新`
              : pluginUpdates.length > 0
                ? `查看 ${pluginUpdates.length} 个插件更新`
                : `查看 ${modelUpdates.length} 个模型更新`}
          </Button>
        ) : (
          <Button size="sm" disabled={checking} onClick={() => void checkForUpdates(true)}>
            {checking ? "检查中…" : "检查更新"}
          </Button>
        )}
      </Row>

      {(downloading || verifying) && (
        <div className="flex items-center gap-3 py-2">
          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--color-surface-strong)]">
            <div
              className="h-full rounded-full bg-[var(--color-accent)] transition-[width] duration-150"
              style={{ width: `${verifying ? 100 : percent}%` }}
            />
          </div>
          <span className="shrink-0 text-xs tabular-nums text-[var(--color-fg-subtle)]">
            {verifying
              ? "校验中…"
              : `${formatBytes(snapshot?.downloadedBytes ?? 0)} / ${formatBytes(totalBytes)}`}
          </span>
        </div>
      )}

      <Row
        label="更新通道"
        disabled={checking || downloading || verifying}
        hint="正式版仅接收稳定发行版；测试版可提前体验 beta 版本，同时也会收到更新的正式版。"
      >
        <Tabs<UpdaterChannel>
          variant="view"
          ariaLabel="更新通道"
          tabs={[
            { key: "stable", label: "正式版", disabled: checking || downloading || verifying },
            { key: "beta", label: "测试版", disabled: checking || downloading || verifying },
          ]}
          active={snapshot?.effectiveChannel ?? "stable"}
          onChange={(channel) => void setChannel(channel)}
        />
      </Row>

      <Row
        label="自动检查更新"
        hint="默认开启。启动时及后台定期静默检查软件本体、已安装本地模型与官方插件，不打断当前工作。"
      >
        <Switch
          checked={snapshot?.autoCheck ?? true}
          label="自动检查更新"
          onChange={(checked) => void setAutoCheck(checked)}
        />
      </Row>
    </Group>
  );
}
