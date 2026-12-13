import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, History, Minus, Square, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Modal } from "@/components/ui/Modal";
import { Tooltip } from "@/components/ui/Tooltip";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { useUiStore } from "@/store/useUiStore";
import { useAvailableUpdates, useUpdaterStore } from "@/store/useUpdaterStore";
import { HistoryView } from "@/views/HistoryView";
import { ExecutionModeQuickSwitch } from "./ExecutionModeQuickSwitch";
import { SIMPLE_NAV } from "./navConfig";
import { AppMark } from "./AppMark";

const appWindow = getCurrentWindow();
const POPOVER_CLOSE_MS = 125;

/**
 * 标题栏。专业模式只有品牌与窗口按钮；简单模式把功能切换与末位「设置」放进标题栏中部，
 * 右上角仅保留系统窗口按钮。macOS 只在简单模式出现，左侧留给系统红绿灯，不放品牌。
 */
export function Titlebar({ onboardingOpen = false }: { onboardingOpen?: boolean }) {
  const mode = useUiStore((s) => s.layoutMode);
  const view = useUiStore((s) => s.view);
  const setView = useUiStore((s) => s.setView);
  const proModeTipOpen = useUiStore((s) => s.proModeTipOpen);
  const dismissProModeTip = useUiStore((s) => s.dismissProModeTip);
  const openUpdateModal = useUpdaterStore((s) => s.openModal);
  const { hasAny: hasAvailableUpdate } = useAvailableUpdates();
  const tipRef = useRef<HTMLDivElement>(null);
  const [maximized, setMaximized] = useState(false);
  const [historyOpen, setHistoryOpen] = useState(false);
  // 关闭/最小化后窗口离开视野,WebView 收不到 mouseleave,:hover 会残留;
  // 点击时先压制 hover 样式,等鼠标真正在标题栏移动时再恢复。
  const [hoverMuted, setHoverMuted] = useState(false);

  const simple = mode === "simple" && !onboardingOpen;
  const showTip = simple && proModeTipOpen;
  const [tipRendered, setTipRendered] = useState(showTip);

  useEffect(() => {
    if (showTip) {
      setTipRendered(true);
      return;
    }
    const timer = window.setTimeout(() => setTipRendered(false), POPOVER_CLOSE_MS);
    return () => window.clearTimeout(timer);
  }, [showTip]);

  useEffect(() => {
    if (!showTip) return;
    const onPointerDown = (event: PointerEvent) => {
      if (tipRef.current && !tipRef.current.contains(event.target as Node)) {
        dismissProModeTip();
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") dismissProModeTip();
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [showTip, dismissProModeTip]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    const sync = async () => {
      try {
        setMaximized(await appWindow.isMaximized());
      } catch {
        /* noop */
      }
    };
    sync();
    appWindow.onResized(sync).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  return (
    <div
      data-tauri-drag-region
      className={cn(
        "relative z-[var(--z-titlebar)] flex h-[var(--titlebar-h)] flex-none items-center border-b border-[var(--color-line)] bg-[var(--color-bg-titlebar)] select-none transition-colors duration-[var(--dur-fast)]",
        isMacOS ? "pl-[78px]" : "pl-4",
      )}
    >
      {!isMacOS && (
        <div data-tauri-drag-region className="flex min-w-[104px] items-center gap-2 pr-2">
          <AppMark />
          <span data-tauri-drag-region className="hidden text-[13px] font-semibold tracking-tight text-[var(--color-fg)] sm:inline">说吧!</span>
        </div>
      )}

      {simple ? (
        <nav aria-label="功能" data-tauri-drag-region className="flex flex-1 justify-center gap-1">
          {SIMPLE_NAV.map((item) => {
            const active = view === item.view;
            const attachTip = item.view === "settings" && showTip;
            return (
              <div key={item.view} className="no-drag relative" ref={attachTip ? tipRef : undefined}>
                <button
                  type="button"
                  aria-current={active ? "page" : undefined}
                  onClick={() => setView(item.view)}
                  className={cn(
                    "inline-flex h-[28px] cursor-pointer items-center gap-1.5 rounded-[var(--radius-sm)] border px-3 text-[12.5px] transition-colors duration-[var(--dur-base)]",
                    "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                    active
                      ? "border-[var(--accent-soft-border)] bg-[var(--accent-soft)] font-medium text-[var(--color-accent-text)]"
                      : "border-transparent text-[var(--color-fg-muted)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
                  )}
                >
                  {item.icon && <span className="h-[13.5px] w-[13.5px] flex-none">{item.icon}</span>}
                  <span>{item.label}</span>
                </button>
                {item.view === "settings" && tipRendered && (
                  <div className="no-drag pointer-events-none absolute top-[calc(100%+10px)] left-1/2 z-[var(--z-popover)] -translate-x-1/2">
                    <div
                      role="status"
                      aria-label="专业模式切换提示"
                      data-state={showTip ? "open" : "closed"}
                      onAnimationEnd={() => {
                        if (!showTip) setTipRendered(false);
                      }}
                      className="dropdown-menu-panel [--dropdown-origin:top] pointer-events-auto relative w-[264px] rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] p-3.5 text-left shadow-[var(--shadow-popover)]"
                    >
                      <span
                        aria-hidden
                        className="absolute -top-[5px] left-1/2 h-2.5 w-2.5 -translate-x-1/2 rotate-45 border-t border-l border-[var(--color-line-strong)] bg-[var(--color-overlay)]"
                      />
                      <p className="text-[13px] font-semibold text-[var(--color-fg)]">想尝试更多进阶功能？</p>
                      <p className="mt-1 text-xs leading-relaxed text-[var(--color-fg-muted)]">
                        可在「设置」里切换到专业模式，解锁听写历史、应用规则、快捷键方案与高级调试。
                      </p>
                      <div className="mt-3 flex items-center justify-end gap-2">
                        <Button
                          size="sm"
                          variant="text"
                          onClick={() => setView("settings")}
                        >
                          去设置
                        </Button>
                        <Button
                          size="sm"
                          variant="primary"
                          onClick={dismissProModeTip}
                        >
                          知道了
                        </Button>
                      </div>
                    </div>
                  </div>
                )}
              </div>
            );
          })}
        </nav>
      ) : (
        <div data-tauri-drag-region className="flex-1 self-stretch" />
      )}

      {simple && (
        <div className={cn("no-drag flex items-center gap-1.5", isMacOS ? "pr-3" : "pr-1.5")}>
          {hasAvailableUpdate && (
            <button
              type="button"
              aria-label="查看可用更新"
              onClick={openUpdateModal}
              className="inline-flex h-[26px] cursor-pointer items-center gap-1.5 rounded-[var(--radius-sm)] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)] px-2.5 text-xs font-medium text-[var(--color-accent-text)] transition-colors duration-[var(--dur-fast)] hover:bg-[var(--accent-soft-strong)] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]"
            >
              <span aria-hidden className="h-1.5 w-1.5 rounded-full bg-[var(--color-accent)]" />
              <span>有更新</span>
            </button>
          )}
          <ExecutionModeQuickSwitch variant="titlebar" />
          <Tooltip content="听写历史">
            <IconButton label="听写历史" size="sm" onClick={() => setHistoryOpen(true)}>
              <History className="h-[15px] w-[15px]" strokeWidth={1.7} aria-hidden />
            </IconButton>
          </Tooltip>
        </div>
      )}

      {!isMacOS && <div
        className="flex h-full items-stretch"
        onPointerMove={hoverMuted ? () => setHoverMuted(false) : undefined}
      >
        <TitleBtn
          label="最小化"
          hoverMuted={hoverMuted}
          onClick={() => {
            setHoverMuted(true);
            appWindow.minimize();
          }}
        >
          <Minus className="h-3 w-3" strokeWidth={1.4} aria-hidden />
        </TitleBtn>
        <TitleBtn
          label={maximized ? "还原" : "最大化"}
          hoverMuted={hoverMuted}
          onClick={() => appWindow.toggleMaximize()}
        >
          {maximized ? <Copy className="h-3 w-3" strokeWidth={1.25} aria-hidden /> : <Square className="h-3 w-3" strokeWidth={1.25} aria-hidden />}
        </TitleBtn>
        <TitleBtn
          label="关闭"
          close
          hoverMuted={hoverMuted}
          onClick={() => {
            setHoverMuted(true);
            appWindow.close();
          }}
        >
          <X className="h-3 w-3" strokeWidth={1.4} aria-hidden />
        </TitleBtn>
      </div>}
      {simple && (
        <Modal
          open={historyOpen}
          onClose={() => setHistoryOpen(false)}
          title="听写历史"
          className="h-[80vh] max-h-[720px] max-w-[920px]"
        >
          <HistoryView />
        </Modal>
      )}
    </div>
  );
}

function TitleBtn({
  label,
  onClick,
  close,
  hoverMuted,
  children,
}: {
  label: string;
  onClick: () => void;
  close?: boolean;
  hoverMuted?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={onClick}
      className={cn(
        "no-drag grid h-full w-[40px] place-items-center text-[var(--color-fg-muted)] transition-colors duration-[var(--dur-fast)]",
        !hoverMuted &&
          (close
            ? "hover:bg-[#e1394b] hover:text-white"
            : "hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"),
      )}
    >
      {children}
    </button>
  );
}
