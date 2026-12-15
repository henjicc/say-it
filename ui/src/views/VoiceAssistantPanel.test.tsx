import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUiStore } from "@/store/useUiStore";
import { useProviderStore } from "@/store/useProviderStore";
import { AssistantPage } from "@/views/assistant/AssistantPage";
import { resolveSubtitleOptimizeLlmState } from "@/features/transcription/controller";
import { hydrateAppSettings, useAppSettings } from "@/store/useAppSettingsStore";
import type { AppSettings } from "@/lib/tauri";

const cmd = vi.fn();

vi.mock("@/lib/tauri", () => ({
  CMD: {
    updateAppSettings: "update_app_settings",
    previewAssistant: "preview_assistant",
    getAssistantCapabilities: "get_assistant_capabilities",
    openAssistantHistory: "open_assistant_history",
    getDefaultAssistantPreferences: "get_default_assistant_preferences",
  },
  cmd: (...args: unknown[]) => cmd(...args),
}));

vi.mock("@/features/asr/modelRegistry", () => ({
  useModelCatalogRevision: () => 1,
  optionsForScene: () => [],
  sdkPricing: () => undefined,
}));

describe("AssistantPage", () => {
  afterEach(cleanup);
  beforeEach(() => {
    // 设置在启动时载入；保存时后端返回保存后的整份设置。
    hydrateAppSettings({
      assistantPrefs: {
        sourceLanguage: "auto",
        targetLanguage: "zh",
        llmProviderId: "default",
        llmModel: "",
        preserveStructure: true,
        answerStyle: "balanced",
        customInstructions: "",
      },
    } as unknown as AppSettings);
    cmd.mockImplementation(async (name: string, args?: { value: Record<string, unknown> }) => {
      if (name === "update_app_settings") return { ...useAppSettings.getState().settings, assistantPrefs: args!.value };
      if (name === "preview_assistant") return "您好：\n请查收新版方案。";
      if (name === "get_assistant_capabilities") {
        return {
          providerId: "llm-deepseek",
          providerName: "DeepSeek",
          providerKind: "llm:deepseek",
          modelName: "deepseek-flash",
          isDeepseek: true,
          llmReady: true,
          reasoning: true,
          webSearch: true,
          vision: true,
          tts: true,
          visionFallback: "本地文字与 OCR 上下文",
        };
      }
      if (name === "get_default_assistant_preferences") {
        return {
          templateCatalogVersion: 2,
          sourceLanguage: "auto",
          targetLanguage: "zh",
          translateSpeech: { llmProviderId: "default", llmModel: "", activeTemplateId: "translate-accurate", templates: [], templateTrash: [] },
          editSelection: {
            llmProviderId: "default",
            llmModel: "",
            activeTemplateId: "edit-smart",
            templates: [{ id: "edit-smart", name: "智能执行", prompt: "后端提供的新版内置提示词" }],
            templateTrash: [],
          },
          ask: { llmProviderId: "default", llmModel: "", activeTemplateId: "ask-direct", templates: [], templateTrash: [] },
        };
      }
      return undefined;
    });
    useUiStore.setState({ view: "assistant", assistantAction: "editSelection" });
  });

  it("shows all assistant settings instead of redirecting to dictation basics", async () => {
    render(<AssistantPage />);
    expect(screen.getByRole("heading", { name: "助手", level: 1 })).toBeInTheDocument();
    expect(screen.getAllByRole("heading", { name: "选区编辑" }).length).toBeGreaterThan(0);
    expect(screen.getByText("任务提示词")).toBeInTheDocument();
    expect(screen.getByText("试运行")).toBeInTheDocument();
  });

  it("runs the configured real model through the safe preview command", async () => {
    render(<AssistantPage />);
    fireEvent.click(screen.getByRole("button", { name: "运行测试" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("preview_assistant", expect.objectContaining({
        action: "editSelection",
        selectedText: expect.stringContaining("新版方案"),
        spokenText: "改成一封简洁、专业的邮件",
      })));
    expect(await screen.findByDisplayValue(/请查收新版方案/)).toBeInTheDocument();
  });

  it("restores built-in templates from the Rust catalog", async () => {
    render(<AssistantPage />);
    fireEvent.click(screen.getByRole("button", { name: "恢复默认" }));
    fireEvent.click(await screen.findByRole("button", { name: "恢复" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("get_default_assistant_preferences"));
    expect(cmd).toHaveBeenCalledWith("update_app_settings", expect.objectContaining({
      domain: "assistant",
      value: expect.objectContaining({
        editSelection: expect.objectContaining({
          templates: expect.arrayContaining([expect.objectContaining({ prompt: "后端提供的新版内置提示词" })]),
        }),
      }),
    }));
  });

  it("renders assistant capabilities and toggles cleanly", async () => {
    useUiStore.setState({ view: "assistant", assistantAction: "ask" });
    render(<AssistantPage />);
    expect(screen.getAllByRole("heading", { name: "智能助手" }).length).toBeGreaterThan(0);
    expect(await screen.findByLabelText("自动启用能力图标")).toBeInTheDocument();
    const foldSwitch = screen.getByRole("switch", { name: "自动折叠为桌面挂起气泡" });
    expect(foldSwitch).toHaveAttribute("aria-checked", "true");
    fireEvent.click(foldSwitch);
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("update_app_settings", expect.objectContaining({
      domain: "assistant",
      value: expect.objectContaining({ autoFoldBubble: false }),
    })));
    fireEvent.click(screen.getByRole("combobox", { name: "深度思考" }));
    fireEvent.click(await screen.findByRole("option", { name: "超高" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("update_app_settings", expect.objectContaining({
      domain: "assistant",
      value: expect.objectContaining({ reasoningEffort: "xhigh" }),
    })));
    fireEvent.click(screen.getByRole("button", { name: "查看" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("open_assistant_history"));
  });

  it("智能助手切换在线视觉模型或开启看屏截图时弹出精简提醒，支持切换并关闭截图", async () => {
    useProviderStore.setState({
      defaults: { asr: "", llm: "llm-deepseek", translation: "", ocr: "" },
      profiles: [
        {
          id: "llm-deepseek",
          kind: "llm:deepseek",
          displayName: "DeepSeek",
          authKind: "api-key",
          enabled: true,
          capabilities: ["llm"],
          status: { configured: true },
          config: { model: "deepseek-chat", models: [{ name: "deepseek-chat", source: "manual" }] },
        } as never,
        {
          id: "llm-openai",
          kind: "llm:openai",
          displayName: "OpenAI",
          authKind: "api-key",
          enabled: true,
          capabilities: ["llm"],
          status: { configured: true },
          config: { model: "gpt-4.1", models: [{ name: "gpt-4.1", source: "manual" }] },
        } as never,
      ],
    });
    useUiStore.setState({ view: "assistant", assistantAction: "ask" });
    render(<AssistantPage />);

    // 切换为支持视觉的在线模型 -> 弹看屏截图说明，点「切换并关闭截图」
    fireEvent.click(screen.getByRole("combobox", { name: "智能模型" }));
    fireEvent.click(await screen.findByRole("option", { name: /gpt-4\.1/i }));
    expect(await screen.findByText("提问时将附带窗口截图")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "切换并关闭截图" }));

    await waitFor(() => expect(cmd).toHaveBeenCalledWith("update_app_settings", expect.objectContaining({
      domain: "assistant",
      value: expect.objectContaining({
        screenVisionEnabled: false,
        ask: expect.objectContaining({ llmProviderId: "llm-openai", llmModel: "gpt-4.1" }),
      }),
    })));

    // 再次手动开启「提问时允许看屏截图」-> 弹出确认，勾「不再提醒」后确认开启
    const visionSwitch = screen.getByRole("switch", { name: "提问时允许看屏截图" });
    expect(visionSwitch).toHaveAttribute("aria-checked", "false");
    fireEvent.click(visionSwitch);
    const openDialog = (await screen.findByText("开启提问时看屏截图")).closest('[role="dialog"]') as HTMLElement;
    fireEvent.click(within(openDialog).getByRole("checkbox", { name: "不再提醒" }));
    fireEvent.click(within(openDialog).getByRole("button", { name: "确认开启" }));

    await waitFor(() => expect(cmd).toHaveBeenCalledWith("update_app_settings", expect.objectContaining({
      domain: "assistant",
      value: expect.objectContaining({
        screenVisionEnabled: true,
        screenVisionOnlineNoticeDismissed: true,
      }),
    })));
  });

  it("智能助手选用 ACP Agent 时展示执行权限并在切到 Bypass 前二次确认", async () => {
    useProviderStore.setState({
      defaults: { asr: "", llm: "acp-codex-1", translation: "", ocr: "" },
      profiles: [
        {
          id: "acp-codex-1",
          kind: "acp:codex",
          displayName: "Codex",
          authKind: "external",
          enabled: true,
          capabilities: ["llm"],
          status: { configured: true, hasApiKey: false },
          config: {
            model: "gpt-5.4",
            models: [{ name: "gpt-5.4", source: "remote" }],
            acpSnapshot: { ready: true, supportsImage: true },
          },
        } as never,
      ],
    });
    cmd.mockImplementation(async (name: string, args?: { value: Record<string, unknown> }) => {
      if (name === "update_app_settings") return { ...useAppSettings.getState().settings, assistantPrefs: args!.value };
      if (name === "get_assistant_capabilities") {
        return {
          providerId: "acp-codex-1",
          providerName: "Codex",
          providerKind: "acp:codex",
          modelName: "gpt-5.4",
          isDeepseek: false,
          isAcp: true,
          llmReady: true,
          reasoning: true,
          webSearch: true,
          vision: true,
          tts: false,
          visionFallback: "本地文字与 OCR 上下文",
        };
      }
      return undefined;
    });
    useUiStore.setState({ view: "assistant", assistantAction: "ask" });
    render(<AssistantPage />);

    // 仅展示当前模型实际支持的能力，隐藏无用的语音播报图标与开关。
    const capsBar = await screen.findByLabelText("自动启用能力图标");
    expect(within(capsBar).getByLabelText("联网与读网页：已自动启用")).toBeInTheDocument();
    expect(within(capsBar).queryByLabelText(/语音播报/)).not.toBeInTheDocument();
    expect(screen.queryByRole("switch", { name: "回答完成后自动语音播报" })).not.toBeInTheDocument();

    const permTrigger = await screen.findByRole("combobox", { name: "执行权限" });
    fireEvent.click(permTrigger);
    fireEvent.click(await screen.findByRole("option", { name: "完全放开" }));
    const confirmDialog = await screen.findByRole("dialog", { name: "确认开启完全放开（Bypass）？" });
    fireEvent.click(within(confirmDialog).getByRole("button", { name: "确认开启 Bypass" }));

    await waitFor(() => expect(cmd).toHaveBeenCalledWith("update_app_settings", expect.objectContaining({
      domain: "assistant",
      value: expect.objectContaining({ acpPermissionMode: "bypass" }),
    })));

    // 字幕 AI 优化彻底拒绝 ACP 模型（无论直接选择还是跟随默认大模型）
    const acpProfiles = useProviderStore.getState().profiles;
    expect(resolveSubtitleOptimizeLlmState(acpProfiles, "acp-codex-1", { providerId: "default", model: "" }).ready).toBeNull();
    expect(resolveSubtitleOptimizeLlmState(acpProfiles, "acp-codex-1", { providerId: "acp-codex-1", model: "gpt-5.4" }).ready).toBeNull();
  });
});
