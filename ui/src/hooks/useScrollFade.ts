import { useCallback, useEffect, useState, type RefCallback, type RefObject } from "react";

const EDGE_THRESHOLD_PX = 4;

/**
 * 监听纵向滚动容器的可滚动边界，仅在顶部/底部确实还有隐藏内容时
 * 设置 `data-fade-top` / `data-fade-bottom` 触发边缘羽化渐隐。
 * 使用 callback ref 兼容弹窗、分栏切页等条件挂载容器，滚动过程直接写 DOM data 属性，零 React 重渲染。
 */
export function useScrollFade<T extends HTMLElement = HTMLDivElement>(
  externalRef?: RefObject<T | null>,
  attributeTargetRef?: RefObject<HTMLElement | null>,
): RefCallback<T> {
  const [node, setNode] = useState<T | null>(null);

  const refCallback = useCallback<RefCallback<T>>(
    (el) => {
      if (externalRef) {
        externalRef.current = el;
      }
      setNode(el);
    },
    [externalRef],
  );

  useEffect(() => {
    const el = node;
    if (!el) return;

    let raf = 0;
    let scheduled = false;
    const sync = () => {
      const target = attributeTargetRef?.current ?? el;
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

    sync();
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

    return () => {
      if (scheduled && raf) window.cancelAnimationFrame(raf);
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
      }
    };
  }, [node, attributeTargetRef]);

  return refCallback;
}
