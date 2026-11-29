import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, Minus, Square, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { useUiStore } from "@/store/useUiStore";
import { SIMPLE_NAV } from "./navConfig";
import { AppMark } from "./AppMark";

const appWindow = getCurrentWindow();

/**
 * 标题栏。专业模式只有品牌与窗口按钮；简单模式把功能切换与末位「设置」放进标题栏中部，
 * 右上角仅保留系统窗口按钮。macOS 只在简单模式出现，左侧留给系统红绿灯，不放品牌。
 */
export function Titlebar({ onboardingOpen = false }: { onboardingOpen?: boolean }) {
  const mode = useUiStore((s) => s.layoutMode);
  const view = useUiStore((s) => s.view);
  const setView = useUiStore((s) => s.setView);
  const [maximized, setMaximized] = useState(false);
  // 关闭/最小化后窗口离开视野,WebView 收不到 mouseleave,:hover 会残留;
  // 点击时先压制 hover 样式,等鼠标真正在标题栏移动时再恢复。
  const [hoverMuted, setHoverMuted] = useState(false);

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

  const simple = mode === "simple" && !onboardingOpen;

  return (
    <div
      data-tauri-drag-region
      className={cn(
        "relative z-[var(--z-titlebar)] flex h-[var(--titlebar-h)] flex-none items-center border-b border-[var(--color-line)] bg-[var(--color-bg-titlebar)] select-none transition-colors duration-[var(--dur-fast)]",
        isMacOS ? "pl-[78px]" : "pl-3.5",
      )}
    >
      {!isMacOS && (
        <div data-tauri-drag-region className="flex min-w-[106px] items-center gap-2 pr-2">
          <AppMark />
          <span data-tauri-drag-region className="hidden text-[12.5px] font-semibold tracking-tight text-[var(--color-fg)] sm:inline">说吧！</span>
        </div>
      )}

      {simple ? (
        <nav aria-label="功能" data-tauri-drag-region className="no-drag flex flex-1 justify-center gap-1">
          {SIMPLE_NAV.map((item) => {
            const active = view === item.view;
            return (
              <button
                key={item.view}
                type="button"
                aria-current={active ? "page" : undefined}
                onClick={() => setView(item.view)}
                className={cn(
                  "inline-flex h-[27px] cursor-pointer items-center gap-1.5 rounded-[var(--radius-sm)] border px-3 text-[12.5px] transition-colors duration-[var(--dur-fast)]",
                  "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                  active
                    ? "border-[var(--accent-soft-border)] bg-[var(--accent-soft)] font-medium text-[var(--color-accent-text)]"
                    : "border-transparent text-[var(--color-fg-muted)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
                )}
              >
                {item.icon && <span className="h-[13.5px] w-[13.5px] flex-none">{item.icon}</span>}
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>
      ) : (
        <div data-tauri-drag-region className="flex-1 self-stretch" />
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
