import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";

const { invoke, initializeSettings, state, platform, onMock } = vi.hoisted(() => ({
  invoke: vi.fn(),
  initializeSettings: vi.fn(),
  platform: { isMacOS: false },
  onMock: vi.fn().mockResolvedValue(() => {}),
  state: {
    view: "dictation", layoutMode: "pro", setLayoutMode: vi.fn(), aboutOpen: false, closeAbout: vi.fn(), setSession: vi.fn(), setView: vi.fn(),
    theme: {}, settings: { glassEnabled: false, glassTint: "" },
  },
}));

vi.mock("@/lib/platform", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/platform")>();
  return {
    ...actual,
    get isMacOS() {
      return platform.isMacOS;
    },
  };
});

vi.mock("@/lib/tauri", () => ({
  CMD: {
    getSetupStatus: "get_setup_status",
    getSessionStatus: "get_session_status",
    mainWindowReady: "main_window_ready",
    takePendingMainView: "take_pending_main_view",
    getImeStatus: "get_ime_status",
    requestSetupPermissions: "request_setup_permissions",
    openPrivacySettings: "open_privacy_settings",
  },
  EVT: {
    openMainView: "open-main-view",
    dictationPrefsChangedExternally: "dictation-prefs-changed-externally",
    subtitlePrefsChangedExternally: "subtitle-prefs-changed-externally",
    macosPermissionsChanged: "macos-permissions-changed",
  },
  IME_STATUS_CHANGED_EVENT: "ime-status-changed",
  cmd: invoke,
  on: onMock,
}));
vi.mock("@/hooks/useTauriBridge", () => ({ useTauriBridge: () => true }));
vi.mock("@/features/settings/settingsBridge", () => ({ initializeSettings }));
vi.mock("@/store/useUiStore", () => ({ useUiStore: (select: (value: typeof state) => unknown) => select(state) }));
vi.mock("@/store/useThemeStore", () => ({
  useThemeStore: (select: (value: typeof state) => unknown) => select(state),
  applyThemeToDocument: vi.fn(), applySystemGlassToDocument: vi.fn(),
}));
vi.mock("@/store/useFloatingOrbStore", () => ({ useFloatingOrbStore: (select: (value: typeof state) => unknown) => select(state) }));
vi.mock("@/components/shell/Titlebar", () => ({ Titlebar: () => null }));
vi.mock("@/components/shell/Sidebar", () => ({ Sidebar: () => null }));
vi.mock("@/hooks/useLayoutMode", () => ({ useLayoutMode: () => undefined }));
vi.mock("@/views/dictation/DictationPage", () => ({ DictationPage: () => <div>应用主页</div> }));
vi.mock("@/views/assistant/AssistantPage", () => ({ AssistantPage: () => null }));
vi.mock("@/views/subtitles/SubtitlesPage", () => ({ SubtitlesPage: () => null }));
vi.mock("@/views/transcription/TranscriptionPage", () => ({ TranscriptionPage: () => null }));
vi.mock("@/views/models/ModelsPage", () => ({ ModelsPage: () => null }));
vi.mock("@/views/lexicon/LexiconPage", () => ({ LexiconPage: () => null }));
vi.mock("@/views/history/HistoryPage", () => ({ HistoryPage: () => null }));
vi.mock("@/views/settings/SettingsPage", () => ({ SettingsPage: () => null }));
vi.mock("@/views/simple/SimplePages", () => ({
  SimpleDictation: () => <div>简单语音输入</div>,
  SimpleMore: () => <div>简单更多功能</div>,
}));
vi.mock("@/views/simple/SimpleSubtitlesHub", () => ({
  SimpleSubtitlesHub: () => <div>简单实时字幕</div>,
}));
vi.mock("@/views/simple/SimpleTranscriptWorkspace", () => ({
  SimpleTranscriptWorkspace: () => <div>简单录音转写</div>,
}));
vi.mock("@/views/simple/SimpleSettings", () => ({
  SimpleSettings: () => <div>简单设置</div>,
}));
vi.mock("@/views/AboutView", () => ({ AboutDialog: () => null }));
vi.mock("@/components/PluginDropInstaller", () => ({ PluginDropInstaller: () => null }));
vi.mock("@/features/hotkeys/ShortcutConflictDialog", () => ({ ShortcutConflictDialog: () => null }));
vi.mock("@/components/OnboardingWizard", () => ({
  OnboardingWizard: ({ open, onClose }: { open: boolean; onClose: () => void }) => open
    ? <div role="dialog"><button onClick={onClose}>关闭引导</button></div> : null,
}));

describe("窗口外入口要打开的页面", () => {
  afterEach(cleanup);

  it("主窗口新建时切到托盘请求的页面", async () => {
    initializeSettings.mockReset().mockResolvedValue(undefined);
    state.setView.mockReset();
    invoke.mockReset().mockImplementation(async (name: string) => {
      if (name === "take_pending_main_view") return "history";
      if (name === "get_setup_status") return { onboardingVersion: 1, requiredVersion: 1, complete: true, checks: [] };
      return {};
    });
    render(<App />);
    await waitFor(() => expect(state.setView).toHaveBeenCalledWith("history"));
  });
});

describe("startup onboarding", () => {
  afterEach(cleanup);
  beforeEach(() => {
    invoke.mockReset();
    initializeSettings.mockReset().mockResolvedValue(undefined);
  });

  it.each([
    { onboardingVersion: 0, requiredVersion: 1, complete: false, opens: true },
    { onboardingVersion: 1, requiredVersion: 1, complete: true, opens: false },
    { onboardingVersion: 1, requiredVersion: 2, complete: false, opens: false },
  ])("opens only for a new user: $onboardingVersion / $requiredVersion", async ({ opens, ...status }) => {
    invoke.mockImplementation(async (name: string) => name === "get_setup_status" ? { ...status, checks: [] } : {});
    const first = render(<App />);
    await screen.findByText("应用主页");
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_setup_status"));
    if (opens) {
      expect(await screen.findByRole("dialog")).toBeInTheDocument();
    } else {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    }

    if (!opens) {
      // 模拟完整重挂载，确认判断来自后端快照，而不是当前页面内存。
      first.unmount();
      render(<App />);
      await screen.findByText("应用主页");
      await waitFor(() => expect(invoke.mock.calls.filter(([name]) => name === "get_setup_status")).toHaveLength(2));
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    }
    fireEvent(window, new Event("sayit-open-setup"));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "关闭引导" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
});

describe("简单模式顶部 tab 切页过渡", () => {
  afterEach(() => {
    cleanup();
    state.layoutMode = "pro";
    state.view = "dictation";
  });

  it("切换时旧页与新页重叠滑出/滑入，动画结束后旧页再隐藏且清除过渡类", async () => {
    state.layoutMode = "simple";
    state.view = "dictation";
    initializeSettings.mockReset().mockResolvedValue(undefined);
    invoke.mockReset().mockImplementation(async (name: string) =>
      name === "get_setup_status" ? { onboardingVersion: 1, requiredVersion: 1, complete: true, checks: [] } : {});

    const { rerender } = render(<App />);
    const dictationEl = (await screen.findByText("简单语音输入")).parentElement!;
    expect(dictationEl).not.toHaveClass("hidden");

    state.view = "subtitles";
    rerender(<App />);

    const subtitlesEl = screen.getByText("简单实时字幕").parentElement!;
    expect(dictationEl).toHaveClass("simple-view-exit-left");
    expect(dictationEl).not.toHaveClass("hidden");
    expect(dictationEl).toHaveAttribute("aria-hidden", "true");
    expect(subtitlesEl).toHaveClass("simple-view-enter-right");
    expect(subtitlesEl).not.toHaveClass("hidden");

    const animationEndName = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";
    fireEvent(subtitlesEl, new Event(animationEndName, { bubbles: true }));
    expect(dictationEl).toHaveClass("hidden");
    expect(subtitlesEl).not.toHaveClass("simple-view-enter-right");
    expect(subtitlesEl).not.toHaveClass("hidden");
  });
});

describe("macOS 权限缺失常驻横幅", () => {
  afterEach(() => {
    cleanup();
    platform.isMacOS = false;
    onMock.mockReset().mockResolvedValue(() => {});
  });

  it("macOS 缺少辅助功能权限时展示顶部提醒并支持一键授权", async () => {
    platform.isMacOS = true;
    initializeSettings.mockReset().mockResolvedValue(undefined);
    invoke.mockReset().mockImplementation(async (name: string) => {
      if (name === "get_setup_status") {
        return {
          onboardingVersion: 1,
          requiredVersion: 1,
          complete: false,
          checks: [
            { id: "permissions", title: "辅助功能", message: "", status: "blocked", action: "permissions" },
          ],
        };
      }
      return {};
    });

    render(<App />);
    expect(await screen.findByText(/缺少「辅助功能」权限/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "授予权限" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("request_setup_permissions"));
  });

  it("原生授权小窗发出 macos-permissions-changed 后无需切焦点即可自动收起横幅", async () => {
    platform.isMacOS = true;
    initializeSettings.mockReset().mockResolvedValue(undefined);
    const listeners = new Map<string, () => void>();
    onMock.mockImplementation(async (event: string, handler: () => void) => {
      listeners.set(event, handler);
      return () => {
        if (listeners.get(event) === handler) listeners.delete(event);
      };
    });
    let accessibilityStatus: "blocked" | "ready" = "blocked";
    invoke.mockReset().mockImplementation(async (name: string) => {
      if (name === "get_setup_status") {
        return {
          onboardingVersion: 1,
          requiredVersion: 1,
          complete: accessibilityStatus === "ready",
          checks: [
            { id: "permissions", title: "辅助功能", message: "", status: accessibilityStatus, action: "permissions" },
          ],
        };
      }
      return {};
    });

    render(<App />);
    expect(await screen.findByText(/缺少「辅助功能」权限/)).toBeInTheDocument();
    await waitFor(() => expect(listeners.has("macos-permissions-changed")).toBe(true));

    accessibilityStatus = "ready";
    listeners.get("macos-permissions-changed")?.();
    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
  });

  it("macOS 无物理麦克风设备（action=audio）不误报麦克风权限被拒绝横幅", async () => {
    platform.isMacOS = true;
    initializeSettings.mockReset().mockResolvedValue(undefined);
    invoke.mockReset().mockImplementation(async (name: string) => {
      if (name === "get_setup_status") {
        return {
          onboardingVersion: 1,
          requiredVersion: 1,
          complete: false,
          checks: [
            { id: "permissions", title: "辅助功能", message: "", status: "ready", action: "permissions" },
            { id: "microphone", title: "麦克风", message: "没有检测到输入设备", status: "blocked", action: "audio" },
          ],
        };
      }
      return {};
    });

    render(<App />);
    await screen.findByText("应用主页");
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_setup_status"));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});
