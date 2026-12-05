import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { Button } from "@/components/ui/Button";
import { Modal } from "@/components/ui/Modal";
import { Pill } from "@/components/ui/Pill";
import { CMD, cmd } from "@/lib/tauri";
import { isMacOS } from "@/lib/platform";
import { formatBytes, formatUpdateSource, useUpdaterStore } from "@/store/useUpdaterStore";

function formatDate(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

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

  const available = snapshot?.available;
  const open = !suppressed && modalOpen && Boolean(available);
  if (!snapshot || !available) return null;

  const phase = snapshot.phase;
  const downloading = phase === "downloading";
  const verifying = phase === "verifying";
  const ready = phase === "ready";
  const totalBytes = snapshot.totalBytes || available.sizeBytes;
  const percent = totalBytes > 0
    ? Math.min(100, Math.round((snapshot.downloadedBytes / totalBytes) * 100))
    : 0;
  const errorText = actionError || snapshot.error;
  const sourceLabel = formatUpdateSource(snapshot.source);
  const pubDate = formatDate(available.pubDate);

  const openReleasePage = () => {
    void cmd(CMD.openExternalLink, { url: available.releaseUrl }).catch(() => {});
  };

  const footer = (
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
  );

  return (
    <Modal
      open={open}
      onClose={closeModal}
      title={
        <span className="inline-flex items-center gap-2">
          <span>发现新版本 v{available.version}</span>
          {available.prerelease && <Pill className="px-2 py-px text-[11px]">测试版</Pill>}
        </span>
      }
      footer={footer}
      className="max-w-lg"
    >
      <div className="flex flex-col gap-4">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-[var(--color-fg-subtle)] tabular-nums">
          <span>当前 v{snapshot.currentVersion} → v{available.version}</span>
          {pubDate && <span>发布于 {pubDate}</span>}
          <span>安装包 {formatBytes(available.sizeBytes)}</span>
          {sourceLabel && <span>源：{sourceLabel}</span>}
        </div>

        <div className="select-text text-[13px] leading-relaxed text-[var(--color-fg-muted)]">
          <Markdown
            remarkPlugins={[remarkGfm]}
            components={{
              h2: ({ children }) => <h4 className="mb-2 mt-4 first:mt-0 text-[13.5px] font-semibold text-[var(--color-fg)]">{children}</h4>,
              h3: ({ children }) => <h5 className="mb-1.5 mt-3.5 first:mt-0 text-[13px] font-semibold text-[var(--color-fg)]">{children}</h5>,
              p: ({ children }) => <p className="mb-2 last:mb-0">{children}</p>,
              ul: ({ children }) => <ul className="mb-2 list-disc space-y-1 pl-4 last:mb-0">{children}</ul>,
              ol: ({ children }) => <ol className="mb-2 list-decimal space-y-1 pl-4 last:mb-0">{children}</ol>,
              li: ({ children }) => <li className="leading-relaxed">{children}</li>,
              a: ({ href, children }) => (
                <a
                  href={href}
                  onClick={(event) => {
                    event.preventDefault();
                    if (href && /^https?:\/\//i.test(href)) {
                      void cmd(CMD.openExternalLink, { url: href }).catch(() => {});
                    }
                  }}
                  className="text-[var(--color-accent-text)] underline-offset-2 hover:underline"
                >
                  {children}
                </a>
              ),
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
            <div className="flex items-center justify-between text-xs text-[var(--color-fg-subtle)] tabular-nums">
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

        {errorText && (
          <p role="alert" className="text-xs leading-relaxed text-[var(--color-err)]">
            {errorText}
          </p>
        )}
      </div>
    </Modal>
  );
}
