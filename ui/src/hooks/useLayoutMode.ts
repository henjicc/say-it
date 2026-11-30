import { useEffect } from "react";
import { useUiStore, type LayoutMode } from "@/store/useUiStore";

/** 窗口宽度低于该值时强制落入简单模式，避免三栏挤压。 */
export const SIMPLE_BELOW = 720;
/** 窗口宽度达到该值后恢复用户偏好的模式；与 SIMPLE_BELOW 之间的缓冲避免拖动边缘时来回切换。 */
export const PRO_FROM = 800;

export function nextLayoutMode(current: LayoutMode, width: number, preferred: LayoutMode = "simple"): LayoutMode {
  if (width < SIMPLE_BELOW) return "simple";
  if (width >= PRO_FROM) return preferred;
  return current;
}

/** 宽窗尊重用户选择的简单/专业模式，极窄窗口自动回退到简单模式防止三栏挤压。 */
export function useLayoutMode() {
  const setLayoutMode = useUiStore((state) => state.setLayoutMode);
  const preferred = useUiStore((state) => state.preferredLayoutMode);
  useEffect(() => {
    const sync = () => {
      const state = useUiStore.getState();
      setLayoutMode(nextLayoutMode(state.layoutMode, window.innerWidth, state.preferredLayoutMode));
    };
    sync();
    window.addEventListener("resize", sync);
    return () => window.removeEventListener("resize", sync);
  }, [preferred, setLayoutMode]);
}
