import { afterEach, describe, expect, it } from "vitest";
import {
  LOCAL_SOURCE_KEY,
  orderModelSources,
  sourceSortInitial,
  useProviderOrderStore,
} from "./providerOrder";

describe("providerOrder", () => {
  afterEach(() => {
    useProviderOrderStore.getState().resetOrder();
  });

  it("maps Chinese pinyin and English initials onto the same A-Z alphabet", () => {
    expect(sourceSortInitial("阿里云百炼")).toBe("A");
    expect(sourceSortInitial("DeepSeek")).toBe("D");
    expect(sourceSortInitial("Google Gemini")).toBe("G");
    expect(sourceSortInitial("Groq")).toBe("G");
    expect(sourceSortInitial("硅基流动")).toBe("G");
    expect(sourceSortInitial("火山引擎")).toBe("H");
    expect(sourceSortInitial("MiniMax")).toBe("M");
    expect(sourceSortInitial("派欧云")).toBe("P");
    expect(sourceSortInitial("小米 MiMo")).toBe("X");
    expect(sourceSortInitial("智谱")).toBe("Z");
  });

  it("places local first by default and mixes Chinese and English providers alphabetically", () => {
    const sources = [
      { key: "volcengine", label: "火山引擎" },
      { key: "llm-siliconflow", label: "硅基流动" },
      { key: "llm-deepseek", label: "DeepSeek" },
      { key: LOCAL_SOURCE_KEY, label: "本地模型" },
      { key: "llm-bigmodel", label: "智谱" },
      { key: "llm-groq", label: "Groq" },
      { key: "bailian", label: "阿里云百炼" },
      { key: "llm-mimo", label: "小米 MiMo" },
      { key: "llm-minimax", label: "MiniMax" },
    ];
    const ordered = orderModelSources(sources, [], (item) => item.key, (item) => item.label);
    expect(ordered.map((item) => item.label)).toEqual([
      "本地模型",
      "阿里云百炼",
      "DeepSeek",
      "硅基流动",
      "Groq",
      "火山引擎",
      "MiniMax",
      "小米 MiMo",
      "智谱",
    ]);
  });

  it("respects custom drag order including moving local away from the top, and appends newly added providers", () => {
    const sources = [
      { key: LOCAL_SOURCE_KEY, label: "本地模型" },
      { key: "bailian", label: "阿里云百炼" },
      { key: "llm-deepseek", label: "DeepSeek" },
      { key: "llm-groq", label: "Groq" },
      { key: "llm-mimo", label: "小米 MiMo" },
    ];
    const saved = ["llm-deepseek", "bailian", LOCAL_SOURCE_KEY, "llm-groq"];
    const ordered = orderModelSources(sources, saved, (item) => item.key, (item) => item.label);
    expect(ordered.map((item) => item.key)).toEqual([
      "llm-deepseek",
      "bailian",
      LOCAL_SOURCE_KEY,
      "llm-groq",
      "llm-mimo",
    ]);
  });

  it("persists custom order to localStorage via store", () => {
    useProviderOrderStore.getState().setOrder(["llm-groq", LOCAL_SOURCE_KEY, "bailian"]);
    expect(useProviderOrderStore.getState().order).toEqual(["llm-groq", LOCAL_SOURCE_KEY, "bailian"]);
    expect(JSON.parse(localStorage.getItem("sayItModelSourceOrder") || "[]")).toEqual([
      "llm-groq",
      LOCAL_SOURCE_KEY,
      "bailian",
    ]);
  });
});
