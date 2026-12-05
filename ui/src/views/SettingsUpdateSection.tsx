import { useEffect } from "react";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { Pill } from "@/components/ui/Pill";
import { Switch } from "@/components/ui/Switch";
import { Tabs } from "@/components/ui/Tabs";
import type { UpdaterChannel } from "@/lib/tauri";
import { isMacOS } from "@/lib/platform";
import { formatBytes, formatUpdateSource, useUpdaterStore } from "@/store/useUpdaterStore";

export function SettingsUpdateSection() {
  const snapshot = useUpdaterStore((s) => s.snapshot);
  const actionError = useUpdaterStore((s) => s.actionError);
  const busyAction = useUpdaterStore((s) => s.busyAction);
  const refresh = useUpdaterStore((s) => s.refresh);
  const checkForUpdates = useUpdaterStore((s) => s.checkForUpdates);
  const cancelDownload = useUpdaterStore((s) => s.cancelDownload);
  const installUpdate = useUpdaterStore((s) => s.installUpdate);
  const setAutoCheck = useUpdaterStore((s) => s.setAutoCheck);
  const setChannel = useUpdaterStore((s) => s.setChannel);
  const openModal = useUpdaterStore((s) => s.openModal);

  useEffect(() => {
    if (!snapshot) void refresh();
  }, [refresh, snapshot]);

  const phase = snapshot?.phase ?? "idle";
  const available = snapshot?.available ?? null;
  const checking = phase === "checking";
  const downloading = phase === "downloading";
  const verifying = phase === "verifying";
  const ready = phase === "ready";
  const totalBytes = snapshot?.totalBytes || available?.sizeBytes || 0;
  const percent = totalBytes > 0
    ? Math.min(100, Math.round(((snapshot?.downloadedBytes ?? 0) / totalBytes) * 100))
    : 0;
  const errorText = actionError || snapshot?.error || "";
  const sourceLabel = formatUpdateSource(snapshot?.source);

  const statusMessage = errorText
    ? <span role="alert" className="text-[var(--color-err)]">{errorText}</span>
    : ready && available
      ? `v${available.version} 安装包已就绪，点击即可安装`
      : available && phase === "available"
        ? `发现新版本 v${available.version}（${formatBytes(available.sizeBytes)}）`
        : phase === "upToDate"
          ? `已是当前通道最新版本${sourceLabel ? ` · ${sourceLabel}` : ""}`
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
        ) : ready && available ? (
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
        ) : available ? (
          <Button size="sm" variant="primary" onClick={openModal}>
            查看 v{available.version}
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
        label="启动时自动检查更新"
        hint="应用启动后在后台静默检查新版本，不打断当前工作。"
      >
        <Switch
          checked={snapshot?.autoCheck ?? true}
          label="启动时自动检查更新"
          onChange={(checked) => void setAutoCheck(checked)}
        />
      </Row>
    </Group>
  );
}
