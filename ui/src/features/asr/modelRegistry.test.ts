import { beforeAll, describe, expect, it, vi } from "vitest";
import builtinModels from "../../../../shared/asr-models.json";
import { loadModelCatalog, optionsForScene, ocrOptionsForScene } from "./modelRegistry";

vi.mock("@/lib/tauri", () => ({
  CMD: { getModelCatalog: "get_model_catalog" },
  cmd: vi.fn(async () => ({
    version: 1,
    defaultRealtimeModel: "qwen-audio-3.1-asr-flash-streaming",
    defaultFileModel: "qwen-audio-3.1-asr-flash-filetrans",
    pricing: {
      capabilities: {
        "volcengine-speech.translation.doubao-mt": { billing: "tokens", currency: "CNY", inputPerMillionTokens: 1.8, outputPerMillionTokens: 5.4 },
      },
      llm: {},
    },
    models: [
      ...builtinModels,
      {
        id: "local-plugin-fixture",
        label: "本地插件模型",
        providerId: "local-plugin",
        category: "realtime",
        protocol: "local-sherpa-online",
        supportsVocabulary: false,
        supportsAlignmentTimestamps: false,
        emitsPartialResults: true,
        scenes: ["dictationRealtime"],
        isDefaultRealtime: false,
        isDefaultFile: false,
      },
      {
        id: "translation-fixture",
        label: "插件翻译模型",
        providerId: "plugin-translation",
        category: "translation",
        protocol: "plugin",
        supportsVocabulary: false,
        supportsAlignmentTimestamps: false,
        emitsPartialResults: false,
        scenes: ["subtitleTranslation"],
        isDefaultRealtime: false,
        isDefaultFile: false,
      },
    ],
    providers: {
      profiles: [
        { id: "local-ppocr", kind: "builtin-ppocr", displayName: "内置 PP-OCRv6 Tiny", capabilities: ["ocr"], enabled: true },
        { id: "apple-speech", kind: "builtin", displayName: "Apple", capabilities: ["asr"], enabled: true },
        { id: "volcengine", kind: "sdk", displayName: "火山引擎", capabilities: ["asr"], enabled: true },
        { id: "bailian", kind: "sdk", displayName: "阿里云百炼", capabilities: ["asr"], enabled: true },
        { id: "siliconflow", kind: "sdk", displayName: "硅基流动", capabilities: ["asr"], enabled: true },
        { id: "llm-groq", kind: "llm", displayName: "Groq", capabilities: ["asr"], enabled: true },
        { id: "local-plugin", kind: "plugin", displayName: "本地模型插件", capabilities: ["asr"], enabled: true },
      ],
    },
  })),
}));

describe("ASR model labels", () => {
  beforeAll(async () => {
    await loadModelCatalog();
  });

  it("内置 PP-OCR 只生成一个本地 OCR 模型选项", () => {
    const options = ocrOptionsForScene("activeAppContext");
    expect(options).toEqual([{
      value: "local-ppocr-v6-tiny", label: "PP-OCRv6 Tiny（内置）",
      providerId: "local-ppocr", remote: false,
    }]);
  });

  it("marks every ASR option as realtime or non-realtime outside its name", () => {
    const options = [
      ...optionsForScene("dictationRealtime"),
      ...optionsForScene("dictationFile"),
    ];
    expect(options.length).toBeGreaterThan(0);
    expect(options.every((option) => option.mode && !/[（(](?:实时|非实时)[）)]/u.test(option.label))).toBe(true);
    expect(options.find((option) => option.value === "apple-speech-transcriber-live")?.label)
      .toBe("Apple 系统本地识别");
    expect(options.find((option) => option.value === "seed-asr-realtime-2.0")?.label)
      .toBe("Seed-ASR-Realtime-2.0");
    expect(options.find((option) => option.value === "qwen-audio-3.1-asr-flash-streaming")?.shownByDefault)
      .toBe(true);
    expect(options.find((option) => option.value === "fun-asr-realtime-2026-02-28")?.shownByDefault)
      .toBe(false);
    expect(options.filter((option) => option.filterProviderId === "local").map((option) => option.value))
      .toEqual(["apple-speech-transcriber-live", "local-plugin-fixture"]);
    expect(options.filter((option) => option.filterProviderId === "local").every((option) => option.filterProviderLabel === "本地"))
      .toBe(true);
  });

  it("does not add ASR timing labels to non-ASR catalog entries", () => {
    const options = optionsForScene("subtitleTranslation");
    expect(options.find((option) => option.value === "translation-fixture")?.label).toBe("插件翻译模型");
    expect(options.find((option) => option.value === "volcengine-doubao-mt")).toMatchObject({
      label: "Doubao-MT",
      providerId: "volcengine",
      mode: undefined,
      price: { perMillionTokens: true },
    });
  });
});
