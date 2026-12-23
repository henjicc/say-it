import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { PLUGIN_SKILL_META } from "@site/generated/pluginSkillMeta";
import { REPO_LINKS } from "@site/lib/releases";
import { DownloadIcon } from "./Icons";

const EXIT_DURATION_MS = 200;

export function PluginSkillModal({
  open,
  messages,
  onClose,
}: {
  open: boolean;
  messages: SiteMessages;
  onClose: () => void;
}) {
  const modal = messages.onlineDemo.skillModal;
  const [mounted, setMounted] = useState(open);
  const [visible, setVisible] = useState(false);

  useEffect(() => {
    if (open) {
      setMounted(true);
      let frame2 = 0;
      const frame1 = window.requestAnimationFrame(() => {
        frame2 = window.requestAnimationFrame(() => setVisible(true));
      });
      return () => {
        window.cancelAnimationFrame(frame1);
        window.cancelAnimationFrame(frame2);
      };
    }

    setVisible(false);
    const timer = window.setTimeout(() => setMounted(false), EXIT_DURATION_MS);
    return () => window.clearTimeout(timer);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  if (!mounted) return null;

  return (
    <div
      className={`modal-backdrop fixed inset-0 z-50 flex items-center justify-center px-4 ${visible ? "is-open" : ""}`}
      role="dialog"
      aria-modal="true"
      aria-labelledby="skill-modal-title"
      onClick={onClose}
    >
      <div
        className={`modal-card relative w-full max-w-[440px] rounded-[14px] border p-5 text-left select-text sm:p-6 ${visible ? "is-open" : ""}`}
        style={{
          background: "var(--si-overlay)",
          borderColor: "var(--si-line-strong)",
          boxShadow: "var(--si-shadow)",
        }}
        onClick={(event) => event.stopPropagation()}
      >
        {/* 顶行：标题 + 自动同步的版本号 + 关闭按钮 */}
        <div className="flex items-start justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2">
            <h3
              id="skill-modal-title"
              className="text-lg font-semibold tracking-tight"
              style={{ color: "var(--si-fg)" }}
            >
              {modal.title}
            </h3>
            <span
              className="si-mono rounded-[5px] border px-1.5 py-0.5 text-xs font-medium"
              style={{
                background: "var(--si-accent-soft)",
                borderColor: "var(--si-accent-border)",
                color: "var(--si-accent-text)",
              }}
            >
              v{PLUGIN_SKILL_META.version}
            </span>
          </div>

          <button
            type="button"
            onClick={onClose}
            aria-label={modal.closeLabel}
            className="si-ghost flex h-7 w-7 flex-none items-center justify-center text-sm leading-none"
          >
            ×
          </button>
        </div>

        {/* 简介 */}
        <p className="mt-3 text-sm leading-relaxed" style={{ color: "var(--si-fg-muted)" }}>
          {modal.summary}
        </p>

        {/* 下载与规范按钮 */}
        <div className="mt-5 flex flex-col gap-2.5 sm:flex-row sm:items-center">
          <a
            href={PLUGIN_SKILL_META.zipPath.replace(/^\//, "")}
            download={PLUGIN_SKILL_META.downloadFilename}
            className="si-btn inline-flex h-10 items-center justify-center gap-2 px-4 text-sm font-medium no-underline sm:flex-1"
          >
            <DownloadIcon className="h-4 w-4" />
            <span>
              {modal.downloadBtn} ({PLUGIN_SKILL_META.sizeKb} KB)
            </span>
          </a>

          <a
            href={REPO_LINKS.plugins}
            target="_blank"
            rel="noreferrer"
            className="si-ghost inline-flex h-10 items-center justify-center px-3.5 text-sm no-underline"
          >
            {modal.specLink} ↗
          </a>
        </div>

        {/* 底部 Agent 安装提示 */}
        <div
          className="mt-4 rounded-[9px] border px-3.5 py-3 text-xs leading-relaxed"
          style={{
            background: "var(--si-stage)",
            borderColor: "var(--si-line)",
            color: "var(--si-fg-muted)",
          }}
        >
          <span className="font-semibold" style={{ color: "var(--si-fg)" }}>
            {modal.agentTipTitle}
          </span>
          <span className="ml-1.5">{modal.agentTipBody}</span>
        </div>
      </div>
    </div>
  );
}
