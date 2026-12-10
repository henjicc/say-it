import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const cmd = vi.fn();
vi.mock("@/lib/tauri", () => ({
  CMD: new Proxy({}, { get: (_target, key) => String(key) }),
  cmd: (...args: unknown[]) => cmd(...args),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(),
}));

const { SmartTextPanel } = await import("./SmartTextPanel");
const { AutoIntentRow } = await import("./smart-text/ModelRows");
const { defaultSmartTextTemplates, useDictPrefs } = await import("@/store/useDictPrefs");
const { useProviderStore } = await import("@/store/useProviderStore");

beforeEach(() => {
  cmd.mockReset();
  cmd.mockImplementation(async (name: string) => {
    if (name === "getDefaultSceneApps") {
      return [
        { key: "antigravity", label: "Antigravity", group: "dev", aliases: ["antigravity"] },
        { key: "weixin", label: "微信", group: "chat", aliases: ["weixin", "微信"] },
        { key: "chrome", label: "Chrome", group: "general", aliases: ["chrome"] },
      ];
    }
    if (name === "listRunningApps") {
      return [
        { appName: "Blender", processName: "blender.exe", windowTitle: null },
      ];
    }
    return undefined;
  });
  useProviderStore.setState({
    profiles: [
      {
        id: "local-polish-1.7b",
        kind: "model-pack:official.llama-polish-1.7b",
        displayName: "本地",
        enabled: true,
        capabilities: ["polish"],
        config: {},
      } as never,
    ],
  });
  useDictPrefs.setState({
    prefs: {
      ...useDictPrefs.getState().prefs,
      smartLlmProviderId: "local-polish-1.7b",
      smartTemplates: defaultSmartTextTemplates(),
      smartTemplateId: "context-aware-polish",
      smartTemplateTrash: [],
      smartSceneAppOverrides: {},
    },
  });
});

afterEach(cleanup);

describe("SmartTextPanel", () => {
  it("隐藏自动识别意图与主页外露提示词，模板行仅保留管理模板入口", () => {
    render(<SmartTextPanel />);
    expect(screen.queryByText("自动识别意图")).toBeNull();
    expect(screen.queryByRole("textbox", { name: "提示词" })).toBeNull();
    expect(screen.queryByRole("button", { name: "新建模板" })).toBeNull();
    expect(screen.queryByRole("button", { name: "删除当前模板" })).toBeNull();
    expect(screen.getByRole("button", { name: "管理模板" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "编辑软件名单" })).toBeTruthy();
  });

  it("AutoIntentRow 在满足本地润色前提时可切换，未满足时置灰并可跳转润色设置", () => {
    useDictPrefs.setState({
      prefs: {
        ...useDictPrefs.getState().prefs,
        smartProcessingEnabled: true,
        smartAutoIntent: false,
      },
    });
    const onOpenPolish = vi.fn();
    const { rerender } = render(<AutoIntentRow onOpenPolish={onOpenPolish} />);
    const sw = screen.getByRole("switch", { name: "自动识别意图" });
    expect((sw as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(sw);
    expect(useDictPrefs.getState().prefs.smartAutoIntent).toBe(true);

    useDictPrefs.setState({
      prefs: {
        ...useDictPrefs.getState().prefs,
        smartProcessingEnabled: false,
      },
    });
    rerender(<AutoIntentRow onOpenPolish={onOpenPolish} />);
    expect((screen.getByRole("switch", { name: "自动识别意图" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "去开启" }));
    expect(onOpenPolish).toHaveBeenCalledTimes(1);
  });

  it("AutoIntentRow 选用已配置的在线大模型与任意模板时可切换，未配置密钥时置灰提示", () => {
    useProviderStore.setState({
      defaults: { asr: "", llm: "deepseek", translation: "", ocr: "" },
      profiles: [
        {
          id: "deepseek",
          kind: "llm:deepseek",
          displayName: "DeepSeek",
          authKind: "api-key",
          enabled: true,
          capabilities: ["llm"],
          status: { configured: true },
          config: { model: "deepseek-chat" },
        } as never,
      ],
    });
    useDictPrefs.setState({
      prefs: {
        ...useDictPrefs.getState().prefs,
        smartProcessingEnabled: true,
        smartLlmProviderId: "default",
        smartLlmModel: "",
        smartTemplateId: "formal",
        smartAutoIntent: false,
      },
    });
    const onOpenPolish = vi.fn();
    const { rerender } = render(<AutoIntentRow onOpenPolish={onOpenPolish} />);
    const sw = screen.getByRole("switch", { name: "自动识别意图" }) as HTMLButtonElement;
    expect(sw.disabled).toBe(false);
    fireEvent.click(sw);
    expect(useDictPrefs.getState().prefs.smartAutoIntent).toBe(true);

    // 密钥缺失时不可开启。
    useProviderStore.setState({
      defaults: { asr: "", llm: "deepseek", translation: "", ocr: "" },
      profiles: [
        {
          id: "deepseek",
          kind: "llm:deepseek",
          displayName: "DeepSeek",
          authKind: "api-key",
          enabled: true,
          capabilities: ["llm"],
          status: { configured: false },
          config: { model: "deepseek-chat" },
        } as never,
      ],
    });
    rerender(<AutoIntentRow onOpenPolish={onOpenPolish} />);
    expect((screen.getByRole("switch", { name: "自动识别意图" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "去配置" }));
    expect(onOpenPolish).toHaveBeenCalledTimes(1);
  });

  it("AutoIntentRow 专业模式可配置触发范围与忽略软件名单，简易模式仅显示触发范围", () => {
    useDictPrefs.setState({
      prefs: {
        ...useDictPrefs.getState().prefs,
        smartProcessingEnabled: true,
        smartAutoIntent: true,
        smartAutoIntentDisabled: ["ask"],
        smartAutoIntentBlockedApps: [],
      },
    });
    const { unmount } = render(<AutoIntentRow />);
    fireEvent.click(screen.getByRole("button", { name: "配置" }));
    const askSwitch = screen.getByRole("switch", { name: "智能助手" });
    expect(askSwitch).toHaveAttribute("aria-checked", "false");
    fireEvent.click(askSwitch);
    expect(useDictPrefs.getState().prefs.smartAutoIntentDisabled).toEqual([]);

    const defineSwitch = screen.getByRole("switch", { name: "查词" });
    fireEvent.click(defineSwitch);
    expect(useDictPrefs.getState().prefs.smartAutoIntentDisabled).toEqual(["define"]);

    const appInput = screen.getByRole("textbox", { name: "手动输入忽略软件名" });
    fireEvent.change(appInput, { target: { value: "WindowsTerminal.exe" } });
    fireEvent.click(screen.getByRole("button", { name: "添加" }));
    expect(useDictPrefs.getState().prefs.smartAutoIntentBlockedApps).toEqual(["windowsterminal.exe"]);
    fireEvent.click(screen.getByRole("button", { name: "移除 windowsterminal.exe" }));
    expect(useDictPrefs.getState().prefs.smartAutoIntentBlockedApps).toEqual([]);
    unmount();

    render(<AutoIntentRow simple />);
    fireEvent.click(screen.getByRole("button", { name: "触发范围" }));
    expect(screen.getByRole("switch", { name: "智能助手" })).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: "手动输入忽略软件名" })).toBeNull();
  });

  it("在管理模板弹窗中可新建模板、高亮占位符、编辑标题并显示回收站", async () => {
    render(<SmartTextPanel />);
    fireEvent.click(screen.getByRole("button", { name: "管理模板" }));

    const titleInput = await screen.findByRole("textbox", { name: "模板名称" });
    expect((titleInput as HTMLInputElement).value).toBe("场景感知润色");
    expect(screen.getByText("回收站")).toBeTruthy();
    expect(document.querySelectorAll("mark").length).toBeGreaterThan(0);

    fireEvent.click(screen.getByRole("button", { name: "新建模板" }));
    await waitFor(() => {
      expect((screen.getByRole("textbox", { name: "模板名称" }) as HTMLInputElement).value).toBe("新模板");
    });

    fireEvent.change(screen.getByRole("textbox", { name: "模板名称" }), { target: { value: "会议纪要" } });
    fireEvent.blur(screen.getByRole("textbox", { name: "模板名称" }));
    await waitFor(() => {
      expect(useDictPrefs.getState().prefs.smartTemplates.some((item) => item.name === "会议纪要")).toBe(true);
    });
  });

  it("在软件场景名单弹窗中只管理开发与聊天两列，并可将软件归入开发或移出归入通用", async () => {
    render(<SmartTextPanel />);
    fireEvent.click(screen.getByRole("button", { name: "编辑软件名单" }));

    const runningChip = await screen.findByRole("button", { name: /Blender/ });
    expect(screen.queryByRole("textbox", { name: "添加软件到通用" })).toBeNull();
    fireEvent.click(runningChip);
    const devButtons = screen.getAllByRole("button", { name: "开发" });
    fireEvent.click(devButtons[0]);

    await waitFor(() => {
      expect(useDictPrefs.getState().prefs.smartSceneAppOverrides).toEqual({ blender: "dev" });
    });

    fireEvent.click(screen.getByRole("button", { name: "将 Antigravity 移出开发" }));
    await waitFor(() => {
      expect(useDictPrefs.getState().prefs.smartSceneAppOverrides).toEqual({
        blender: "dev",
        antigravity: "general",
      });
    });
  });
});
