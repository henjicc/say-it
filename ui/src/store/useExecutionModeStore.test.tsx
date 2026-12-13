import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

const invokeMock = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invokeMock(...args) }));
vi.mock("@tauri-apps/api/event", () => ({
  emit: vi.fn(),
  listen: vi.fn(async () => () => {}),
}));

import builtinModels from "../../../shared/asr-models.json";
import { ExecutionModeQuickSwitch } from "@/components/shell/ExecutionModeQuickSwitch";
import { hydrateModelOptions } from "@/features/asr/modelOptions";
import { loadModelCatalog } from "@/features/asr/modelRegistry";
import "@/features/settings/settingsBridge";
import { CMD } from "@/lib/tauri";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useExecutionModeStore } from "@/store/useExecutionModeStore";
import { useProviderStore } from "@/store/useProviderStore";
import { useSubtitleStore } from "@/store/useSubtitleStore";
import { useTranscriptionStore } from "@/store/useTranscriptionStore";
import { useTranslationStore } from "@/store/useTranslationStore";
import { UsagePanel } from "@/views/models/UsagePanel";

describe("useExecutionModeStore & ExecutionModeQuickSwitch", () => {
  beforeEach(async () => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValueOnce({
      version: 1,
      defaultRealtimeModel: "qwen-audio-3.1-asr-flash-streaming",
      defaultFileModel: "qwen-audio-3.1-asr-flash-filetrans",
      pricing: { capabilities: {}, llm: {} },
      models: builtinModels,
      providers: { profiles: [], defaults: { asr: "", llm: "", translation: "", ocr: "" } },
    });
    await loadModelCatalog();
    hydrateModelOptions();
    invokeMock.mockReset();
    useExecutionModeStore.setState({
      mode: "custom",
      switching: false,
      warnings: {
        missingLocalAsr: false,
        missingLocalLlm: false,
        missingCloudAsr: false,
        missingCloudLlm: false,
      },
    });
  });

  afterEach(() => {
    cleanup();
  });

  it("calls set_execution_mode and hydrates all domain stores atomically", async () => {
    invokeMock.mockResolvedValueOnce({
      mode: "local",
      warnings: {
        missingLocalAsr: false,
        missingLocalLlm: true,
        missingCloudAsr: false,
        missingCloudLlm: false,
      },
      settings: {
        schemaVersion: 11,
        legacyImported: true,
        dictationPrefs: { asrModel: "qwen-audio-3.1-asr-flash-message", smartLlmProviderId: "local-polish-4b", smartLlmModel: "" },
        subtitlePrefs: { asrModel: "qwen-audio-3.1-asr-flash-message" },
        comparePrefs: {},
        customizationPrefs: {},
        assistantPrefs: {},
        translationPrefs: { engine: "llm", model: "", llmProviderId: "local-polish-4b", llmModel: "" },
        transcriptionPrefs: { aiOptimizeProviderId: "local-polish-4b", aiOptimizeModel: "" },
        historyPrefs: {},
        diagnosticsPrefs: {},
        executionModePrefs: { mode: "local" },
        onboardingVersion: 1,
        setupResults: {},
        theme: {},
      },
      providers: {
        profiles: [
          {
            id: "bailian",
            kind: "sdk:bailian",
            displayName: "阿里云百炼",
            authKind: "api-key",
            capabilities: ["asr"],
            enabled: true,
            config: { transcription: { model: "sensevoice-local" } },
          },
        ],
        defaults: { asr: "bailian", llm: "bailian", translation: "bailian", ocr: "local-ppocr" },
      },
    });

    await useExecutionModeStore.getState().switchMode("local");

    expect(invokeMock).toHaveBeenCalledWith(CMD.setExecutionMode, { mode: "local" });
    expect(useExecutionModeStore.getState().mode).toBe("local");
    expect(useExecutionModeStore.getState().warnings.missingLocalLlm).toBe(true);
    expect(useDictPrefs.getState().prefs.asrModel).toBe("qwen-audio-3.1-asr-flash-message");
    expect(useDictPrefs.getState().prefs.smartLlmProviderId).toBe("local-polish-4b");
    expect(useSubtitleStore.getState().prefs.asrModel).toBe("qwen-audio-3.1-asr-flash-message");
    expect(useTranslationStore.getState().prefs.llmProviderId).toBe("local-polish-4b");
    expect(useTranscriptionStore.getState().params.model).toBe("sensevoice-local");
    expect(useProviderStore.getState().defaults.asr).toBe("bailian");
  });

  it("renders quick switch popover and switches mode on menu click", async () => {
    invokeMock.mockResolvedValueOnce({
      mode: "cloud",
      warnings: {
        missingLocalAsr: false,
        missingLocalLlm: false,
        missingCloudAsr: false,
        missingCloudLlm: false,
      },
      settings: {
        schemaVersion: 11,
        legacyImported: true,
        dictationPrefs: {},
        subtitlePrefs: {},
        comparePrefs: {},
        customizationPrefs: {},
        assistantPrefs: {},
        translationPrefs: { engine: "llm", model: "", llmProviderId: "default", llmModel: "" },
        transcriptionPrefs: {},
        historyPrefs: {},
        diagnosticsPrefs: {},
        executionModePrefs: { mode: "cloud" },
        onboardingVersion: 1,
        setupResults: {},
        theme: {},
      },
      providers: { profiles: [], defaults: { asr: "", llm: "", translation: "", ocr: "" } },
    });

    render(<ExecutionModeQuickSwitch variant="rail" />);
    fireEvent.click(screen.getByRole("button", { name: /运行模式：自定义/ }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: /纯云端/ }));

    expect(invokeMock).toHaveBeenCalledWith(CMD.setExecutionMode, { mode: "cloud" });
  });

  it("switches UsagePanel between custom and local without hook mismatch", () => {
    const { rerender } = render(<UsagePanel />);
    expect(screen.getByRole("radiogroup", { name: "运行模式" })).toBeInTheDocument();

    useExecutionModeStore.setState({ mode: "local" });
    rerender(<UsagePanel />);
    expect(screen.getByText(/纯本地模式下不会使用在线默认大模型/)).toBeInTheDocument();

    useExecutionModeStore.setState({ mode: "custom" });
    rerender(<UsagePanel />);
    expect(screen.queryByText(/纯本地模式下不会使用在线默认大模型/)).toBeNull();
  });
});
