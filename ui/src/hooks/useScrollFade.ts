import { useCallback, useLayoutEffect, useRef, type RefCallback, type RefObject } from "react";

const EDGE_THRESHOLD_PX = 4;

/**
 * 监听纵向滚动容器的可滚动边界，仅在顶部/底部确实还有隐藏内容时
 * 设置 `data-fade-top` / `data-fade-bottom` 触发边缘羽化渐隐。
 * 在 commit 阶段直接同步写 DOM data 属性，不触发额外 React 重渲染；
 * 首次绘制后再开启 `data-fade-ready`，避免弹窗打开或切页首帧触发 320ms mask-image 主线程逐帧重绘。
 */
export function useScrollFade<T extends HTMLElement = HTMLDivElement>(
  externalRef?: RefObject<T | null>,
  attributeTargetRef?: RefObject<HTMLElement | null>,
): RefCallback<T> {
  const nodeRef = useRef<T | null>(null);
  const attachedNodeRef = useRef<T | null>(null);
  const cleanupRef = useRef<(() => void) | null>(null);
  const mountedRef = useRef(false);

  const detach = useCallback(() => {
    cleanupRef.current?.();
    cleanupRef.current = null;
    attachedNodeRef.current = null;
  }, []);

  const attach = useCallback(
    (el: T | null) => {
      if (attachedNodeRef.current === el) return;
      detach();
      if (!el) return;
      attachedNodeRef.current = el;

      let raf = 0;
      let scheduled = false;
      let readyRaf1 = 0;
      let readyRaf2 = 0;

      const getTarget = () => attributeTargetRef?.current ?? el;

      const sync = () => {
        const target = getTarget();
        const overflow = el.scrollHeight - el.clientHeight;
        const scrollable = overflow > EDGE_THRESHOLD_PX;
        const fadeTop = scrollable && el.scrollTop > EDGE_THRESHOLD_PX;
        const fadeBottom =
          scrollable &&
          el.scrollTop + el.clientHeight < el.scrollHeight - EDGE_THRESHOLD_PX;

        if (scrollable) {
          if (target.dataset.scrollable !== "true") target.dataset.scrollable = "true";
        } else if (target.dataset.scrollable !== undefined) {
          delete target.dataset.scrollable;
        }

        if (fadeTop) {
          if (target.dataset.fadeTop !== "true") target.dataset.fadeTop = "true";
        } else if (target.dataset.fadeTop !== undefined) {
          delete target.dataset.fadeTop;
        }

        if (fadeBottom) {
          if (target.dataset.fadeBottom !== "true") target.dataset.fadeBottom = "true";
        } else if (target.dataset.fadeBottom !== undefined) {
          delete target.dataset.fadeBottom;
        }
      };

      const flush = () => {
        scheduled = false;
        raf = 0;
        sync();
      };

      const schedule = () => {
        if (scheduled) return;
        scheduled = true;
        if (typeof window.requestAnimationFrame === "function") {
          raf = window.requestAnimationFrame(flush);
        } else {
          flush();
        }
      };

      const initialTarget = getTarget();
      delete initialTarget.dataset.fadeReady;
      sync();

      // 首帧绘制完成后再启用羽化过渡，确保挂载当帧零 mask-image 重绘动画，后续滚动仍柔和淡入淡出。
      if (typeof window.requestAnimationFrame === "function") {
        readyRaf1 = window.requestAnimationFrame(() => {
          readyRaf1 = 0;
          readyRaf2 = window.requestAnimationFrame(() => {
            readyRaf2 = 0;
            if (attachedNodeRef.current === el) {
              getTarget().dataset.fadeReady = "true";
            }
          });
        });
      }

      el.addEventListener("scroll", schedule, { passive: true });
      el.addEventListener("transitionend", schedule, { passive: true });
      el.addEventListener("animationend", schedule, { passive: true });

      let resizeObserver: ResizeObserver | undefined;
      if (typeof ResizeObserver !== "undefined") {
        resizeObserver = new ResizeObserver(schedule);
        resizeObserver.observe(el);
      }

      let mutationObserver: MutationObserver | undefined;
      if (typeof MutationObserver !== "undefined") {
        mutationObserver = new MutationObserver(schedule);
        mutationObserver.observe(el, {
          childList: true,
          subtree: true,
          attributes: true,
          attributeFilter: ["class", "style", "aria-hidden", "open"],
        });
      }

      cleanupRef.current = () => {
        if (scheduled && raf) window.cancelAnimationFrame(raf);
        if (readyRaf1) window.cancelAnimationFrame(readyRaf1);
        if (readyRaf2) window.cancelAnimationFrame(readyRaf2);
        el.removeEventListener("scroll", schedule);
        el.removeEventListener("transitionend", schedule);
        el.removeEventListener("animationend", schedule);
        resizeObserver?.disconnect();
        mutationObserver?.disconnect();
        const target = attributeTargetRef?.current;
        if (target && target !== el) {
          delete target.dataset.scrollable;
          delete target.dataset.fadeTop;
          delete target.dataset.fadeBottom;
          delete target.dataset.fadeReady;
        } else {
          delete el.dataset.fadeReady;
        }
      };
    },
    [attributeTargetRef, detach],
  );

  useLayoutEffect(() => {
    mountedRef.current = true;
    attach(nodeRef.current);
    return () => {
      mountedRef.current = false;
      detach();
    };
  }, [attach, detach]);

  const refCallback = useCallback<RefCallback<T>>(
    (el) => {
      if (externalRef) {
        externalRef.current = el;
      }
      nodeRef.current = el;
      if (!el) {
        detach();
        return;
      }
      if (!mountedRef.current) return;
      if (!attributeTargetRef || attributeTargetRef.current) {
        attach(el);
      } else {
        queueMicrotask(() => {
          if (mountedRef.current && nodeRef.current === el) attach(el);
        });
      }
    },
    [attach, attributeTargetRef, detach, externalRef],
  );

  return refCallback;
}
