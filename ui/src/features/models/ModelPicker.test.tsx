import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ModelPicker, type ModelPickerOption } from "./ModelPicker";
import { FOLLOW_DEFAULT_LLM_OPTION, llmModelPickerOptions, localPolishModelOptions, unavailableLlmLabel } from "./llmModelOptions";
import { LOCAL_SOURCE_KEY, useProviderOrderStore } from "./providerOrder";
import { useUsageIssue } from "./usage";
import { hydrateModelOptions } from "@/features/asr/modelOptions";
import { loadModelCatalog } from "@/features/asr/modelRegistry";
import * as tauri from "@/lib/tauri";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useProviderStore, type ProviderProfile } from "@/store/useProviderStore";
import { useUiStore } from "@/store/useUiStore";
import { AsrModelRow } from "@/views/dictation/DictationSections";

const asrOptions: ModelPickerOption[] = [
  { value: "apple", label: "Apple 系统本地识别", providerId: "apple", providerLabel: "Apple", filterProviderId: "local", filterProviderLabel: "本地", mode: "realtime" },
  { value: "sensevoice", label: "SenseVoice Small 整句 INT8", providerId: "sensevoice", providerLabel: "SenseVoice", filterProviderId: "local", filterProviderLabel: "本地", mode: "realtime" },
  { value: "qwen-live", label: "Qwen Realtime", providerId: "bailian", providerLabel: "阿里云百炼", mode: "realtime" },
  { value: "qwen-file", label: "Qwen Flash", providerId: "bailian", providerLabel: "阿里云百炼", mode: "nonRealtime" },
  { value: "whisper", label: "Whisper", providerId: "groq", providerLabel: "Groq", mode: "nonRealtime" },
];

describe("ModelPicker", () => {
  afterEach(() => {
    cleanup();
    useProviderOrderStore.getState().resetOrder();
    vi.restoreAllMocks();
  });

  it("locates the current ASR model and combines supplier, mode, and search filters at a fixed size", async () => {
    const onChange = vi.fn();
    const rect = (top: number, height: number, width = 400): DOMRect => ({
      x: 0,
      y: top,
      top,
      bottom: top + height,
      left: 0,
      right: width,
      width,
      height,
      toJSON: () => ({}),
    });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function () {
      if (this.getAttribute("role") === "combobox") return rect(100, 44);
      return rect(0, 0);
    });
    vi.spyOn(HTMLElement.prototype, "offsetTop", "get").mockImplementation(function () {
      if (this.getAttribute("role") === "listbox") return 120;
      if (this.getAttribute("role") === "option" && this.getAttribute("aria-selected") === "true") return 460;
      return 0;
    });
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function () {
      return this.getAttribute("role") === "option" ? 40 : 0;
    });
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function () {
      return this.getAttribute("role") === "listbox" ? 260 : 0;
    });
    render(
      <ModelPicker
        value="whisper"
        options={asrOptions}
        aria-label="识别模型"
        panelLabel="选择语音识别模型"
        onChange={onChange}
      />,
    );

    fireEvent.click(screen.getByRole("combobox", { name: "识别模型" }));
    const dialog = await screen.findByRole("dialog", { name: "选择语音识别模型" });
    expect(dialog).toHaveAttribute("data-state", "open");
    expect(dialog).toHaveAttribute("data-side", "bottom");
    expect(dialog.className).toContain("model-picker-panel");
    const search = within(dialog).getByRole("textbox", { name: "搜索语音识别模型" });
    await waitFor(() => expect(search).toHaveFocus());
    expect(within(dialog).getByRole("listbox", { name: "语音识别模型" }).scrollTop).toBe(230);
    expect(within(dialog).queryByText("当前选择")).not.toBeInTheDocument();
    expect(within(dialog).getByRole("option", { name: "Whisper" })).toHaveAttribute("aria-selected", "true");
    expect(within(dialog).getByRole("radio", { name: "全部" })).toHaveAttribute("aria-checked", "true");
    expect(dialog).toHaveStyle({ width: "640px", height: "440px" });
    const initialHeight = dialog.style.height;

    // 左栏按供应商筛选：「全部」按供应商分组列出，选一家只列这一家。
    const rail = within(dialog).getByRole("group", { name: "按供应商筛选" });
    expect(within(rail).getAllByRole("button").map((button) => button.getAttribute("aria-label")))
      .toEqual(["全部，5 个模型", "本地，2 个模型", "阿里云百炼，2 个模型", "Groq，1 个模型"]);
    expect(within(rail).getByRole("button", { name: /^全部/u })).toHaveAttribute("aria-pressed", "true");
    expect(within(dialog).getByRole("group", { name: "阿里云百炼" })).toBeInTheDocument();
    expect(within(within(dialog).getByRole("option", { name: "Qwen Flash" })).getByText("非实时")).toBeInTheDocument();

    fireEvent.click(within(rail).getByRole("button", { name: /阿里云百炼/u }));
    expect(within(rail).getByRole("button", { name: /阿里云百炼/u })).toHaveAttribute("aria-pressed", "true");
    expect(within(dialog).getByRole("option", { name: "Qwen Flash" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("option", { name: "Whisper" })).not.toBeInTheDocument();
    expect(dialog.style.height).toBe(initialHeight);

    fireEvent.click(within(dialog).getByRole("radio", { name: "实时" }));
    expect(within(dialog).getByRole("option", { name: "Qwen Realtime" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("option", { name: "Qwen Flash" })).not.toBeInTheDocument();
    expect(within(rail).getByRole("button", { name: "Groq，0 个模型" })).toBeInTheDocument();

    fireEvent.change(within(dialog).getByRole("textbox", { name: "搜索语音识别模型" }), {
      target: { value: "Realtime" },
    });
    fireEvent.click(within(dialog).getByRole("option", { name: "Qwen Realtime" }));
    expect(onChange).toHaveBeenCalledWith("qwen-live");
    expect(dialog).toHaveAttribute("data-state", "closed");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "选择语音识别模型" })).not.toBeInTheDocument());
  });

  it("uses the same searchable supplier panel for LLMs without ASR mode filters", async () => {
    render(
      <ModelPicker
        value="openai"
        options={[
          { value: "openai", label: "gpt-5", triggerLabel: "OpenAI · gpt-5", providerId: "openai", providerLabel: "OpenAI" },
          { value: "qwen", label: "qwen-max", triggerLabel: "阿里云百炼 · qwen-max", providerId: "bailian", providerLabel: "阿里云百炼", price: { text: "¥12 / ¥36", perMillionTokens: true } },
        ]}
        aria-label="智能模型"
        panelLabel="选择智能模型"
        onChange={() => undefined}
      />,
    );

    expect(screen.getByRole("combobox", { name: "智能模型" })).toHaveTextContent("OpenAI · gpt-5");
    fireEvent.click(screen.getByRole("combobox", { name: "智能模型" }));
    const dialog = await screen.findByRole("dialog", { name: "选择智能模型" });
    expect(within(dialog).queryByRole("group", { name: "按识别方式筛选" })).not.toBeInTheDocument();
    expect(within(within(dialog).getByRole("option", { name: "qwen-max" })).getByText("¥12 / ¥36")).toBeInTheDocument();
    expect(within(within(dialog).getByRole("group", { name: "阿里云百炼" })).getByText("每百万 token 输入 / 输出")).toBeInTheDocument();
    expect(within(within(dialog).getByRole("group", { name: "OpenAI" })).queryByText("每百万 token 输入 / 输出")).not.toBeInTheDocument();
    fireEvent.change(within(dialog).getByRole("textbox", { name: "搜索智能模型" }), {
      target: { value: "百炼" },
    });
    expect(within(dialog).getByRole("option", { name: "qwen-max" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("option", { name: "gpt-5" })).not.toBeInTheDocument();
  });

  it("merges multiple local polish model packs into a single 本地 supplier group", async () => {
    const makeLocalPolish = (id: string, displayName: string): ProviderProfile => ({
      id,
      kind: `model-pack:${id}`,
      displayName,
      authKind: "none",
      capabilities: ["polish"],
      enabled: true,
      configFields: [],
      config: {},
      status: { configured: true, hasApiKey: false },
    });
    const options = localPolishModelOptions([
      makeLocalPolish("local-polish-1.7b", "本地 Qwen3-1.7B 听写微调"),
      makeLocalPolish("local-polish-4b", "本地 Qwen3.5-4B 听写微调"),
    ]);

    render(
      <ModelPicker
        value={options[0].value}
        options={options}
        aria-label="智能模型"
        panelLabel="选择智能模型"
        onChange={() => undefined}
      />,
    );

    const combobox = screen.getByRole("combobox", { name: "智能模型" });
    expect(combobox).toHaveTextContent("Qwen3-1.7B 听写微调");
    expect(combobox).not.toHaveTextContent("本地");
    expect(combobox.querySelector('[data-provider-icon="local"]')).not.toBeNull();
    fireEvent.click(combobox);
    const dialog = await screen.findByRole("dialog", { name: "选择智能模型" });
    const rail = within(dialog).getByRole("group", { name: "按供应商筛选" });
    expect(within(rail).getAllByRole("button").map((button) => button.getAttribute("aria-label")))
      .toEqual(["全部，2 个模型", "本地，2 个模型"]);
    expect(within(dialog).getByRole("option", { name: "Qwen3-1.7B 听写微调" })).toBeInTheDocument();
    expect(within(dialog).getByRole("option", { name: "Qwen3.5-4B 听写微调" })).toBeInTheDocument();
  });

  it("supports custom toolbar trigger, notice banner, and footer while keeping full price and supplier panel", async () => {
    const onChange = vi.fn();
    render(
      <ModelPicker
        value="qwen"
        options={[
          { value: "qwen", label: "Qwen3.8 Flash", providerId: "bailian", providerLabel: "阿里云百炼", price: { text: "¥0.8 / ¥2.7", perMillionTokens: true } },
        ]}
        panelLabel="选择字幕 AI 优化模型"
        notice="示例提示"
        footer={<button type="button">配置在线大模型…</button>}
        onChange={onChange}
        renderTrigger={({ ref, open, toggle, panelId }) => (
          <button ref={ref} type="button" aria-label="选择字幕 AI 优化模型" aria-controls={panelId} aria-expanded={open} onClick={toggle}>
            展开
          </button>
        )}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "选择字幕 AI 优化模型" }));
    const dialog = await screen.findByRole("dialog", { name: "选择字幕 AI 优化模型" });
    expect(within(dialog).getByText("示例提示")).toBeInTheDocument();
    expect(within(dialog).getByText("¥0.8 / ¥2.7")).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "配置在线大模型…" })).toBeInTheDocument();

    fireEvent.click(within(dialog).getByRole("option", { name: "Qwen3.8 Flash" }));
    expect(onChange).toHaveBeenCalledWith("qwen");
  });

  it("never exposes raw JSON value when a local polish model is disabled", () => {
    const disabledProfile = {
      id: "local-polish-1.7b",
      kind: "polish:local-1.7b",
      displayName: "本地 Qwen3-1.7B 听写微调",
      capabilities: ["polish" as const],
      authKind: "none" as const,
      enabled: false,
      config: {},
      secretStatus: {},
    };
    const fallbackLabel = unavailableLlmLabel("local-polish-1.7b", "", [disabledProfile]);
    expect(fallbackLabel).toBe("本地 Qwen3-1.7B 听写微调（已停用）");

    const { rerender } = render(
      <ModelPicker
        value='["local-polish-1.7b",""]'
        options={[]}
        fallbackLabel={fallbackLabel}
        aria-label="润色模型"
        onChange={() => undefined}
      />,
    );
    expect(screen.getByRole("combobox", { name: "润色模型" })).toHaveTextContent("本地 Qwen3-1.7B 听写微调（已停用）");
    expect(screen.getByRole("combobox", { name: "润色模型" })).not.toHaveTextContent('["local-polish-1.7b",""]');

    rerender(
      <ModelPicker
        value='["local-polish-1.7b",""]'
        options={[]}
        aria-label="润色模型"
        onChange={() => undefined}
      />,
    );
    expect(screen.getByRole("combobox", { name: "润色模型" })).toHaveTextContent("模型已停用，请重新选择");
  });

  it("syncs supplier rail and group order with useProviderOrderStore while keeping default pinned first", async () => {
    useProviderOrderStore.getState().setOrder(["groq", "bailian", LOCAL_SOURCE_KEY]);
    render(
      <ModelPicker
        value="whisper"
        options={[
          { value: "default", label: "跟随默认大模型", providerId: "default", providerLabel: "默认" },
          ...asrOptions,
        ]}
        aria-label="识别模型"
        panelLabel="选择语音识别模型"
        onChange={() => undefined}
      />,
    );

    fireEvent.click(screen.getByRole("combobox", { name: "识别模型" }));
    const dialog = await screen.findByRole("dialog", { name: "选择语音识别模型" });
    const rail = within(dialog).getByRole("group", { name: "按供应商筛选" });
    expect(within(rail).getAllByRole("button").map((button) => button.getAttribute("aria-label")))
      .toEqual(["全部，6 个模型", "默认，1 个模型", "Groq，1 个模型", "阿里云百炼，2 个模型", "本地，2 个模型"]);
    const listbox = within(dialog).getByRole("listbox", { name: "语音识别模型" });
    const groupLabels = within(listbox).getAllByRole("group").map((el) => el.getAttribute("aria-label"));
    expect(groupLabels).toEqual(["默认", "Groq", "阿里云百炼", "本地"]);
  });

  it("renders leading provider icon in trigger without provider name prefix, and omits icon for meta options", () => {
    const bailianProfile: ProviderProfile = {
      id: "bailian",
      kind: "sdk:bailian",
      displayName: "阿里云百炼",
      authKind: "apiKey",
      capabilities: ["llm"],
      enabled: true,
      configFields: [],
      config: { model: "qwen3.8-flash" },
      status: { configured: true, hasApiKey: true },
    };
    const llmOptions = [FOLLOW_DEFAULT_LLM_OPTION, ...llmModelPickerOptions([bailianProfile])];
    const llmValue = llmOptions[1].value;

    const { rerender } = render(
      <ModelPicker
        value={llmValue}
        options={llmOptions}
        aria-label="默认大模型"
        onChange={() => undefined}
      />,
    );
    const llmCombobox = screen.getByRole("combobox", { name: "默认大模型" });
    expect(llmCombobox).toHaveTextContent("Qwen3.8-Flash");
    expect(llmCombobox).not.toHaveTextContent("阿里云百炼");
    expect(llmCombobox.querySelector("[data-provider-icon]")).not.toBeNull();

    rerender(
      <ModelPicker
        value="default"
        options={llmOptions}
        aria-label="默认大模型"
        onChange={() => undefined}
      />,
    );
    const defaultCombobox = screen.getByRole("combobox", { name: "默认大模型" });
    expect(defaultCombobox).toHaveTextContent("跟随默认大模型");
    expect(defaultCombobox.querySelector("[data-provider-icon], svg.lucide-cloud")).toBeNull();

    rerender(
      <ModelPicker
        value="qwen-live"
        options={asrOptions}
        aria-label="识别模型"
        onChange={() => undefined}
      />,
    );
    const asrCombobox = screen.getByRole("combobox", { name: "识别模型" });
    expect(asrCombobox).toHaveTextContent("Qwen Realtime");
    expect(asrCombobox.querySelector("[data-provider-icon]")).not.toBeNull();
  });

  it("resolves default LLM provider in useUsageIssue and links to provider settings when API key is missing", () => {
    const prevProviders = useProviderStore.getState();
    const prevUi = useUiStore.getState();
    const groqProfile: ProviderProfile = {
      id: "llm-groq",
      kind: "llm:groq",
      displayName: "Groq",
      authKind: "api-key",
      capabilities: ["llm"],
      enabled: true,
      configFields: [{ key: "apiKey", label: "API Key", fieldType: "password", secret: true, capability: "llm" }],
      config: {},
      status: { configured: false, hasApiKey: false, configuredSecrets: [] },
    };
    useProviderStore.setState({
      profiles: [groqProfile],
      defaults: { ...prevProviders.defaults, llm: "llm-groq" },
    });
    function Probe() {
      const issue = useUsageIssue("default", true, "llm");
      return <div>{issue}</div>;
    }
    try {
      render(<Probe />);
      expect(screen.getByRole("status")).toHaveTextContent("Groq");
      fireEvent.click(screen.getByRole("button", { name: "去填写" }));
      expect(useUiStore.getState().modelsSection).toBe("provider:llm-groq");
    } finally {
      useProviderStore.setState({ profiles: prevProviders.profiles, defaults: prevProviders.defaults });
      useUiStore.setState({ view: prevUi.view, modelsSection: prevUi.modelsSection, simpleSettingsSection: prevUi.simpleSettingsSection });
    }
  });

  it("keeps file-only ASR providers like DeepSeek selectable in AsrModelRow after switching to another model", async () => {
    const prevProviders = useProviderStore.getState();
    const prevDict = useDictPrefs.getState().prefs;
    const bailian: ProviderProfile = {
      id: "bailian",
      kind: "sdk:bailian",
      displayName: "阿里云百炼",
      authKind: "api-key",
      capabilities: ["asr"],
      enabled: true,
      config: {},
      status: { configured: true, hasApiKey: true, configuredSecrets: ["apiKey"] },
    };
    const deepseek: ProviderProfile = {
      id: "llm-deepseek",
      kind: "llm:deepseek",
      displayName: "DeepSeek",
      authKind: "api-key",
      capabilities: ["llm", "asr"],
      enabled: true,
      config: {},
      status: { configured: true, hasApiKey: true, configuredSecrets: ["apiKey"] },
    };
    const localPack: ProviderProfile = {
      id: "local-sensevoice",
      kind: "model-pack:sherpa",
      displayName: "本地 SenseVoice",
      authKind: "none",
      capabilities: ["asr"],
      enabled: true,
      config: {},
    };
    vi.spyOn(tauri, "cmd").mockResolvedValue({
      version: 5,
      defaultRealtimeModel: "qwen-audio-3.1-asr-flash-streaming",
      defaultFileModel: "qwen-audio-3.1-asr-flash-filetrans",
      pricing: { capabilities: {}, llm: {} },
      models: [
        {
          id: "qwen-audio-3.1-asr-flash-streaming",
          label: "Qwen-Audio-3.1-ASR-Flash-Streaming",
          providerId: "bailian",
          category: "realtime",
          protocol: "dashscope-duplex",
          supportsVocabulary: true,
          supportsContext: false,
          supportsAlignmentTimestamps: false,
          emitsPartialResults: true,
          shownByDefault: true,
          scenes: ["dictationRealtime", "subtitles"],
          isDefaultRealtime: true,
          isDefaultFile: false,
          isQwenRealtime: false,
          isQwenFile: false,
          isQwenShortAudioFile: false,
          isFunasrFlashFile: false,
        },
        {
          id: "qwen-audio-3.1-asr-flash-filetrans",
          label: "Qwen-Audio-3.1-ASR-Flash-Filetrans",
          providerId: "bailian",
          category: "file",
          protocol: "file-async-oss",
          supportsVocabulary: true,
          supportsContext: false,
          supportsAlignmentTimestamps: true,
          emitsPartialResults: false,
          shownByDefault: true,
          scenes: ["dictationFile", "transcription"],
          isDefaultRealtime: false,
          isDefaultFile: true,
          isQwenRealtime: false,
          isQwenFile: false,
          isQwenShortAudioFile: false,
          isFunasrFlashFile: false,
        },
        {
          id: "local-sensevoice-sentence-int8",
          label: "SenseVoice Small 整句 INT8",
          providerId: "local-sensevoice",
          category: "realtime",
          protocol: "local-sherpa-offline",
          supportsVocabulary: false,
          supportsContext: false,
          supportsAlignmentTimestamps: false,
          emitsPartialResults: true,
          shownByDefault: true,
          scenes: ["dictationRealtime", "subtitles"],
          isDefaultRealtime: false,
          isDefaultFile: false,
          isQwenRealtime: false,
          isQwenFile: false,
          isQwenShortAudioFile: false,
          isFunasrFlashFile: false,
        },
        {
          id: "deepseek-asr",
          label: "DeepSeek-ASR",
          providerId: "llm-deepseek",
          category: "file",
          protocol: "sdk-capability-file",
          supportsVocabulary: false,
          supportsContext: false,
          supportsAlignmentTimestamps: false,
          emitsPartialResults: false,
          shownByDefault: true,
          scenes: ["dictationFile"],
          isDefaultRealtime: false,
          isDefaultFile: false,
          isQwenRealtime: false,
          isQwenFile: false,
          isQwenShortAudioFile: false,
          isFunasrFlashFile: false,
        },
      ],
      providers: { profiles: [bailian, deepseek, localPack] },
    });
    await loadModelCatalog();
    hydrateModelOptions();
    useProviderStore.setState({ profiles: [bailian, deepseek, localPack] });
    useDictPrefs.setState({ prefs: { ...prevDict, asrModel: "local-sensevoice-sentence-int8" } });
    try {
      render(<AsrModelRow />);
      fireEvent.click(screen.getByRole("combobox", { name: "识别模型" }));
      const listbox = screen.getByRole("listbox");
      expect(within(listbox).getByRole("option", { name: /DeepSeek-ASR/ })).toBeInTheDocument();
      // 同时拥有实时模型的百炼不会把文件转写模型重复列进听写下拉框
      expect(within(listbox).queryByRole("option", { name: /Filetrans/ })).toBeNull();
    } finally {
      useProviderStore.setState({ profiles: prevProviders.profiles, defaults: prevProviders.defaults });
      useDictPrefs.setState({ prefs: prevDict });
    }
  });
});
