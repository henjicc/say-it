import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ProviderProfile } from "@/store/useProviderStore";
import { llmModelPickerOptions } from "@/features/models/llmModelOptions";
import { providerReady } from "@/features/models/providerModels";
import { ProviderPanel } from "./ProviderPanel";
import { AddProviderModal } from "./AddProviderModal";

const invoke = vi.fn();
const updateConfig = vi.fn();
const renameProvider = vi.fn();
const refreshLlmModels = vi.fn();
const addLlmProvider = vi.fn();
const detectAcpPresets = vi.fn();
const addAcpProvider = vi.fn();
const probeAcpProvider = vi.fn();
const launchAcpLogin = vi.fn();
const setKeepLoaded = vi.fn();
let profiles: ProviderProfile[] = [];

vi.mock("@/lib/tauri", () => ({
  CMD: { openExternalLink: "open_external_link", runProviderPluginAction: "run_provider_plugin_action" },
  cmd: (...args: unknown[]) => invoke(...args),
}));

let extraCatalogModels: Array<Record<string, unknown>> = [];
let extraCapabilityPricing: Record<string, unknown> = {};

vi.mock("@/features/asr/modelRegistry", async (importOriginal) => ({
  ...await importOriginal<typeof import("@/features/asr/modelRegistry")>(),
  useModelCatalogRevision: () => 0,
  sdkPricing: () => ({ capabilities: extraCapabilityPricing, llm: {} }),
  catalogModelPrice: (item: { capabilityId?: string }) => {
    const pricing = item.capabilityId ? extraCapabilityPricing[item.capabilityId] : undefined;
    return pricing ? { text: "约 ¥9/小时" } : undefined;
  },
  currentCatalog: () => ({
    models: [
      { id: "qwen-audio-3.1-asr-flash-streaming", label: "Qwen-Audio-3.1-ASR-Flash-Streaming", providerId: "bailian", category: "realtime", protocol: "dashscope-duplex", scenes: [], shownByDefault: true },
      { id: "fun-asr-realtime-2026-02-28", label: "Fun-ASR-Realtime", providerId: "bailian", category: "realtime", protocol: "dashscope-duplex", scenes: [], shownByDefault: false },
      ...extraCatalogModels,
    ],
  }),
}));

vi.mock("@/store/useProviderStore", () => {
  const state = () => ({
    profiles,
    defaults: { asr: "bailian", llm: "", translation: "", ocr: "" },
    load: vi.fn(),
    updateConfig,
    renameProvider,
    refreshLlmModels,
    addLlmProvider,
    detectAcpPresets,
    addAcpProvider,
    probeAcpProvider,
    launchAcpLogin,
    setKeepLoaded,
    removeLlmProvider: vi.fn(),
  });
  const useProviderStore = (selector: (value: ReturnType<typeof state>) => unknown) => selector(state());
  useProviderStore.getState = state;
  return { useProviderStore };
});

const llmModel = (name: string, source: "remote" | "manual") => ({
  name, source, availability: "available", reasoningEffort: "auto", temperature: 0.1, maxTokens: null,
});

function bailian(config: Record<string, unknown> = {}, hasApiKey = true): ProviderProfile {
  return {
    id: "bailian", kind: "sdk:bailian", displayName: "阿里云百炼", authKind: "api-key",
    capabilities: ["asr", "llm", "translation"], enabled: true,
    configFields: [{ key: "apiKey", label: "API Key", fieldType: "password", secret: true }],
    actions: ["manageHotwords", "testRealtimeAsr"],
    status: { hasApiKey }, config: { modelListAttemptedAt: 1, ...config },
  };
}

describe("ProviderPanel", () => {
  afterEach(cleanup);
  beforeEach(() => {
    extraCatalogModels = [];
    extraCapabilityPricing = {};
    invoke.mockReset().mockResolvedValue(undefined);
    refreshLlmModels.mockReset().mockResolvedValue(undefined);
    detectAcpPresets.mockReset().mockResolvedValue([
      { id: "codex", name: "Codex", detected: true, runtimeLabel: "codex-acp", missingHint: "", needsNode: true, complianceWarning: false, complianceNote: "" },
      { id: "antigravity", name: "Antigravity", detected: false, runtimeLabel: "", missingHint: "请安装 Antigravity", needsNode: false, complianceWarning: false, complianceNote: "" },
      { id: "claude", name: "Claude Code", detected: false, runtimeLabel: "", missingHint: "", needsNode: true, complianceWarning: true, complianceNote: "" },
      { id: "custom", name: "自定义 Agent", detected: true, runtimeLabel: "", missingHint: "", needsNode: false, complianceWarning: false, complianceNote: "" },
    ]);
    addAcpProvider.mockReset().mockResolvedValue({ id: "acp-codex-1" });
    probeAcpProvider.mockReset().mockImplementation(async (id: string) => profiles.find((profile) => profile.id === id));
    launchAcpLogin.mockReset().mockResolvedValue("已打开终端");
    setKeepLoaded.mockReset().mockImplementation(async (id: string) => profiles.find((profile) => profile.id === id));
    updateConfig.mockReset().mockImplementation(async (id: string) => profiles.find((profile) => profile.id === id));
  });

  it("按模型类型筛选并搜索，搜索时直接浮现未显示的模型", () => {
    profiles = [bailian({ model: "qwen4-max", models: [llmModel("qwen4-max", "remote"), llmModel("qwen-long", "remote")] })];
    render(<ProviderPanel profile={profiles[0]} />);
    const filter = screen.getByRole("radiogroup", { name: "按模型类型筛选" });
    expect(within(filter).getAllByRole("radio").map((radio) => radio.textContent)).toEqual(["全部", "识别 1", "翻译 3", "大模型 1"]);

    fireEvent.click(within(filter).getByRole("radio", { name: "识别 1" }));
    expect(screen.getByText("Qwen-Audio-3.1-ASR-Flash-Streaming")).toBeInTheDocument();
    expect(screen.queryByText("Qwen4-Max")).not.toBeInTheDocument();

    fireEvent.click(within(filter).getByRole("radio", { name: "全部" }));
    fireEvent.change(screen.getByRole("textbox", { name: "搜索模型" }), { target: { value: "long" } });
    expect(screen.getByRole("switch", { name: "在用途中显示 qwen-long" })).toBeVisible();
    expect(screen.queryByText("Qwen-Audio-3.1-ASR-Flash-Streaming")).not.toBeInTheDocument();
    expect(screen.queryByText("Qwen4-Max")).not.toBeInTheDocument();
  });

  it("一处展示密钥、识别、翻译与大模型，未显示模型统一由分组顶部的「添加模型」弹窗管理", async () => {
    profiles = [bailian({
      model: "qwen4-max",
      models: [llmModel("qwen4-max", "remote"), llmModel("qwen3.8-flash", "remote"), llmModel("qwen3.8-max", "manual"), llmModel("qwen-long", "remote")],
    })];
    const { container } = render(<ProviderPanel profile={profiles[0]} />);

    expect(container.querySelector('[data-provider-icon="bailian"]')).toBeInTheDocument();
    expect(screen.getByLabelText("API Key")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "获取密钥：API Key" })).toHaveAttribute("href", expect.stringContaining("bailian.console.aliyun.com"));
    expect(screen.getByRole("switch", { name: "在用途中显示 Qwen4-Max" })).toHaveAttribute("aria-checked", "true");
    // 主力推荐模型即使来自远端列表也默认显示；非主力预设与其余远端模型默认不出现在主列表。
    expect(screen.getByRole("switch", { name: "在用途中显示 Qwen3.8-Flash" })).toHaveAttribute("aria-checked", "true");
    expect(screen.queryByRole("switch", { name: "在用途中显示 Qwen3.8-Max" })).not.toBeInTheDocument();
    expect(screen.queryByRole("switch", { name: "在用途中显示 qwen-long" })).not.toBeInTheDocument();
    expect(screen.queryByRole("switch", { name: "在用途中显示 Fun-ASR-Realtime" })).not.toBeInTheDocument();

    // 识别方式不写进名称，作为名称右侧的标签显示。
    expect(screen.getByText("Qwen-Audio-3.1-ASR-Flash-Streaming")).toBeInTheDocument();
    expect(screen.getByText("实时")).toBeInTheDocument();

    // 从识别分组顶部「添加模型 · 1」弹窗开启未显示的识别模型。
    fireEvent.click(screen.getByRole("button", { name: "添加模型 · 1" }));
    const asrDialog = await screen.findByRole("dialog");
    fireEvent.click(within(asrDialog).getByRole("switch", { name: "在用途中显示 Fun-ASR-Realtime" }));
    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("bailian", {
      modelVisibility: { "fun-asr-realtime-2026-02-28": true },
    }));
    fireEvent.click(within(asrDialog).getByRole("button", { name: "完成" }));

    // 从大模型分组顶部「添加模型 · 2」弹窗可开启隐藏模型，或输入自定义 ID 一键手动添加。
    fireEvent.click(screen.getByRole("button", { name: "添加模型 · 2" }));
    const llmDialog = await screen.findByRole("dialog");
    expect(within(llmDialog).getByText("Qwen3.8-Max")).toBeInTheDocument();
    fireEvent.change(within(llmDialog).getByRole("textbox", { name: "搜索或输入模型 ID" }), { target: { value: "my-custom-qwen" } });
    fireEvent.click(within(llmDialog).getByRole("button", { name: "添加并启用" }));
    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("bailian", expect.objectContaining({
      modelVisibility: { "my-custom-qwen": true },
    })));
    fireEvent.click(within(llmDialog).getByRole("button", { name: "完成" }));

    fireEvent.click(screen.getByRole("switch", { name: /在用途中显示 Qwen-MT-Flash/ }));
    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("bailian", {
      modelVisibility: { "qwen-mt-flash": false },
    }));
  });

  it("没填密钥时模型开关不可用，填写后自动保存且不出现保存按钮", async () => {
    profiles = [bailian({}, false)];
    render(<ProviderPanel profile={profiles[0]} />);

    expect(screen.getByRole("switch", { name: "在用途中显示 Qwen-Audio-3.1-ASR-Flash-Streaming" })).toBeDisabled();
    fireEvent.change(screen.getByLabelText("API Key"), { target: { value: "sk-test" } });
    fireEvent.blur(screen.getByLabelText("API Key"));
    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("bailian", { apiKey: "sk-test" }));
    expect(screen.queryByRole("button", { name: /保存/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /testRealtimeAsr/ })).not.toBeInTheDocument();
  });

  it("插件字段与百炼高级参数自动保存", async () => {
    profiles = [{
      id: "fixture-asr", kind: "plugin:fixture-asr", displayName: "Fixture ASR", authKind: "api-key",
      capabilities: ["asr"], enabled: true,
      configFields: [
        { key: "token", label: "Token", fieldType: "password", secret: true },
        { key: "region", label: "区域", fieldType: "text", secret: false },
      ],
      status: { hasApiKey: false }, config: { region: "cn" },
    }, bailian()];
    const { unmount } = render(<ProviderPanel profile={profiles[0]} />);
    fireEvent.change(screen.getByLabelText("区域"), { target: { value: "global" } });
    fireEvent.blur(screen.getByLabelText("区域"));
    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("fixture-asr", { region: "global" }));
    unmount();

    render(<ProviderPanel profile={profiles[1]} />);
    fireEvent.click(screen.getByRole("button", { name: /识别高级设置/ }));
    fireEvent.click(screen.getByLabelText(/心跳包/));
    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("bailian", expect.objectContaining({ heartbeat: true })));
  });

  it("归并复用密钥插件的新增同声传译分类、展示参考价并支持开关管理", async () => {
    extraCatalogModels = [
      {
        id: "qwen3.8-livetranslate-flash-realtime",
        label: "Qwen3.8-LiveTranslate-Flash-Realtime",
        providerId: "bailian-livetranslate",
        credentialProviderId: "bailian",
        capabilityId: "official.bailian-livetranslate.st.qwen3.8-flash-rt",
        category: "liveInterpret",
        protocol: "sdk-capability",
        scenes: ["liveInterpret"],
        shownByDefault: true,
      },
    ];
    extraCapabilityPricing = {
      "official.bailian-livetranslate.st.qwen3.8-flash-rt": {
        billing: "tokens",
        currency: "CNY",
        inputPerMillionTokens: 40,
        outputPerMillionTokens: 160,
      },
    };
    profiles = [bailian({ model: "qwen4-max", models: [llmModel("qwen4-max", "remote")] })];
    render(<ProviderPanel profile={profiles[0]} />);

    const filter = screen.getByRole("radiogroup", { name: "按模型类型筛选" });
    expect(within(filter).getAllByRole("radio").map((radio) => radio.textContent)).toEqual([
      "全部",
      "识别 1",
      "翻译 3",
      "同声传译 1",
      "大模型 1",
    ]);

    fireEvent.click(within(filter).getByRole("radio", { name: "同声传译 1" }));
    expect(screen.getByText("Qwen3.8-LiveTranslate-Flash-Realtime")).toBeInTheDocument();
    expect(screen.getByText("约 ¥9/小时")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("switch", { name: "在用途中显示 Qwen3.8-LiveTranslate-Flash-Realtime" }));
    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("bailian", {
      modelVisibility: { "qwen3.8-livetranslate-flash-realtime": false },
    }));
  });
});

describe("大模型思考程度", () => {
  afterEach(cleanup);

  it("在供应商的模型列表里设置，旧的「自动」显示为不思考，只改这个模型", async () => {
    profiles = [bailian({ model: "qwen4-max", models: [llmModel("qwen4-max", "remote"), llmModel("qwen3.8-flash", "remote")], modelVisibility: { "qwen4-max": true, "qwen3.8-flash": true } })];
    updateConfig.mockReset().mockResolvedValue(profiles[0]);
    render(<ProviderPanel profile={profiles[0]} />);

    const picker = screen.getByRole("combobox", { name: /Qwen4-Max 思考程度/ });
    expect(picker).toHaveTextContent("不思考");
    fireEvent.click(picker);
    fireEvent.click(await screen.findByRole("option", { name: "思考：高" }));
    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("bailian", {
      models: [
        expect.objectContaining({ name: "qwen3.8-flash", reasoningEffort: "zero" }),
        expect.objectContaining({ name: "qwen4-max", reasoningEffort: "high" }),
      ],
    }));
  });
});

describe("llmModelPickerOptions", () => {
  it("只列已配置且设为显示的大模型，当前选中的始终保留", () => {
    const profile = bailian({
      model: "qwen4-max",
      models: [llmModel("qwen4-max", "remote"), llmModel("qwen3.8-flash", "remote"), llmModel("my-model", "manual"), llmModel("qwen3.7-plus", "manual")],
      modelVisibility: { "qwen3.7-plus": true, "my-model": false },
    });
    const selected = JSON.stringify(["bailian", "qwen3.8-flash"]);
    expect(llmModelPickerOptions([profile], selected).map((option) => option.label)).toEqual(["Qwen3.7-Plus", "Qwen3.8-Flash", "Qwen4-Max"]);
    expect(llmModelPickerOptions([{ ...profile, status: { hasApiKey: false } }])).toEqual([]);
  });

  it("火山引擎的语音密钥用于识别和翻译，方舟大模型使用专用密钥", () => {
    const volcengine: ProviderProfile = {
      id: "volcengine", kind: "sdk:volcengine", displayName: "火山引擎", authKind: "api-key",
      capabilities: ["asr", "llm", "translation"], enabled: true,
      configFields: [
        { key: "apiKey", label: "语音 API Key", fieldType: "password", secret: true },
        { key: "arkApiKey", label: "方舟 API Key", fieldType: "password", secret: true, capability: "llm" },
      ],
      status: { hasApiKey: true, configured: true, configuredSecrets: ["apiKey"] },
      config: { models: [llmModel("doubao-seed-2-1-lite-260915", "remote")], modelVisibility: { "doubao-seed-2-1-lite-260915": true } },
    };
    expect(providerReady(volcengine, "asr")).toBe(true);
    expect(providerReady(volcengine, "translation")).toBe(true);
    expect(llmModelPickerOptions([volcengine])).toEqual([]);
    const arkOnly = { ...volcengine, status: { ...volcengine.status, configuredSecrets: ["arkApiKey"] } };
    expect(providerReady(arkOnly, "asr")).toBe(false);
    expect(providerReady(arkOnly, "translation")).toBe(false);
    const withArk = { ...volcengine, status: { ...volcengine.status, configuredSecrets: ["apiKey", "arkApiKey"] } };
    expect(llmModelPickerOptions([withArk]).map((option) => option.value)).toEqual([JSON.stringify(["volcengine", "doubao-seed-2-1-lite-260915"])]);
  });

  it("ACP 模型带 ACP 标签且可通过 excludeAcp 在字幕链路中彻底过滤", () => {
    const acpCodex: ProviderProfile = {
      id: "acp-codex-1",
      kind: "acp:codex",
      displayName: "Codex",
      authKind: "external",
      capabilities: ["llm"],
      enabled: true,
      keepLoaded: true,
      status: { configured: true, hasApiKey: false },
      config: {
        model: "gpt-5.4",
        models: [llmModel("gpt-5.4", "remote")],
        acpModelLabels: { "gpt-5.4": "GPT-5.4" },
        acpSnapshot: { ready: true, supportsImage: true },
      },
    };
    const included = llmModelPickerOptions([acpCodex]);
    expect(included).toHaveLength(1);
    expect(included[0]).toMatchObject({ label: "GPT-5.4", badge: "ACP", price: undefined });
    expect(llmModelPickerOptions([acpCodex], undefined, { excludeAcp: true })).toEqual([]);
  });
});

describe("AddProviderModal", () => {
  afterEach(cleanup);

  it("只列未内置的大模型服务，填写 API Key 后才能添加", async () => {
    addLlmProvider.mockReset().mockResolvedValue({ id: "llm-deepseek" });
    const onAdded = vi.fn();
    render(<AddProviderModal open onClose={vi.fn()} onAdded={onAdded} />);
    const dialog = screen.getByRole("dialog", { name: "添加大模型服务" });

    fireEvent.click(within(dialog).getByRole("combobox"));
    expect(screen.queryByRole("option", { name: /百炼|Groq/ })).not.toBeInTheDocument();
    const deepseekOption = screen.getByRole("option", { name: "DeepSeek" });
    expect(deepseekOption.querySelector('[data-provider-icon="deepseek"]')).toBeInTheDocument();
    fireEvent.click(deepseekOption);

    const add = within(dialog).getByRole("button", { name: "添加" });
    expect(add).toBeDisabled();
    fireEvent.change(within(dialog).getByLabelText("API Key"), { target: { value: "sk-test" } });
    fireEvent.click(add);
    await waitFor(() => expect(addLlmProvider).toHaveBeenCalledWith(expect.objectContaining({ adapter: "deepseek", apiKey: "sk-test" })));
    expect(onAdded).toHaveBeenCalledWith("llm-deepseek");
  });

  it("支持切换到 Agent 页签探测并添加 ACP 预设，不使用本地代理文案", async () => {
    detectAcpPresets.mockResolvedValueOnce([
      { id: "codex", name: "Codex", detected: true, runtimeLabel: "codex-acp", missingHint: "", needsNode: true, complianceWarning: false, complianceNote: "" },
      { id: "antigravity", name: "Antigravity", detected: false, runtimeLabel: "", missingHint: "", needsNode: false, complianceWarning: false, complianceNote: "" },
      { id: "claude", name: "Claude Code", detected: false, runtimeLabel: "", missingHint: "", needsNode: true, complianceWarning: true, complianceNote: "" },
      { id: "custom", name: "自定义 Agent", detected: true, runtimeLabel: "", missingHint: "", needsNode: false, complianceWarning: false, complianceNote: "" },
    ]);
    addAcpProvider.mockResolvedValueOnce({ id: "acp-codex-99" });
    const onAdded = vi.fn();
    render(<AddProviderModal open onClose={vi.fn()} onAdded={onAdded} />);
    const dialog = screen.getByRole("dialog", { name: "添加大模型服务" });

    expect(within(dialog).queryByText("本地代理")).not.toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("radio", { name: "Agent" }));
    await waitFor(() => expect(detectAcpPresets).toHaveBeenCalled());
    expect(await within(dialog).findByText("已安装")).toBeInTheDocument();
    expect(within(dialog).queryByText(/codex-acp|正在检测/)).not.toBeInTheDocument();

    fireEvent.click(within(dialog).getByRole("button", { name: "添加并连接" }));
    await waitFor(() => expect(addAcpProvider).toHaveBeenCalledWith(expect.objectContaining({ preset: "codex", keepLoaded: true })));
    expect(onAdded).toHaveBeenCalledWith("acp-codex-99");
  });

  it("添加自定义 OpenAI 服务时支持自定义显示名称", async () => {
    addLlmProvider.mockReset().mockResolvedValue({ id: "llm-custom-1" });
    const onAdded = vi.fn();
    render(<AddProviderModal open onClose={vi.fn()} onAdded={onAdded} />);
    const dialog = screen.getByRole("dialog", { name: "添加大模型服务" });

    fireEvent.click(within(dialog).getByRole("combobox"));
    fireEvent.click(screen.getByRole("option", { name: "自定义 OpenAI 兼容接口" }));

    fireEvent.change(within(dialog).getByLabelText("显示名称"), { target: { value: "本机 Ollama" } });
    fireEvent.change(within(dialog).getByPlaceholderText("https://example.com/v1/"), { target: { value: "http://192.168.1.5:8000/v1" } });
    fireEvent.change(within(dialog).getByLabelText("API Key"), { target: { value: "sk-lan" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "添加" }));

    await waitFor(() => expect(addLlmProvider).toHaveBeenCalledWith(expect.objectContaining({
      adapter: "custom",
      displayName: "本机 Ollama",
      endpoint: "http://192.168.1.5:8000/v1",
      apiKey: "sk-lan",
    })));
    expect(onAdded).toHaveBeenCalledWith("llm-custom-1");
  });
});

describe("ProviderPanel (Custom LLM)", () => {
  afterEach(cleanup);

  it.each(["Ollama LAN", "自定义 OpenAI 兼容接口"])("自定义服务清空失焦恢复原名，保存中改为 %s 时保留最后输入", async (nextName) => {
    let resolveFirst!: (value: { id: string; displayName: string }) => void;
    renameProvider
      .mockReset()
      .mockImplementationOnce(() => new Promise((resolve) => { resolveFirst = resolve; }))
      .mockResolvedValueOnce({ id: "llm-custom-1", displayName: nextName });
    const customProfile: ProviderProfile = {
      id: "llm-custom-1",
      kind: "llm:custom",
      displayName: "自定义 OpenAI 兼容接口",
      authKind: "api-key",
      capabilities: ["llm"],
      enabled: true,
      status: { configured: true, hasApiKey: true, configuredSecrets: ["apiKey"] },
      config: { endpoint: "http://192.168.1.5:8000/v1", model: "qwen", models: [] },
      configFields: [{ key: "apiKey", label: "API Key", fieldType: "password", secret: true }],
    };
    profiles = [customProfile];
    render(<ProviderPanel profile={customProfile} />);

    const nameInput = screen.getByLabelText("显示名称") as HTMLInputElement;
    // 清空并失焦应直接恢复当前已保存名称，不发起冲突重命名请求。
    fireEvent.change(nameInput, { target: { value: "   " } });
    fireEvent.blur(nameInput);
    expect(nameInput.value).toBe("自定义 OpenAI 兼容接口");
    expect(renameProvider).not.toHaveBeenCalled();

    // 第一次保存未返回前继续输入，旧回包不得覆盖新输入并应串行提交最新名称。
    fireEvent.change(nameInput, { target: { value: "Ollama" } });
    fireEvent.blur(nameInput);
    await waitFor(() => expect(renameProvider).toHaveBeenCalledWith("llm-custom-1", "Ollama"));

    fireEvent.change(nameInput, { target: { value: nextName } });
    fireEvent.blur(nameInput);
    profiles = [{ ...customProfile, displayName: "Ollama" }];
    resolveFirst({ id: "llm-custom-1", displayName: "Ollama" });
    await waitFor(() => expect(renameProvider).toHaveBeenLastCalledWith("llm-custom-1", nextName));
    expect(nameInput.value).toBe(nextName);
  });
});

describe("ProviderPanel (ACP)", () => {
  afterEach(cleanup);

  it("渲染 Agent 连接控制区与按模型区分的思考档位，不展示 API Key 输入框", async () => {
    const acpProfile: ProviderProfile = {
      id: "acp-agy-1",
      kind: "acp:antigravity",
      displayName: "Antigravity",
      authKind: "external",
      capabilities: ["llm"],
      enabled: true,
      keepLoaded: true,
      status: { configured: true, hasApiKey: false },
      config: {
        model: "gemini-4-neon",
        models: [
          { ...llmModel("gemini-4-neon", "remote"), reasoningEffort: "high" },
          { ...llmModel("gemini-pro-orchestrator", "remote"), reasoningEffort: "" },
        ],
        acpModelLabels: {
          "gemini-4-neon": "Gemini 4 Neon",
          "gemini-pro-orchestrator": "Orchestrator (Carbon)",
        },
        acpSnapshot: {
          ready: true,
          agentName: "Antigravity ACP Server",
          agentVersion: "1.5.30",
          detectedRuntime: "agy acp",
          supportsImage: true,
          availableReasoningValues: ["low", "medium", "high", "xhigh"],
          modelReasoning: {
            "gemini-4-neon": {
              configId: "thought_level",
              defaultValue: "high",
              options: [
                { value: "low", label: "Low" },
                { value: "medium", label: "Medium" },
                { value: "high", label: "High" },
                { value: "xhigh", label: "Extra" },
              ],
            },
            "gemini-pro-orchestrator": {
              configId: null,
              defaultValue: null,
              options: [],
            },
          },
        },
      },
    };
    profiles = [acpProfile];
    render(<ProviderPanel profile={acpProfile} />);

    expect(screen.queryByLabelText("API Key")).not.toBeInTheDocument();
    expect(screen.queryByText("识别模型")).not.toBeInTheDocument();
    expect(screen.queryByText("翻译模型")).not.toBeInTheDocument();
    expect(screen.getByText(/已就绪 · Antigravity ACP Server 1\.5\.30/)).toBeInTheDocument();
    expect(screen.getByText("运行环境与能力")).toBeInTheDocument();
    expect(screen.getByText("高级启动配置")).toBeInTheDocument();
    expect(screen.getByText("Gemini 4 Neon")).toBeInTheDocument();
    expect(screen.getByText("Orchestrator (Carbon)")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "登录" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "检测连接" })).toBeInTheDocument();

    // 支持思考调节的模型展示其真实档位（低/中/高/超高），不支持思考的 Orchestrator 不展示下拉框。
    updateConfig.mockReset().mockResolvedValue(acpProfile);
    const neonThinking = screen.getByRole("combobox", { name: "Gemini 4 Neon 思考程度" });
    expect(neonThinking).toHaveTextContent("思考：高");
    expect(screen.queryByRole("combobox", { name: "Orchestrator (Carbon) 思考程度" })).not.toBeInTheDocument();
    fireEvent.click(neonThinking);
    expect(await screen.findByRole("option", { name: "思考：中" })).toBeInTheDocument();
    expect(screen.queryByRole("option", { name: "不思考" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("option", { name: "思考：超高" }));
    await waitFor(() => expect(updateConfig).toHaveBeenCalledWith("acp-agy-1", {
      models: expect.arrayContaining([
        expect.objectContaining({ name: "gemini-4-neon", reasoningEffort: "xhigh" }),
      ]),
    }));

    // 简易模式下隐藏运行环境与高级启动配置，仅保留连接状态、后台常驻与大模型列表。
    cleanup();
    render(<ProviderPanel profile={acpProfile} simple />);
    expect(screen.getByText("连接状态")).toBeInTheDocument();
    expect(screen.getByText("后台常驻")).toBeInTheDocument();
    expect(screen.queryByText("运行环境与能力")).not.toBeInTheDocument();
    expect(screen.queryByText("高级启动配置")).not.toBeInTheDocument();
    expect(screen.queryByText("识别模型")).not.toBeInTheDocument();
    expect(screen.queryByText("翻译模型")).not.toBeInTheDocument();
  });
});
