import { create } from "zustand";
import { t } from "@/i18n";
import {
  CMD,
  cmd,
  type ExecutionMode,
  type ExecutionModeSwitchResponse,
  type ExecutionModeWarnings,
} from "@/lib/tauri";
import { notify, notifyError } from "@/store/useToastStore";

const EMPTY_WARNINGS: ExecutionModeWarnings = {
  missingLocalAsr: false,
  missingLocalLlm: false,
  missingCloudAsr: false,
  missingCloudLlm: false,
};

export const EXECUTION_MODE_LABELS: Record<ExecutionMode, string> = {
  get custom() {
    return t("common.executionMode.custom");
  },
  get local() {
    return t("common.executionMode.local");
  },
  get cloud() {
    return t("common.executionMode.cloud");
  },
};

export const EXECUTION_MODE_DESCRIPTIONS: Record<ExecutionMode, string> = {
  get custom() {
    return t("common.executionMode.customDesc");
  },
  get local() {
    return t("common.executionMode.localDesc");
  },
  get cloud() {
    return t("common.executionMode.cloudDesc");
  },
};

function parseMode(raw: unknown): ExecutionMode {
  if (raw === "local" || raw === "cloud" || raw === "custom") return raw;
  return "custom";
}

type ExecutionModeApplier = (response: ExecutionModeSwitchResponse) => void;
let registeredApplier: ExecutionModeApplier | null = null;
let lastAppliedSwitchId: number | undefined;

/** 由 settingsBridge 注册跨 store 水合器，保持本 store 为纯叶子模块、避免循环依赖。 */
export function registerExecutionModeApplier(applier: ExecutionModeApplier) {
  registeredApplier = applier;
}

interface ExecutionModeState {
  mode: ExecutionMode;
  switching: boolean;
  warnings: ExecutionModeWarnings;
  switchMode: (target: ExecutionMode) => Promise<void>;
}

export function hydrateExecutionMode(raw: Record<string, unknown> | undefined) {
  const mode = parseMode(raw?.mode);
  useExecutionModeStore.setState({ mode });
}

/** 统一吸收后端返回的模式切换快照（主窗口主动切换或悬浮球/托盘触发均走此路径）。 */
export function applyExecutionModeResponse(response: ExecutionModeSwitchResponse) {
  if (typeof response.switchId === "number" && response.switchId === lastAppliedSwitchId) {
    return;
  }
  if (typeof response.switchId === "number") {
    lastAppliedSwitchId = response.switchId;
  }
  registeredApplier?.(response);
  useExecutionModeStore.setState({
    mode: parseMode(response.mode),
    warnings: response.warnings ?? EMPTY_WARNINGS,
    switching: false,
  });
}

export const useExecutionModeStore = create<ExecutionModeState>((set, get) => ({
  mode: "custom",
  switching: false,
  warnings: EMPTY_WARNINGS,
  switchMode: async (target) => {
    if (get().mode === target || get().switching) return;
    set({ switching: true });
    try {
      const response = await cmd<ExecutionModeSwitchResponse>(CMD.setExecutionMode, { mode: target });
      applyExecutionModeResponse(response);
      if (target === "local") {
        const missing: string[] = [];
        if (response.warnings?.missingLocalAsr) missing.push(t("common.executionMode.missingLocalAsr"));
        if (response.warnings?.missingLocalLlm) missing.push(t("common.executionMode.missingLocalLlm"));
        notify(
          missing.length
            ? t("common.executionMode.switchedLocalMissing", { missing: missing.join(t("common.listSep")) })
            : t("common.executionMode.switchedLocal"),
          "info",
        );
      } else if (target === "cloud") {
        const missing: string[] = [];
        if (response.warnings?.missingCloudAsr) missing.push(t("common.executionMode.missingCloudAsr"));
        if (response.warnings?.missingCloudLlm) missing.push(t("common.executionMode.missingCloudLlm"));
        notify(
          missing.length
            ? t("common.executionMode.switchedCloudMissing", { missing: missing.join(t("common.listSep")) })
            : t("common.executionMode.switchedCloud"),
          "info",
        );
      } else {
        notify(t("common.executionMode.switchedCustom"), "info");
      }
    } catch (error) {
      set({ switching: false });
      notifyError(t("common.executionMode.switchFailed", { error: String(error) }));
    }
  },
}));
