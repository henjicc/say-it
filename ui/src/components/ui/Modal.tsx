import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { X } from "lucide-react";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { isImeComposing } from "@/lib/ime";
import { IconButton } from "./IconButton";
import { ScrollFade } from "./ScrollFade";

const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]';
const EXIT_FALLBACK_MS = 260;

/** 已打开的弹窗按打开顺序排列；Esc 只交给最上面那个，它关不掉时也不往下传。 */
const openModals: object[] = [];

function focusableIn(dialog: HTMLElement) {
  return Array.from(dialog.querySelectorAll<HTMLElement>(FOCUSABLE)).filter((element) => element.tabIndex >= 0);
}

/**
 * 可复用模态框：默认覆盖视口，也可限制在父容器内。不传 `onClose` 时只能由内容自己结束，Esc、点遮罩都关不掉，也不显示关闭按钮。
 * 默认自带标准内容留白（`p-5`）并与标题栏、底栏共享 `px-5` 水平对齐基准；
 * 需要通栏工具栏或分栏布局的工作台弹窗显式传 `padded={false}`。
 */
export function Modal({
  open,
  onClose,
  title,
  footer,
  padded = true,
  children,
  className,
  bodyClassName,
  overlayClassName,
  scope = "viewport",
  showHeader,
  showCloseButton = true,
  ariaLabel,
}: {
  open: boolean;
  onClose?: () => void;
  title?: React.ReactNode;
  footer?: React.ReactNode;
  padded?: boolean;
  children: React.ReactNode;
  className?: string;
  bodyClassName?: string;
  overlayClassName?: string;
  scope?: "viewport" | "container";
  showHeader?: boolean;
  showCloseButton?: boolean;
  ariaLabel?: string;
}) {
  const t = useT();
  const [rendered, setRendered] = useState(open);
  // 打开当帧即同步挂载，避免经由 useEffect 晚一帧才进入入场动画。
  if (open && !rendered) setRendered(true);
  const visualState = {
    title,
    footer,
    padded,
    children,
    className,
    bodyClassName,
    overlayClassName,
    scope,
    showHeader,
    showCloseButton,
    ariaLabel,
  };
  const lastOpenVisualState = useRef(visualState);
  const dialogRef = useRef<HTMLDivElement>(null);
  // 打开前的焦点要在打开那次渲染里记下：内容里的 autoFocus 在提交时就抢走焦点，早于任何 effect。
  const wasOpen = useRef(false);
  const restoreFocus = useRef<HTMLElement | null>(null);
  if (open && !wasOpen.current) restoreFocus.current = document.activeElement as HTMLElement | null;
  wasOpen.current = open;

  // 调用方通常会在关闭时同时清空消息或选中项。退出动画期间继续使用最后一次
  // 打开状态的完整内容，避免正文先消失导致弹窗尺寸跳变。
  useLayoutEffect(() => {
    if (open) lastOpenVisualState.current = visualState;
  }, [ariaLabel, bodyClassName, children, className, footer, open, overlayClassName, padded, scope, showCloseButton, showHeader, title]);

  const stackToken = useRef({});
  useEffect(() => {
    if (!open) return;
    const token = stackToken.current;
    openModals.push(token);
    return () => {
      openModals.splice(openModals.indexOf(token), 1);
    };
  }, [open]);

  useEffect(() => {
    if (!open || !onClose) return;
    const onKey = (e: KeyboardEvent) => {
      if (isImeComposing(e)) return;
      if (e.key === "Escape" && openModals.at(-1) === stackToken.current) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  // 打开时把焦点移进对话框（内容里有 autoFocus 的保留它），关闭后还给打开前的元素。
  // 均传 preventScroll，避免关闭恢复焦点时触发底层页面意外滚动重绘。
  useEffect(() => {
    const dialog = dialogRef.current;
    if (!open || !rendered || !dialog) return;
    if (!dialog.contains(document.activeElement)) {
      (focusableIn(dialog)[0] ?? dialog).focus({ preventScroll: true });
    }
    const previous = restoreFocus.current;
    return () => {
      if (previous?.isConnected) previous.focus({ preventScroll: true });
    };
  }, [open, rendered]);

  // Tab 只在对话框内循环。
  const onDialogKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Tab") return;
    const items = focusableIn(event.currentTarget);
    if (items.length === 0) {
      event.preventDefault();
      return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement;
    if (event.shiftKey && (active === first || active === event.currentTarget)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  };

  // 退场优先由 panel 的 animationend 驱动卸载，兜底定时器仅防止无动画环境（如测试）残留 DOM。
  useEffect(() => {
    if (open || !rendered) return;
    const timer = window.setTimeout(() => setRendered(false), EXIT_FALLBACK_MS);
    return () => window.clearTimeout(timer);
  }, [open, rendered]);

  if (!rendered) return null;

  const visuals = open ? visualState : lastOpenVisualState.current;
  const shouldShowHeader = visuals.showHeader ?? Boolean(visuals.title);
  const state = open ? "open" : "closed";

  const overlay = (
    <div
      className={cn(
        "inset-0 z-[var(--z-modal)] grid place-items-center p-6",
        !open && "pointer-events-none",
        visuals.scope === "viewport" ? "fixed" : "absolute",
        visuals.overlayClassName,
      )}
      onClick={onClose}
    >
      <div
        aria-hidden="true"
        data-state={state}
        className="modal-scrim absolute inset-0 bg-[var(--color-scrim)]"
      />
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        tabIndex={-1}
        aria-label={visuals.ariaLabel}
        data-state={state}
        onAnimationEnd={(event) => {
          if (event.target === event.currentTarget && !open) setRendered(false);
        }}
        className={cn(
          "modal-panel relative z-[1] flex max-h-[85vh] w-full max-w-3xl flex-col overflow-hidden rounded-[var(--radius-lg)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] shadow-[var(--shadow-popover)] outline-none",
          visuals.className,
        )}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={onDialogKeyDown}
      >
        {shouldShowHeader && (
          <div className="flex shrink-0 items-center justify-between border-b border-[var(--color-line)] px-5 py-3.5">
            <h3 className="text-[15px] font-semibold text-[var(--color-fg)]">{visuals.title}</h3>
            {visuals.showCloseButton && onClose && (
              <IconButton size="sm" label={t("common.action.close")} onClick={onClose}>
                <X className="h-4 w-4" strokeWidth={1.8} aria-hidden />
              </IconButton>
            )}
          </div>
        )}
        <ScrollFade
          className="flex-1"
          viewportClassName={cn(visuals.padded && "p-5", visuals.bodyClassName)}
        >
          {visuals.children}
        </ScrollFade>
        {visuals.footer && (
          <div className="flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-[var(--color-line)] px-5 py-3">
            {visuals.footer}
          </div>
        )}
      </div>
    </div>
  );

  // 视口级弹窗始终通过 Portal 挂载到 document.body，避免被 ScrollFade 的 mask-image 或动画 transform 裁剪与困在局部层叠上下文内。
  if (visuals.scope === "viewport" && typeof document !== "undefined") {
    return createPortal(overlay, document.body);
  }
  return overlay;
}
