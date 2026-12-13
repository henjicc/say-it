import { create } from "zustand";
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
  custom: "自定义",
  local: "纯本地",
  cloud: "纯云端",
};

export const EXECUTION_MODE_DESCRIPTIONS: Record<ExecutionMode, string> = {
  custom: "各用途自由搭配本地或云端模型",
  local: "全部能力仅用本地模型，数据绝不上传",
  cloud: "全部能力统一使用已配置的云端模型",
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
        if (response.warnings?.missingLocalAsr) missing.push("本地语音识别");
        if (response.warnings?.missingLocalLlm) missing.push("本地润色模型");
        notify(
          missing.length
            ? `已切换至纯本地（缺少${missing.join("、")}，可在「本地模型」安装）`
            : "已切换至纯本地模式（数据不上传云端）",
          "info",
        );
      } else if (target === "cloud") {
        const missing: string[] = [];
        if (response.warnings?.missingCloudAsr) missing.push("云端识别");
        if (response.warnings?.missingCloudLlm) missing.push("云端大模型");
        notify(
          missing.length
            ? `已切换至纯云端（尚未配置${missing.join("、")}密钥）`
            : "已切换至纯云端模式",
          "info",
        );
      } else {
        notify("已切回自定义模式，原模型搭配已还原", "info");
      }
    } catch (error) {
      set({ switching: false });
      notifyError(`切换运行模式失败：${String(error)}`);
    }
  },
}));
