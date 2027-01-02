import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { audioDevicesQuery } from "@/features/audio/devices";
import { hardwareQuery } from "@/features/models/localModelNeeds";
import { resolveDataDirPreview } from "@/features/onboarding/setup";
import { setQueryData } from "@/hooks/useCachedQuery";
import { dataRootQuery } from "@/views/SettingsStartupPanel";
import { OnboardingWizard } from "./OnboardingWizard";

const invoke = vi.fn();
const patchDictPrefs = vi.fn();
const updateConfig = vi.fn();
const setDefault = vi.fn();
const addLlmProvider = vi.fn();
const detectAcpPresets = vi.fn();
const addAcpProvider = vi.fn();
const probeAcpProvider = vi.fn();
const launchAcpLogin = vi.fn();
const setMainShortcut = vi.fn();
const setPressHoldMode = vi.fn();
const saveAppSettings = vi.fn();

const makeProfile = (id: string, kind: string, displayName: string, extraFields: Array<{ key: string; label: string; secret?: boolean; capabilities?: string[] }> = []) => ({
  id,
  kind,
  displayName,
  authKind: "api-key",
  capabilities: ["asr", "llm"],
  enabled: true,
  configFields: extraFields,
  config: {},
  status: { configured: false, hasApiKey: false, asrConfigured: false, llmConfigured: false },
});

let bailian = makeProfile("bailian", "sdk:bailian", "阿里云百炼");
let volcengine = makeProfile("volcengine", "sdk:volcengine", "火山引擎", [
  { key: "apiKey", label: "API Key", secret: true, capabilities: ["asr"] },
  { key: "arkApiKey", label: "方舟 API Key", secret: true, capabilities: ["llm"] },
]);
let siliconflow = makeProfile("siliconflow", "sdk:siliconflow", "硅基流动");
let groq = makeProfile("llm-groq", "llm:groq", "Groq");

const providerState = {
  profiles: [bailian, volcengine, siliconflow, groq],
  defaults: { asr: "", llm: "", translation: "", ocr: "" },
  load: vi.fn(async () => undefined),
  updateConfig,
  setDefault,
  addLlmProvider,
  detectAcpPresets,
  addAcpProvider,
  probeAcpProvider,
  launchAcpLogin,
};

const dictationState = {
  shortcut: { keyCode: "CapsLock", ctrl: false, shift: false, alt: false, meta: false },
  shortcutLabel: "Caps Lock",
  pressHoldMode: false,
  extraShortcuts: [],
  profiles: [],
};

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(async () => "D:\\"),
}));

vi.mock("@/lib/tauri", () => ({
  CMD: {
    listProviderPlugins: "list_provider_plugins",
    listOfficialModelPacks: "list_official_model_packs",
    cachedOfficialModelPacks: "cached_official_model_packs",
    completeOnboarding: "complete_onboarding",
    detectHardware: "detect_hardware",
    openExternalLink: "open_external_link",
    openPrivacySettings: "open_privacy_settings",
    requestSetupPermissions: "request_setup_permissions",
    getSetupStatus: "get_setup_status",
    microphonePermissionDenied: "microphone_permission_denied",
    getDataRootStatus: "get_data_root_status",
    listAudioDevices: "list_audio_devices",
    migrateDataRoot: "migrate_data_root",
    restartApp: "restart_app",
    getImeStatus: "get_ime_status",
    enableIme: "enable_ime",
    disableIme: "disable_ime",
    updateImeSettings: "update_ime_settings",
    updateShortcutBinding: "update_shortcut_binding",
    getShortcutBindings: "get_shortcut_bindings",
    updateAppSettings: "update_app_settings",
  },
  IME_STATUS_CHANGED_EVENT: "ime-status-changed",
  EVT: { modelPackProgress: "model-pack-progress" },
  cmd: (...args: unknown[]) => invoke(...args),
  cmdSilent: vi.fn(),
  on: vi.fn(async () => () => undefined),
}));

const platform = vi.hoisted(() => ({ isMacOS: false }));
vi.mock("@/lib/platform", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/platform")>();
  return {
    ...actual,
    get isMacOS() {
      return platform.isMacOS;
    },
  };
});

const mic = { level: 0.2, startError: "" };
const useMicLevelSpy = vi.fn((..._args: unknown[]) => mic);
vi.mock("@/features/audio/useMicLevel", () => ({
  useMicLevel: (...args: unknown[]) => useMicLevelSpy(...args),
  micLevelFraction: (value: number) => value,
}));

vi.mock("@/features/dictation/hotkeys", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/features/dictation/hotkeys")>();
  return {
    ...actual,
    configureHotkeys: vi.fn(),
    shortcutLabel: (combo: { keyCode: string }) => combo.keyCode === "CapsLock" ? "Caps Lock" : combo.keyCode,
    beginShortcutCapture: vi.fn(() => () => undefined),
    setMainShortcut: (...args: unknown[]) => setMainShortcut(...args),
    setPressHoldMode: (...args: unknown[]) => setPressHoldMode(...args),
  };
});

vi.mock("@/store/useDictationStore", () => ({
  useDictationStore: (selector: (state: unknown) => unknown) => selector(dictationState),
}));

vi.mock("@/features/plugins/pluginInstaller", () => ({ refreshPluginConsumers: vi.fn() }));
vi.mock("@/store/useDictPrefs", () => {
  const state = {
    prefs: { micDeviceId: "", smartTemplateId: "context-aware-polish", smartPolishLevels: {} },
    patch: (...args: unknown[]) => patchDictPrefs(...args),
  };
  return {
    POLISH_SCENE_GROUPS: [
      { key: "dev", label: "开发", scenes: ["AI 对话", "终端", "代码编辑器"] },
      { key: "chat", label: "聊天", scenes: ["聊天"] },
      { key: "general", label: "通用", scenes: ["写作", "通用"] },
    ],
    useDictPrefs: Object.assign((selector: (s: unknown) => unknown) => selector(state), { getState: () => state }),
  };
});
vi.mock("@/store/useProviderStore", () => ({
  useProviderStore: Object.assign((selector: (s: unknown) => unknown) => selector(providerState), { getState: () => providerState }),
}));
vi.mock("@/store/useAppSettingsStore", () => {
  const settingsState = { settings: { assistantPrefs: {} } };
  return {
    useAppSettings: Object.assign((selector: (s: unknown) => unknown) => selector(settingsState), { getState: () => settingsState }),
    saveAppSettings: (...args: unknown[]) => saveAppSettings(...args),
  };
});

function next() {
  fireEvent.click(screen.getByRole("button", { name: /下一步/ }));
}

describe("resolveDataDirPreview", () => {
  it("appends SayItData to drive roots and normal dirs without double nesting", () => {
    const def = "C:\\Users\\example\\AppData\\Local\\say-it";
    expect(resolveDataDirPreview("D:\\", def, false)).toBe("D:\\SayItData");
    expect(resolveDataDirPreview("E:\\", def, false)).toBe("E:\\SayItData");
    expect(resolveDataDirPreview("D:\\Software", def, false)).toBe("D:\\Software\\SayItData");
    expect(resolveDataDirPreview("D:\\SayItData", def, false)).toBe("D:\\SayItData");
    expect(resolveDataDirPreview("D:\\sayitdata\\", def, false)).toBe("D:\\sayitdata");
    expect(resolveDataDirPreview(def, def, false)).toBe(def);
    expect(resolveDataDirPreview("/Volumes/ExternalSSD", "/Users/example/AppSupport", true)).toBe("/Volumes/ExternalSSD/SayItData");
    expect(resolveDataDirPreview("/", "/Users/example/AppSupport", true)).toBe("/SayItData");
  });
});

describe("OnboardingWizard", () => {
  afterEach(cleanup);
  beforeEach(() => {
    platform.isMacOS = false;
    setQueryData(hardwareQuery, undefined as never);
    setQueryData(dataRootQuery, undefined as never);
    setQueryData(audioDevicesQuery, undefined as never);
    bailian = makeProfile("bailian", "sdk:bailian", "阿里云百炼");
    volcengine = makeProfile("volcengine", "sdk:volcengine", "火山引擎", [
      { key: "apiKey", label: "API Key", secret: true, capabilities: ["asr"] },
      { key: "arkApiKey", label: "方舟 API Key", secret: true, capabilities: ["llm"] },
    ]);
    siliconflow = makeProfile("siliconflow", "sdk:siliconflow", "硅基流动");
    groq = makeProfile("llm-groq", "llm:groq", "Groq");
    providerState.profiles = [bailian, volcengine, siliconflow, groq];
    providerState.defaults = { asr: "", llm: "", translation: "", ocr: "" };

    dictationState.shortcut = { keyCode: "CapsLock", ctrl: false, shift: false, alt: false, meta: false };
    dictationState.pressHoldMode = false;

    invoke.mockReset().mockImplementation(async (name: string) => {
      if (name === "list_provider_plugins") return { apiVersion: 5, plugins: [], errors: [] };
      if (name === "list_official_model_packs") return [];
      if (name === "get_data_root_status") {
        return {
          activeRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          configuredRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          defaultRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          isCustom: false,
          restartRequired: false,
        };
      }
      if (name === "list_audio_devices") {
        return {
          inputs: [
            { name: "USB 麦克风", isDefault: false },
            { name: "内置麦克风", isDefault: true },
          ],
          outputs: [],
        };
      }
      if (name === "detect_hardware") {
        return { gpuName: null, gpuMemoryMb: 0, memoryMb: 16384, unifiedMemory: false };
      }
      return undefined;
    });
    patchDictPrefs.mockReset().mockResolvedValue(undefined);
    setDefault.mockReset().mockResolvedValue(undefined);
    setMainShortcut.mockReset().mockResolvedValue(undefined);
    setPressHoldMode.mockReset().mockResolvedValue(undefined);
    saveAppSettings.mockReset().mockResolvedValue(undefined);
    detectAcpPresets.mockReset().mockResolvedValue([
      { id: "antigravity", name: "Antigravity", detected: false, runtimeLabel: "", missingHint: "未检测到 Antigravity", needsNode: false, complianceWarning: false, complianceNote: "" },
      { id: "codex", name: "Codex", detected: false, runtimeLabel: "", missingHint: "未检测到 Codex CLI", needsNode: true, complianceWarning: false, complianceNote: "" },
      { id: "claude", name: "Claude Code", detected: false, runtimeLabel: "", missingHint: "未检测到 Claude Code", needsNode: true, complianceWarning: true, complianceNote: "" },
    ]);
    addAcpProvider.mockReset();
    probeAcpProvider.mockReset();
    launchAcpLogin.mockReset().mockResolvedValue("");
    updateConfig.mockReset().mockImplementation(async (id: string) => {
      const target = providerState.profiles.find((p) => p.id === id);
      if (target) target.status = { configured: true, hasApiKey: true, asrConfigured: true, llmConfigured: true };
      return target;
    });
    addLlmProvider.mockReset().mockImplementation(async (payload: { adapter: string; displayName: string }) => {
      const added = makeProfile(`llm-${payload.adapter}`, `llm:${payload.adapter}`, payload.displayName);
      added.status = { configured: true, hasApiKey: true, asrConfigured: false, llmConfigured: true };
      providerState.profiles.push(added);
      return added;
    });
    Object.assign(mic, { level: 0.2, startError: "" });
    useMicLevelSpy.mockClear();
  });

  it("splits welcome intro and permission/dir setup into Step 1 and Step 2, hiding macOS permissions on Windows", async () => {
    const { container, unmount } = render(<OnboardingWizard open required onClose={vi.fn()} />);
    expect(screen.getByText("独家本地润色")).toBeTruthy();
    expect(screen.getByText("看屏随手问")).toBeTruthy();
    expect(screen.getByText("本机 Agent 与云端混搭")).toBeTruthy();
    expect(screen.queryByText("macOS 系统权限")).toBeNull();
    expect(screen.queryByText("数据存放位置")).toBeNull();
    expect(useMicLevelSpy).not.toHaveBeenCalled();
    const footer = container.querySelector("footer");
    const stepNav = footer?.querySelector('nav[aria-label="设置步骤"]');
    expect(stepNav).toBeTruthy();
    expect(stepNav?.querySelectorAll("button")).toHaveLength(7);

    // 切页采用与简易模式一致的左右滑动过渡，切到第 2 步才挂载麦克风测音与目录配置。
    next();
    expect(container.querySelector(".simple-view-enter-right")).toBeTruthy();
    expect(container.querySelector(".simple-view-exit-left")).toBeTruthy();
    expect(screen.queryByText("macOS 系统权限")).toBeNull();
    expect(screen.queryByText(/Windows 无需额外系统授权/)).toBeNull();
    expect(screen.queryByText(/选任意目录或磁盘根目录/)).toBeNull();
    expect(screen.queryByText(/独显/)).toBeNull();
    expect(screen.getByText("数据存放位置")).toBeTruthy();
    expect(useMicLevelSpy).toHaveBeenCalledWith("", { processed: true });

    fireEvent.click(screen.getByRole("button", { name: /上一步/ }));
    expect(container.querySelector(".simple-view-enter-left")).toBeTruthy();
    expect(container.querySelector(".simple-view-exit-right")).toBeTruthy();
    unmount();

    platform.isMacOS = true;
    let accessibilityStatus: "blocked" | "ready" = "blocked";
    invoke.mockImplementation(async (name: string) => {
      if (name === "get_setup_status") {
        return {
          checks: [
            { id: "permissions", title: "辅助功能", message: "", status: accessibilityStatus, action: "permissions" },
            { id: "inputMonitoring", title: "输入监控", message: "", status: "blocked", action: "privacy:input-monitoring" },
            { id: "screenRecording", title: "屏幕录制权限", message: "", status: "blocked", action: "privacy:screen-recording" },
          ],
        };
      }
      if (name === "get_data_root_status") {
        return {
          activeRoot: "/Users/example/Library/Application Support/say-it",
          configuredRoot: "/Users/example/Library/Application Support/say-it",
          defaultRoot: "/Users/example/Library/Application Support/say-it",
          isCustom: false,
          restartRequired: false,
        };
      }
      return undefined;
    });
    render(<OnboardingWizard open required onClose={vi.fn()} />);
    expect(screen.queryByText("macOS 系统权限")).toBeNull();
    next();
    expect(await screen.findByText("macOS 系统权限")).toBeTruthy();
    expect(screen.getByText("辅助功能")).toBeTruthy();
    // 输入监控与屏幕录制已移至对应功能步骤，不在第 2 步展示
    expect(screen.queryByText("输入监控")).toBeNull();
    expect(screen.queryByText("屏幕录制权限")).toBeNull();
    // 未授予辅助功能时阻断「下一步」
    expect((screen.getByRole("button", { name: /下一步/ }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "授予权限" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("request_setup_permissions"));
    accessibilityStatus = "ready";
    fireEvent.focus(window);
    await waitFor(() => expect((screen.getByRole("button", { name: /下一步/ }) as HTMLButtonElement).disabled).toBe(false));
  });

  it("shows contextual permissions on macOS Steps 5/6/7 and blocks Step 6 CapsLock without Input Monitoring", async () => {
    platform.isMacOS = true;
    bailian.status = { configured: true, hasApiKey: true, asrConfigured: true, llmConfigured: true };
    dictationState.shortcut = { keyCode: "Fn", ctrl: false, shift: false, alt: false, meta: false };
    dictationState.shortcutLabel = "Fn";
    let inputMonitoringGranted = false;
    invoke.mockImplementation(async (name: string) => {
      if (name === "get_setup_status") {
        return {
          checks: [
            { id: "permissions", title: "辅助功能", message: "", status: "ready", action: "permissions" },
            ...(inputMonitoringGranted
              ? [{ id: "inputMonitoring", title: "输入监控", message: "", status: "ready", action: "privacy:input-monitoring" }]
              : []),
            { id: "screenRecording", title: "屏幕录制权限", message: "", status: "blocked", action: "privacy:screen-recording" },
          ],
        };
      }
      if (name === "get_data_root_status") {
        return {
          activeRoot: "/Users/example/Library/Application Support/say-it",
          configuredRoot: "/Users/example/Library/Application Support/say-it",
          defaultRoot: "/Users/example/Library/Application Support/say-it",
          isCustom: false,
          restartRequired: false,
        };
      }
      return undefined;
    });

    const onClose = vi.fn();
    render(<OnboardingWizard open required onClose={onClose} />);
    setMainShortcut.mockImplementation(async (combo: { keyCode: string }) => {
      if (combo.keyCode === "CapsLock" && !inputMonitoringGranted) {
        throw new Error("需要输入监控权限");
      }
    });

    next(); // -> prepare (Accessibility ready)
    await waitFor(() => expect((screen.getByRole("button", { name: /下一步/ }) as HTMLButtonElement).disabled).toBe(false));
    next(); // -> mode
    next(); // -> plan
    next(); // -> preferences

    // 第 5 步开启看屏识词后展示屏幕录制提示（不阻断继续）
    expect(await screen.findByText("偏好与隐私")).toBeTruthy();
    fireEvent.click(screen.getByRole("switch", { name: "看屏识词" }));
    expect(screen.getByText(/需要「屏幕录制」权限/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "打开系统设置" }));
    expect(invoke).toHaveBeenCalledWith("open_privacy_settings", { kind: "screen-recording" });
    expect((screen.getByRole("button", { name: /下一步/ }) as HTMLButtonElement).disabled).toBe(false);

    next(); // -> trigger
    expect(await screen.findByText(/即可开始说话/)).toBeTruthy();
    expect((screen.getByRole("button", { name: /下一步/ }) as HTMLButtonElement).disabled).toBe(false);

    // 切到 CapsLock 且缺少输入监控时：不触发后端失败回滚，原地展示授权提示并阻断「下一步」
    fireEvent.click(screen.getByRole("button", { name: "CapsLock" }));
    expect(setMainShortcut).not.toHaveBeenCalled();
    expect(await screen.findByText(/需要「输入监控」权限/)).toBeTruthy();
    expect((screen.getByRole("button", { name: /下一步/ }) as HTMLButtonElement).disabled).toBe(true);

    // 授权回到窗口后自动写入 CapsLock 并解除阻断
    inputMonitoringGranted = true;
    fireEvent.focus(window);
    await waitFor(() => expect(setMainShortcut).toHaveBeenCalledWith(expect.objectContaining({ keyCode: "CapsLock" })));
    await waitFor(() => expect((screen.getByRole("button", { name: /下一步/ }) as HTMLButtonElement).disabled).toBe(false));
    next(); // -> assistant

    expect(await screen.findByText("随时看屏提问")).toBeTruthy();
    expect(screen.getByText(/需要「屏幕录制」权限/)).toBeTruthy();
  });

  it("points to system settings when microphone permission was denied", async () => {
    Object.assign(mic, { level: 0, startError: "" });
    invoke.mockImplementation(async (name: string) => name === "microphone_permission_denied" ? true : undefined);
    render(<OnboardingWizard open required onClose={vi.fn()} />);
    next();
    fireEvent.click(await screen.findByRole("button", { name: "打开系统设置" }));
    expect(invoke).toHaveBeenCalledWith("open_privacy_settings", { kind: "microphone" });
    invoke.mockImplementation(async () => false);
    fireEvent.focus(window);
    await waitFor(() => expect(screen.queryByRole("button", { name: "打开系统设置" })).toBeNull());
  });

  it("previews SayItData subfolder and migrates data root from Step 2", async () => {
    invoke.mockImplementation(async (name: string, args?: { target?: string }) => {
      if (name === "get_data_root_status") {
        return {
          activeRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          configuredRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          defaultRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          isCustom: false,
          restartRequired: false,
        };
      }
      if (name === "migrate_data_root") {
        expect(args?.target).toBe("D:\\");
        return {
          activeRoot: "D:\\SayItData",
          configuredRoot: "D:\\SayItData",
          defaultRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          isCustom: true,
          restartRequired: false,
        };
      }
      return undefined;
    });
    render(<OnboardingWizard open required onClose={vi.fn()} />);
    next();
    fireEvent.click(await screen.findByRole("button", { name: "更改" }));
    const input = await screen.findByLabelText("目录路径");
    fireEvent.change(input, { target: { value: "D:\\" } });
    expect(screen.getByText("D:\\SayItData")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "确定使用此目录" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("migrate_data_root", { target: "D:\\" }));
  });

  it("lets the user pick a microphone in Step 2 and updates micDeviceId", async () => {
    render(<OnboardingWizard open required onClose={vi.fn()} />);
    next();
    const trigger = await screen.findByRole("combobox", { name: "麦克风" });
    fireEvent.click(trigger);
    fireEvent.click(await screen.findByRole("option", { name: "USB 麦克风" }));
    expect(patchDictPrefs).toHaveBeenCalledWith({ micDeviceId: "USB 麦克风" });
    expect(screen.getByText("默认目录")).toBeTruthy();
  });

  it("can only be finished when required, and can be closed when optional", () => {
    const onClose = vi.fn();
    const { rerender } = render(<OnboardingWizard open required onClose={onClose} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: /上一步|关闭/ })).toBeNull();

    rerender(<OnboardingWizard open required={false} onClose={onClose} />);
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.click(screen.getByRole("button", { name: "关闭" }));
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(invoke).not.toHaveBeenCalledWith("complete_onboarding");
  });

  it("configures Bailian ASR + LLM in one step from online bundle and supports DeepSeek + mask", async () => {
    render(<OnboardingWizard open required onClose={vi.fn()} />);
    next();
    next();
    expect(screen.getByText("后续可在设置中进行更细致的调整")).toBeTruthy();
    const modeRadios = screen.getAllByRole("radio");
    expect(modeRadios.map((el) => el.textContent)).toEqual([
      expect.stringContaining("离线模式"),
      expect.stringContaining("在线服务"),
      expect.stringContaining("自由组合"),
    ]);
    expect(screen.getByText(/独家本地润色，免费不限时长/)).toBeTruthy();
    expect(screen.getByText(/AI 润色建议独显或 Apple 芯片/)).toBeTruthy();
    expect(screen.getByText(/本地与云端按需混搭/)).toBeTruthy();
    expect(screen.getByText(/识别与润色分开选，自由搭配/)).toBeTruthy();
    expect(screen.getByText(/推荐在线识别配独家本地润色/)).toBeTruthy();
    expect(screen.getByText(/首次使用需下载模型文件/)).toBeTruthy();
    expect(screen.getByText(/首次使用需下载对应本地模型/)).toBeTruthy();
    expect(screen.getAllByText(/API 费用由服务商收取，与本软件无关/).length).toBe(2);
    next();
    expect(screen.queryByText(/硅基流动/)).toBeNull();
    expect(screen.queryByText(/搭配本地免费识别/)).toBeNull();
    const deepseekCard = screen.getByRole("radio", { name: /DeepSeek/ });
    expect(deepseekCard).toBeTruthy();
    expect(deepseekCard.querySelector('[data-provider-icon="deepseek"]')).toBeTruthy();
    expect(screen.getByRole("radio", { name: /阿里云百炼/ }).querySelector('[data-provider-icon="bailian"]')).toBeTruthy();
    const nextBtn = screen.getByRole("button", { name: /下一步/ }) as HTMLButtonElement;
    expect(nextBtn.disabled).toBe(true);
    expect(screen.getByText("填好密钥即可继续")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("阿里云百炼 百炼 API Key"), { target: { value: " sk-bailian " } });
    next();

    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("bailian", expect.objectContaining({ apiKey: "sk-bailian", model: expect.any(String) })));
    expect(setDefault).toHaveBeenCalledWith("llm", "bailian");
    expect(patchDictPrefs).toHaveBeenCalledWith({
      asrModel: "qwen-audio-3.1-asr-flash-streaming",
      smartProcessingEnabled: true,
      smartLlmProviderId: "default",
      smartLlmModel: "",
    });
    // 第 4 步：在线润色默认关闭「看屏识词」，可主动开启并切换脱敏开关，同时预览脱敏效果。
    expect(await screen.findByText("偏好与隐私")).toBeTruthy();
    const screenSwitch = screen.getByRole("switch", { name: "看屏识词" });
    expect(screenSwitch.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(screenSwitch);
    const redactSwitch = screen.getByRole("switch", { name: "屏幕隐私脱敏" });
    expect(redactSwitch.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText("[已脱敏密钥]")).toBeTruthy();
    fireEvent.click(redactSwitch);
    expect(screen.getByText("sk-demo-0000xxxx")).toBeTruthy();
    next();
    await waitFor(() => expect(patchDictPrefs).toHaveBeenCalledWith(expect.objectContaining({
      activeAppContextEnabled: true,
      activeAppContextRedactionEnabled: false,
    })));
    expect(await screen.findByText("设置你的唤起快捷键")).toBeTruthy();
  });

  it("shows dot mask for stored key and defaults low-VRAM hybrid mode to local ASR + online polish", async () => {
    bailian.status = { configured: true, hasApiKey: true, asrConfigured: true, llmConfigured: true };
    invoke.mockImplementation(async (name: string) => {
      if (name === "detect_hardware") return { gpuName: null, gpuMemoryMb: 0, memoryMb: 16384, unifiedMemory: false };
      if (name === "list_provider_plugins") {
        return {
          apiVersion: 5,
          errors: [],
          plugins: ["official.sherpa-funasr-nano-ctc", "official.sherpa-ct-punct-zh-en"]
            .map((id) => ({ id, modelPack: { state: "ready" } })),
        };
      }
      if (name === "list_official_model_packs") return [];
      if (name === "get_data_root_status") {
        return {
          activeRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          configuredRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          defaultRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          isCustom: false,
          restartRequired: false,
        };
      }
      return undefined;
    });

    render(<OnboardingWizard open required onClose={vi.fn()} />);
    next();
    next();
    fireEvent.click(screen.getByRole("radio", { name: /自由组合/ }));
    next();

    const onlineAsrRadio = screen.getByRole("radio", { name: "在线识别 + 本地润色" }) as HTMLButtonElement;
    await waitFor(() => expect(onlineAsrRadio.disabled).toBe(true));
    expect(screen.getByRole("radio", { name: "本地识别 + 在线润色" }).getAttribute("aria-checked")).toBe("true");

    fireEvent.click(screen.getByRole("radio", { name: /阿里云百炼/ }));
    const maskedInput = screen.getByLabelText("阿里云百炼 百炼 API Key") as HTMLInputElement;
    expect(maskedInput.placeholder).toMatch(/^•+$/);

    await screen.findByText("全部就绪");
    next();

    await waitFor(() => expect(setDefault).toHaveBeenCalledWith("llm", "bailian"));
    expect(patchDictPrefs).toHaveBeenCalledWith({
      asrModel: "local-funasr-nano-sentence-int8",
      smartProcessingEnabled: true,
      smartLlmProviderId: "default",
      smartLlmModel: "",
    });
  });

  it("defaults capable-GPU hybrid mode to online ASR + local polish and applies config", async () => {
    invoke.mockImplementation(async (name: string) => {
      if (name === "detect_hardware") return { gpuName: "RTX 4090", gpuMemoryMb: 24564, memoryMb: 65536, unifiedMemory: false };
      if (name === "list_provider_plugins") {
        return {
          apiVersion: 5,
          errors: [],
          plugins: [{ id: "official.llama-polish-4b", modelPack: { state: "ready" } }],
        };
      }
      if (name === "list_official_model_packs") return [];
      if (name === "get_data_root_status") {
        return {
          activeRoot: "D:\\SayItData",
          configuredRoot: "D:\\SayItData",
          defaultRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          isCustom: true,
          restartRequired: false,
        };
      }
      return undefined;
    });

    render(<OnboardingWizard open required onClose={vi.fn()} />);
    next();
    next();
    fireEvent.click(screen.getByRole("radio", { name: /自由组合/ }));
    next();

    const onlineAsrRadio = screen.getByRole("radio", { name: "在线识别 + 本地润色" }) as HTMLButtonElement;
    await waitFor(() => expect(onlineAsrRadio.getAttribute("aria-checked")).toBe("true"));
    expect(onlineAsrRadio.disabled).toBe(false);

    fireEvent.change(screen.getByLabelText("阿里云百炼 百炼 API Key"), { target: { value: " sk-bailian-asr " } });
    await screen.findByText("全部就绪");
    next();

    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("bailian", expect.objectContaining({ apiKey: "sk-bailian-asr" })));
    expect(patchDictPrefs).toHaveBeenCalledWith({
      asrModel: "qwen-audio-3.1-asr-flash-streaming",
      smartProcessingEnabled: true,
      smartLlmProviderId: "local-polish-4b",
      smartLlmModel: "",
    });
  });

  it("offers full local plan on capable GPU (0.6B default, switchable to 1.7B) and applies local polish", async () => {
    invoke.mockImplementation(async (name: string) => {
      if (name === "detect_hardware") return { gpuName: "RTX 4090", gpuMemoryMb: 24564, memoryMb: 65536, unifiedMemory: false };
      if (name === "list_provider_plugins") {
        return {
          apiVersion: 5,
          errors: [],
          plugins: ["official.transcribe-qwen3-asr-0.6b", "official.transcribe-qwen3-asr-1.7b", "official.llama-polish-4b"]
            .map((id) => ({ id, modelPack: { state: "ready" } })),
        };
      }
      if (name === "list_official_model_packs") return [];
      if (name === "get_data_root_status") {
        return {
          activeRoot: "D:\\SayItData",
          configuredRoot: "D:\\SayItData",
          defaultRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          isCustom: true,
          restartRequired: false,
        };
      }
      return undefined;
    });

    render(<OnboardingWizard open required onClose={vi.fn()} />);
    next();
    next();
    await waitFor(() => expect(screen.getByRole("radio", { name: /离线模式/ }).getAttribute("aria-checked")).toBe("true"));
    next();
    expect(screen.getByRole("radio", { name: /全能本地/ }).getAttribute("aria-checked")).toBe("true");
    // 切换轻量极速后，两侧底栏均保持常驻不卸载；直接点听写底座可同步切回全能本地。
    fireEvent.click(screen.getByRole("radio", { name: /轻量极速/ }));
    expect(screen.getByText("运行方式")).toBeTruthy();
    expect(screen.getByText("听写底座")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "1.7B 高准" }));
    expect(screen.getByRole("radio", { name: /全能本地/ }).getAttribute("aria-checked")).toBe("true");
    await screen.findByText("全部就绪");
    next();

    await waitFor(() => expect(patchDictPrefs).toHaveBeenCalledWith({
      asrModel: "local-qwen3-asr-1.7b-sentence-q5",
      smartProcessingEnabled: true,
      smartLlmProviderId: "local-polish-4b",
      smartLlmModel: "",
    }));
    // 全能本地模式默认开启看屏识词与脱敏
    expect(await screen.findByText("偏好与隐私")).toBeTruthy();
    expect(screen.getByRole("switch", { name: "看屏识词" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("switch", { name: "屏幕隐私脱敏" }).getAttribute("aria-checked")).toBe("true");
  });

  it("disables full local plan without discrete GPU and defaults Step 4 to CapsLock toggle", async () => {
    invoke.mockImplementation(async (name: string) => {
      if (name === "detect_hardware") return { gpuName: null, gpuMemoryMb: 0, memoryMb: 16384, unifiedMemory: false };
      if (name === "list_provider_plugins") {
        return {
          apiVersion: 5,
          errors: [],
          plugins: ["official.sherpa-funasr-nano-ctc", "official.sherpa-ct-punct-zh-en"]
            .map((id) => ({ id, modelPack: { state: "ready" } })),
        };
      }
      if (name === "list_official_model_packs") return [];
      if (name === "get_data_root_status") {
        return {
          activeRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          configuredRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          defaultRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          isCustom: false,
          restartRequired: false,
        };
      }
      return undefined;
    });

    const onClose = vi.fn();
    render(<OnboardingWizard open required onClose={onClose} />);
    next();
    next();
    await waitFor(() => expect(screen.getByRole("radio", { name: /在线服务/ }).getAttribute("aria-checked")).toBe("true"));
    fireEvent.click(screen.getByRole("radio", { name: /离线模式/ }));
    next();
    await waitFor(() => expect(screen.getByRole("radio", { name: /全能本地/ }).getAttribute("aria-disabled")).toBe("true"));
    expect(screen.getByRole("radio", { name: /轻量极速/ }).getAttribute("aria-checked")).toBe("true");
    await screen.findByText("全部就绪");
    next();

    await waitFor(() => expect(patchDictPrefs).toHaveBeenCalledWith({
      asrModel: "local-funasr-nano-sentence-int8",
      smartProcessingEnabled: false,
      localRulesEnabled: true,
    }));
    expect(await screen.findByText("偏好与隐私")).toBeTruthy();
    next();

    expect(await screen.findByRole("radio", { name: "按一下" })).toBeTruthy();
    expect(screen.getByRole("radio", { name: "按一下" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByText(/按一下（默认）/)).toBeNull();
    expect(screen.queryByRole("button", { name: "右 Alt" })).toBeNull();
    expect(screen.queryByRole("button", { name: "F8" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Alt + Space" }));
    expect(setMainShortcut).toHaveBeenCalledWith({ keyCode: "Space", ctrl: false, shift: false, alt: true, meta: false, capsLock: false });
    fireEvent.click(screen.getByRole("button", { name: "Ctrl + Space" }));
    expect(setMainShortcut).toHaveBeenCalledWith({ keyCode: "Space", ctrl: true, shift: false, alt: false, meta: false, capsLock: false });
    fireEvent.click(screen.getByRole("radio", { name: "按住说话" }));
    expect(setPressHoldMode).toHaveBeenCalledWith(true);

    expect(screen.queryByText(/说吧输入法/)).toBeNull();
    next();
    expect(await screen.findByText("随时看屏提问")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "暂不启用" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("complete_onboarding"));
    expect(saveAppSettings).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalledWith("get_ime_status");
    expect(invoke).not.toHaveBeenCalledWith("enable_ime");
    expect(invoke).not.toHaveBeenCalledWith("enable_ime", undefined);
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("supports Agent vs Cloud model choice on Step 7 with login/missing hints and direct enable", async () => {
    const codexNeedLogin = {
      ...makeProfile("acp-codex-1", "acp:codex", "Codex"),
      authKind: "external",
      capabilities: ["llm"],
      config: { acpSnapshot: { ready: false, authRequired: true, lastError: "" } },
    };
    providerState.profiles.push(codexNeedLogin);
    bailian.status = { configured: true, hasApiKey: true, asrConfigured: true, llmConfigured: true };
    detectAcpPresets.mockResolvedValue([
      { id: "antigravity", name: "Antigravity", detected: true, runtimeLabel: "agy acp", missingHint: "", needsNode: false, complianceWarning: false, complianceNote: "" },
      { id: "codex", name: "Codex", detected: true, runtimeLabel: "codex", missingHint: "", needsNode: true, complianceWarning: false, complianceNote: "" },
      { id: "claude", name: "Claude Code", detected: false, runtimeLabel: "", missingHint: "请先安装 Claude Code CLI", needsNode: true, complianceWarning: true, complianceNote: "" },
    ]);
    addAcpProvider.mockImplementation(async (req: { preset: string; displayName?: string }) => {
      const added = {
        ...makeProfile(`acp-${req.preset}-new`, `acp:${req.preset}`, req.displayName ?? req.preset),
        authKind: "external",
        capabilities: ["llm"],
        config: { acpSnapshot: { ready: true, authRequired: false, lastError: "" } },
      };
      providerState.profiles.push(added);
      return added;
    });

    const onClose = vi.fn();
    render(<OnboardingWizard open required onClose={onClose} />);
    next(); // -> prepare
    next(); // -> mode
    next(); // -> plan (online bailian already configured)
    next(); // -> preferences (async save)
    expect(await screen.findByText("偏好与隐私")).toBeTruthy();
    next(); // -> trigger (async save)
    expect(await screen.findByRole("radio", { name: "按一下" })).toBeTruthy();
    next(); // -> assistant

    expect(await screen.findByText("随时看屏提问")).toBeTruthy();
    // 分段标签简洁为 Agent / 云端模型
    expect(screen.getByRole("radio", { name: "Agent" })).toBeTruthy();
    expect(screen.getByRole("radio", { name: "云端模型" })).toBeTruthy();

    // 选未登录的 Codex → 展示终端登录提示并禁用主按钮
    fireEvent.click(screen.getByRole("radio", { name: /Codex/ }));
    expect(screen.getByText(/Codex 已安装，需先完成登录/)).toBeTruthy();
    expect((screen.getByRole("button", { name: "启用并开始使用" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "终端登录" }));
    await waitFor(() => expect(launchAcpLogin).toHaveBeenCalledWith("acp-codex-1"));

    // 选未安装的 Claude Code → 展示缺失提示
    fireEvent.click(screen.getByRole("radio", { name: /Claude Code/ }));
    expect(screen.getByText("请先安装 Claude Code CLI")).toBeTruthy();

    // 切到云端模型：已配置的百炼直接可用且无 Key 输入框，未配置的 DeepSeek 展开 Key 输入框
    fireEvent.click(screen.getByRole("radio", { name: "云端模型" }));
    expect(screen.queryByPlaceholderText(/API Key/)).toBeNull();
    expect((screen.getByRole("button", { name: "启用并开始使用" }) as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(screen.getByRole("radio", { name: /DeepSeek/ }));
    expect(screen.getByLabelText("DeepSeek DeepSeek API Key")).toBeTruthy();
    expect((screen.getByRole("button", { name: "启用并开始使用" }) as HTMLButtonElement).disabled).toBe(true);

    // 切回已安装的 Antigravity 并启用
    fireEvent.click(screen.getByRole("radio", { name: "Agent" }));
    fireEvent.click(screen.getByRole("radio", { name: /Antigravity/ }));
    fireEvent.click(screen.getByRole("button", { name: "Alt + Q" }));
    fireEvent.click(screen.getByRole("button", { name: "启用并开始使用" }));

    await waitFor(() => expect(addAcpProvider).toHaveBeenCalledWith({
      preset: "antigravity",
      displayName: "Antigravity",
      keepLoaded: true,
    }));
    await waitFor(() => expect(saveAppSettings).toHaveBeenCalledWith("assistant", expect.objectContaining({
      ask: expect.objectContaining({ llmProviderId: "acp-antigravity-new", llmModel: "" }),
      autoFoldBubble: true,
      webSearchEnabled: true,
      screenVisionEnabled: true,
    })));
    expect(invoke).toHaveBeenCalledWith("update_shortcut_binding", {
      target: { kind: "assistant", action: "ask" },
      binding: expect.objectContaining({ keyCode: "KeyQ", alt: true, triggerMode: "toggle" }),
    });
    expect(invoke).toHaveBeenCalledWith("complete_onboarding");
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("allows skipping local model download in offline environments", async () => {
    invoke.mockImplementation(async (name: string) => {
      if (name === "detect_hardware") return { gpuName: null, gpuMemoryMb: 0, memoryMb: 16384, unifiedMemory: false };
      if (name === "list_provider_plugins") return { apiVersion: 5, plugins: [], errors: [] };
      if (name === "list_official_model_packs") throw new Error("network offline");
      if (name === "get_data_root_status") {
        return {
          activeRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          configuredRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          defaultRoot: "C:\\Users\\example\\AppData\\Local\\say-it",
          isCustom: false,
          restartRequired: false,
        };
      }
      return undefined;
    });

    render(<OnboardingWizard open required onClose={vi.fn()} />);
    next(); // -> prepare
    next(); // -> mode
    fireEvent.click(screen.getByRole("radio", { name: /离线模式/ }));
    next(); // -> plan

    await waitFor(() => expect((screen.getByRole("button", { name: /下一步/ }) as HTMLButtonElement).disabled).toBe(true));
    const skipBtn = await screen.findByRole("button", { name: "跳过下载" });
    expect((skipBtn as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(skipBtn);

    await waitFor(() => expect(patchDictPrefs).toHaveBeenCalledWith({
      asrModel: "local-funasr-nano-sentence-int8",
      smartProcessingEnabled: false,
      localRulesEnabled: true,
    }));
    expect(await screen.findByText("偏好与隐私")).toBeTruthy();
  });
});
