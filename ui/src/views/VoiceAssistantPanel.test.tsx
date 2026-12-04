import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUiStore } from "@/store/useUiStore";
import { AssistantPage } from "@/views/assistant/AssistantPage";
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
    const autoTriggerSwitch = screen.getByRole("switch", { name: "允许听写时自动唤起" });
    expect(autoTriggerSwitch).toHaveAttribute("aria-checked", "true");
    fireEvent.click(autoTriggerSwitch);
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("update_app_settings", expect.objectContaining({
      domain: "assistant",
      value: expect.objectContaining({ autoTriggerByIntent: false }),
    })));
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
});
