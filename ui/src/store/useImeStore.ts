import { create } from "zustand";
import { t } from "@/i18n";
import {
  CMD,
  IME_STATUS_CHANGED_EVENT,
  cmd,
  on,
  type ImePhase,
  type ImeSettings,
  type ImeStatus,
} from "@/lib/tauri";

export type ImeBusyAction = "enabling" | "disabling" | "saving" | null;
export type ImeErrorContext = "enable" | "disable" | "update" | "general";

export const DEFAULT_IME_SETTINGS: ImeSettings = {
  enabled: false,
  schemaId: "rime_ice",
  shuangpinScheme: null,
  learningEnabled: true,
  autocorrectEnabled: true,
  fuzzyPinyin: false,
  shiftToggleEn: true,
  pageSize: 7,
  screenHotwordsEnabled: true,
  aiRerankEnabled: true,
  aiCompletionEnabled: false,
  aiCorrectionEnabled: true,
  grammarModelEnabled: false,
};

export function isImeBusyPhase(phase?: ImePhase | null): boolean {
  return (
    phase === "downloading"
    || phase === "registering"
    || phase === "deploying"
    || phase === "unregistering"
  );
}

/** 将后端返回的原始错误转换成面向桌面用户的准确说明，按操作方向区分 UAC 取消文案。 */
export function formatImeError(
  raw: string | null | undefined,
  context: ImeErrorContext = "general",
): string {
  const message = (raw ?? "").trim();
  if (!message) return "";
  if (/取消|1223|cancelled|canceled|uac|用户拒绝|管理员授权/i.test(message)) {
    if (context === "enable") {
      return t("dictation.ime.uacCancelEnable");
    }
    if (context === "disable") {
      return t("dictation.ime.uacCancelDisable");
    }
    return t("dictation.ime.uacCancelGeneral");
  }
  return message;
}

export function formatImeBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

interface RefreshOptions {
  preserveError?: boolean;
  silent?: boolean;
}

interface ImeStoreState {
  status: ImeStatus | null;
  loading: boolean;
  busyAction: ImeBusyAction;
  actionError: string | null;
  version: number;
  applyStatus: (status: ImeStatus) => void;
  refresh: (options?: RefreshOptions) => Promise<ImeStatus | null>;
  enable: () => Promise<boolean>;
  disable: (unregister?: boolean) => Promise<boolean>;
  updateSettings: (patch: Partial<ImeSettings>) => Promise<boolean>;
  setGrammarModelEnabled: (enabled: boolean) => Promise<boolean>;
  clearError: () => void;
}

export const useImeStore = create<ImeStoreState>((set, get) => ({
  status: null,
  loading: false,
  busyAction: null,
  actionError: null,
  version: 0,

  applyStatus: (status) => {
    set((prev) => ({
      status,
      version: prev.version + 1,
      actionError: !status.lastError && (status.phase === "ready" || status.phase === "disabled")
        ? null
        : prev.actionError,
    }));
  },

  refresh: async (options) => {
    const reqVersion = get().version + 1;
    set({ loading: true, version: reqVersion });
    try {
      const status = await cmd<ImeStatus>(CMD.getImeStatus);
      const latest = get();
      // 请求期间已有更新的事件、刷新或写操作到达，丢弃过期快照避免异步乱序回写旧状态。
      if (latest.version !== reqVersion || latest.busyAction !== null) {
        if (latest.loading && latest.version === reqVersion) {
          set({ loading: false });
        }
        return latest.status;
      }
      set((prev) => ({
        status,
        loading: false,
        actionError: options?.preserveError
          ? prev.actionError
          : !status.lastError && (status.phase === "ready" || status.phase === "disabled")
            ? null
            : prev.actionError,
      }));
      return status;
    } catch (error) {
      const latest = get();
      if (latest.version !== reqVersion || latest.busyAction !== null) {
        return latest.status;
      }
      set((prev) => ({
        loading: false,
        actionError: options?.silent ? prev.actionError : formatImeError(String(error), "general"),
      }));
      return null;
    }
  },

  enable: async () => {
    if (get().busyAction !== null) return false;
    set((prev) => ({ busyAction: "enabling", actionError: null, version: prev.version + 1 }));
    try {
      const status = await cmd<ImeStatus>(CMD.enableIme);
      set((prev) => ({ status, busyAction: null, actionError: null, version: prev.version + 1 }));
      return true;
    } catch (error) {
      set((prev) => ({
        busyAction: null,
        actionError: formatImeError(String(error), "enable"),
        version: prev.version + 1,
      }));
      void get().refresh({ preserveError: true, silent: true });
      return false;
    }
  },

  disable: async (unregister = true) => {
    if (get().busyAction !== null) return false;
    set((prev) => ({ busyAction: "disabling", actionError: null, version: prev.version + 1 }));
    try {
      const status = await cmd<ImeStatus>(CMD.disableIme, { unregister });
      set((prev) => ({ status, busyAction: null, actionError: null, version: prev.version + 1 }));
      return true;
    } catch (error) {
      set((prev) => ({
        busyAction: null,
        actionError: formatImeError(String(error), "disable"),
        version: prev.version + 1,
      }));
      void get().refresh({ preserveError: true, silent: true });
      return false;
    }
  },

  updateSettings: async (patch) => {
    const current = get().status;
    if (!current || get().busyAction !== null) return false;
    const nextSettings: ImeSettings = {
      ...current.settings,
      ...patch,
    };
    set((prev) => ({ busyAction: "saving", actionError: null, version: prev.version + 1 }));
    try {
      const status = await cmd<ImeStatus>(CMD.updateImeSettings, { settings: nextSettings });
      set((prev) => ({ status, busyAction: null, actionError: null, version: prev.version + 1 }));
      return true;
    } catch (error) {
      set((prev) => ({
        busyAction: null,
        actionError: formatImeError(String(error), "update"),
        version: prev.version + 1,
      }));
      void get().refresh({ preserveError: true, silent: true });
      return false;
    }
  },

  setGrammarModelEnabled: async (enabled) => {
    if (!get().status || get().busyAction !== null) return false;
    set((prev) => ({ busyAction: "saving", actionError: null, version: prev.version + 1 }));
    try {
      const status = await cmd<ImeStatus>(CMD.setImeGrammarModel, { enabled });
      set((prev) => ({ status, busyAction: null, actionError: null, version: prev.version + 1 }));
      return true;
    } catch (error) {
      set((prev) => ({
        busyAction: null,
        actionError: formatImeError(String(error), "update"),
        version: prev.version + 1,
      }));
      void get().refresh({ preserveError: true, silent: true });
      return false;
    }
  },

  clearError: () => set({ actionError: null }),
}));

let subscriptionRefs = 0;
let unlistenFn: (() => void) | null = null;
let subscribePromise: Promise<void> | null = null;

/**
 * 引用计数式订阅后端 `ime-status-changed` 事件。
 * 主窗口、设置页与引导页任意一处挂载都可安全复用同一监听器，首次订阅失败后后续挂载可自动重试。
 */
export function retainImeEventSubscription(): () => void {
  subscriptionRefs += 1;
  if (subscriptionRefs > 0 && !subscribePromise && !unlistenFn) {
    subscribePromise = on<ImeStatus>(IME_STATUS_CHANGED_EVENT, (payload) => {
      useImeStore.getState().applyStatus(payload);
    })
      .then((unlisten) => {
        subscribePromise = null;
        if (subscriptionRefs > 0) {
          unlistenFn = unlisten;
        } else {
          unlisten();
        }
      })
      .catch(() => {
        subscribePromise = null;
      });
  }

  let released = false;
  return () => {
    if (released) return;
    released = true;
    subscriptionRefs = Math.max(0, subscriptionRefs - 1);
    if (subscriptionRefs === 0 && unlistenFn) {
      const dispose = unlistenFn;
      unlistenFn = null;
      dispose();
    }
  };
}
