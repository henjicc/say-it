import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ImeSettings, ImeStatus } from "@/lib/tauri";
import { DEFAULT_IME_SETTINGS, useImeStore } from "@/store/useImeStore";
import { ImeSettingsPanel } from "./ImeSettingsPanel";

const invoke = vi.fn();
let statusListener: ((payload: ImeStatus) => void) | null = null;

vi.mock("@/lib/tauri", () => ({
  CMD: {
    getImeStatus: "get_ime_status",
    openExternalLink: "open_external_link",
    enableIme: "enable_ime",
    disableIme: "disable_ime",
    updateImeSettings: "update_ime_settings",
    setImeGrammarModel: "set_ime_grammar_model",
  },
  IME_STATUS_CHANGED_EVENT: "ime-status-changed",
  cmd: (...args: unknown[]) => invoke(...args),
  on: vi.fn(async (event: string, handler: (payload: ImeStatus) => void) => {
    if (event === "ime-status-changed") statusListener = handler;
    return () => {
      if (statusListener === handler) statusListener = null;
    };
  }),
}));

function makeStatus(overrides: Partial<ImeStatus> = {}, settingsOverrides: Partial<ImeSettings> = {}): ImeStatus {
  return {
    supported: true,
    enabled: false,
    registered: false,
    ipcRunning: false,
    pipeName: null,
    phase: "disabled",
    activeSessions: 0,
    focusedApp: null,
    asciiMode: false,
    protectedField: false,
    downloadProgress: null,
    lastError: null,
    dedicatedModel: null,
    settings: { ...DEFAULT_IME_SETTINGS, ...settingsOverrides },
    ...overrides,
  };
}

describe("ImeSettingsPanel", () => {
  afterEach(() => {
    cleanup();
    statusListener = null;
  });

  beforeEach(() => {
    invoke.mockReset();
    useImeStore.setState({
      status: null,
      loading: false,
      busyAction: null,
      actionError: null,
      version: 0,
    });
  });

  it("defaults to disabled with secondary settings collapsed and no empty message row", async () => {
    invoke.mockResolvedValueOnce(makeStatus());
    const { container } = render(<ImeSettingsPanel />);

    const master = await screen.findByRole("switch", { name: "启用说吧输入法" });
    expect(master.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByText("未启用")).toBeTruthy();

    // 默认关闭且无报错时，主开关行不渲染空的 message 容器
    const masterRow = master.closest("div.rounded-\\[var\\(--radius-sm\\)\\]");
    expect(masterRow?.querySelector(".pb-2")).toBeNull();

    const schemeLabel = screen.getByText("拼音方案");
    const reveal = schemeLabel.closest("[aria-hidden]");
    expect(reveal?.getAttribute("aria-hidden")).toBe("true");
    expect(container.querySelectorAll('[role="alert"]')).toHaveLength(0);
  });

  it("opens the credited Pinyin engine project in the system browser", async () => {
    invoke.mockResolvedValueOnce(makeStatus()).mockResolvedValueOnce(undefined);
    render(<ImeSettingsPanel />);
    const link = await screen.findByRole("link", { name: "水杉输入法" });
    const url = "https://github.com/metasequoiaime/msime";
    expect(link).toHaveAttribute("href", url);
    fireEvent.click(link);
    expect(invoke).toHaveBeenCalledWith("open_external_link", { url });
  });

  it("shows download progress, UAC prompt and handles UAC cancel gracefully", async () => {
    let rejectEnable!: (reason: unknown) => void;
    const enablePromise = new Promise<ImeStatus>((_resolve, reject) => {
      rejectEnable = reject;
    });

    invoke.mockImplementation((name: string) => {
      if (name === "get_ime_status") return Promise.resolve(makeStatus());
      if (name === "enable_ime") return enablePromise;
      return Promise.resolve(undefined);
    });

    render(<ImeSettingsPanel />);
    const master = await screen.findByRole("switch", { name: "启用说吧输入法" });
    await waitFor(() => expect((master as HTMLButtonElement).disabled).toBe(false));

    fireEvent.click(master);
    expect(invoke).toHaveBeenCalledWith("enable_ime");

    await waitFor(() => expect(statusListener).not.toBeNull());
    act(() => {
      statusListener?.(
        makeStatus({
          phase: "downloading",
          downloadProgress: {
            filename: "full.zip",
            downloadedBytes: 8 * 1024 * 1024,
            totalBytes: 16 * 1024 * 1024,
          },
        }),
      );
    });
    expect(screen.getByText(/正在下载 full\.zip.*50%/)).toBeTruthy();

    act(() => {
      statusListener?.(makeStatus({ phase: "registering" }));
    });
    expect(screen.getByText(/Windows 管理员授权窗口/)).toBeTruthy();

    await act(async () => {
      rejectEnable("用户取消了 UAC 管理员授权（ERROR_CANCELLED 1223）");
      await Promise.resolve();
    });

    expect(await screen.findByRole("alert")).toHaveTextContent(/输入法保持未启用状态/);
    expect(screen.getByRole("switch", { name: "启用说吧输入法" }).getAttribute("aria-checked")).toBe("false");
  });

  it("preserves accurate UAC cancel message on disable even when backend restores ready phase with lastError", async () => {
    const enabledStatus = makeStatus(
      { enabled: true, registered: true, ipcRunning: true, phase: "ready" },
      { enabled: true },
    );
    const restoredWithError = makeStatus(
      {
        enabled: true,
        registered: true,
        ipcRunning: true,
        phase: "ready",
        lastError: "用户取消了管理员授权（1223）",
      },
      { enabled: true },
    );

    invoke.mockImplementation(async (name: string) => {
      if (name === "get_ime_status") return enabledStatus;
      if (name === "disable_ime") {
        statusListener?.(restoredWithError);
        throw new Error("用户取消了管理员授权（1223）");
      }
      return enabledStatus;
    });

    render(<ImeSettingsPanel />);
    const master = await screen.findByRole("switch", { name: "启用说吧输入法" });
    await waitFor(() => expect(master.getAttribute("aria-checked")).toBe("true"));

    fireEvent.click(master);
    expect(await screen.findByRole("alert")).toHaveTextContent(/输入法保持已启用状态/);
    expect(master.getAttribute("aria-checked")).toBe("true");

    // 即使后端随后再次推送带 lastError 的 ready 快照，错误文案也不会被冲掉
    act(() => {
      statusListener?.(restoredWithError);
    });
    expect(screen.getByRole("alert")).toHaveTextContent(/输入法保持已启用状态/);
  });

  it("discards stale out-of-order refresh response and suppresses silent refresh error", async () => {
    let resolveSlowRefresh!: (value: ImeStatus) => void;
    invoke.mockImplementationOnce(
      () =>
        new Promise<ImeStatus>((resolve) => {
          resolveSlowRefresh = resolve;
        }),
    );

    const slowPromise = useImeStore.getState().refresh();
    const newerReady = makeStatus(
      { enabled: true, registered: true, ipcRunning: true, phase: "ready" },
      { enabled: true },
    );
    useImeStore.getState().applyStatus(newerReady);

    resolveSlowRefresh(makeStatus({ enabled: false, phase: "disabled" }));
    await slowPromise;
    expect(useImeStore.getState().status?.phase).toBe("ready");
    expect(useImeStore.getState().status?.enabled).toBe(true);

    // silent 模式初始化失败不得写入 actionError
    invoke.mockRejectedValueOnce(new Error("backend starting"));
    await useImeStore.getState().refresh({ silent: true });
    expect(useImeStore.getState().actionError).toBeNull();
  });

  it("expands settings when enabled and saves scheme, fuzzy pinyin and AI toggles with Rust defaults", async () => {
    let current = makeStatus(
      { enabled: true, registered: true, ipcRunning: true, phase: "ready", neuralModel: "8x448" },
      { enabled: true },
    );

    invoke.mockImplementation(async (name: string, args?: { settings?: ImeSettings; unregister?: boolean }) => {
      if (name === "get_ime_status") return current;
      if (name === "update_ime_settings" && args?.settings) {
        current = makeStatus(
          { enabled: args.settings.enabled, registered: true, ipcRunning: true, phase: "ready" },
          args.settings,
        );
        return current;
      }
      if (name === "disable_ime") {
        current = makeStatus({ enabled: false, registered: false, ipcRunning: false, phase: "disabled" });
        return current;
      }
      return current;
    });

    render(<ImeSettingsPanel />);

    const master = await screen.findByRole("switch", { name: "启用说吧输入法" });
    await waitFor(() => expect(master.getAttribute("aria-checked")).toBe("true"));
    expect(screen.getByText(/水杉第二代 ONNX（8×448）已加载/)).toBeTruthy();
    expect(screen.getByText(/强内核反作弊游戏/)).toBeTruthy();

    expect(screen.getByText(/水杉引擎已就绪/)).toBeTruthy();
    expect(screen.getByRole("switch", { name: "选词学习" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("switch", { name: "拼音自动纠错" })).toHaveAttribute("aria-checked", "true");
    expect(screen.queryByRole("switch", { name: "离线语法语言模型" })).toBeNull();
    expect(screen.getByRole("combobox", { name: "候选排序" })).toHaveTextContent("水杉神经重排");
    expect(screen.getByRole("switch", { name: "错拼整句纠错（Ctrl + Enter）" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByRole("switch", { name: "停顿灰字续写（Tab 补全）" })).toBeNull();

    // 切换拼音方案为小鹤双拼
    fireEvent.click(screen.getByRole("combobox", { name: "拼音方案" }));
    fireEvent.click(await screen.findByRole("option", { name: "小鹤双拼" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith(
        "update_ime_settings",
        expect.objectContaining({
          settings: expect.objectContaining({
            schemaId: "rime_ice",
            shuangpinScheme: "double_pinyin_flypy",
          }),
        }),
      ),
    );

    // 开启模糊音
    fireEvent.click(screen.getByRole("switch", { name: "模糊音" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith(
        "update_ime_settings",
        expect.objectContaining({
          settings: expect.objectContaining({ fuzzyPinyin: true }),
        }),
      ),
    );

    fireEvent.click(screen.getByRole("switch", { name: "选词学习" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith(
      "update_ime_settings",
      { settings: expect.objectContaining({ learningEnabled: false, autocorrectEnabled: true }) },
    ));

    fireEvent.click(screen.getByRole("combobox", { name: "候选排序" }));
    for (const name of ["基础排序", "水杉神经重排", "说吧 AI 语义重排", "混合增强"]) {
      expect(await screen.findByRole("option", { name })).toBeTruthy();
    }
    fireEvent.click(screen.getByRole("option", { name: "混合增强" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith(
        "update_ime_settings",
        expect.objectContaining({
          settings: expect.objectContaining({ rankingMode: "hybrid" }),
        }),
      ),
    );

    // 关闭总开关并注销
    fireEvent.click(master);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("disable_ime", { unregister: true }));
    await waitFor(() => expect(master.getAttribute("aria-checked")).toBe("false"));
  });

  it("renders graceful unsupported notice on non-Windows platforms", async () => {
    invoke.mockResolvedValueOnce(makeStatus({ supported: false, phase: "unsupported" }));
    render(<ImeSettingsPanel />);

    expect(await screen.findByText(/当前平台暂未开放系统级内置输入法/)).toBeTruthy();
    const master = screen.getByRole("switch", { name: "启用说吧输入法" }) as HTMLButtonElement;
    expect(master.disabled).toBe(true);
  });

  it("displays dedicated 0.6B IME model status when loaded", async () => {
    invoke.mockResolvedValueOnce(
      makeStatus(
        {
          enabled: true,
          registered: true,
          ipcRunning: true,
          phase: "ready",
          dedicatedModel: "SayIt-IME-v1.1-0.6B-Q5_K_M",
        },
        { enabled: true, rankingMode: "sayit" },
      ),
    );
    render(<ImeSettingsPanel />);

    expect(await screen.findByText(/SayIt-IME-v1\.1-0\.6B-Q5_K_M/)).toBeTruthy();
  });
});
