import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_LIVE_INTERPRET_PREFS, DEFAULT_LIVE_INTERPRET_RUNTIME, useLiveInterpretStore } from "@/store/useLiveInterpretStore";
import { LiveInterpretControls, LiveInterpretStage } from "./LiveInterpretPanel";

vi.mock("@/lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/tauri")>();
  return {
    ...actual,
    cmd: vi.fn(async (name: string) => {
      if (name === actual.CMD.listAudioDevices) return { inputs: [], outputs: [] };
      if (name === actual.CMD.listLiveInterpretModels) return [];
      if (name === actual.CMD.getLiveInterpretState) return DEFAULT_LIVE_INTERPRET_RUNTIME;
      if (name === actual.CMD.getObsInterpretAudioStatus) return { ready: false, connected: false, url: "", installed: false };
      return null;
    }),
    on: vi.fn(async () => () => {}),
  };
});

beforeEach(() => {
  useLiveInterpretStore.setState({
    prefs: { ...DEFAULT_LIVE_INTERPRET_PREFS, model: "qwen3.8-livetranslate-flash-realtime", audioOutputMode: "none" },
    runtime: { ...DEFAULT_LIVE_INTERPRET_RUNTIME },
    models: [
      {
        id: "qwen3.8-livetranslate-flash-realtime",
        label: "Qwen3.8-LiveTranslate-Flash-Realtime",
        providerId: "bailian-livetranslate",
        credentialProviderId: "bailian",
        hasCredentials: true,
      },
    ],
    modelsLoaded: true,
  });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("LiveInterpretPanel 关闭声音输出模式", () => {
  it("选择关闭声音输出时收起音色与耳机监听，并在舞台标注关闭声音与纯文字提示", () => {
    render(
      <>
        <LiveInterpretControls simple />
        <LiveInterpretStage />
      </>,
    );

    const voiceReveal = screen.getByText("译文音色").closest("[aria-hidden]");
    expect(voiceReveal?.getAttribute("aria-hidden")).toBe("true");

    const monitorReveal = screen.getByText("本地耳机监听").closest("[aria-hidden]");
    expect(monitorReveal?.getAttribute("aria-hidden")).toBe("true");

    expect(screen.getByText("关闭声音")).toBeTruthy();
    expect(screen.getByText(/已关闭声音输出，原文与译文将流式显示在此处/)).toBeTruthy();
  });
});
