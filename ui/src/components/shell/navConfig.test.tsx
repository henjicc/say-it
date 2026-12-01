import { describe, expect, it } from "vitest";
import { proNavGroups, SIMPLE_NAV } from "./navConfig";

describe("开发者入口", () => {
  it("只在开发者模式下出现", () => {
    expect(proNavGroups(true).flat().map((item) => item.view)).toContain("developer");
    expect(proNavGroups(false).flat().map((item) => item.view)).not.toContain("developer");
  });
});

describe("简单模式导航", () => {
  it("将语音输入、字幕工具、录音转写与更多功能放前面，设置放最后一位", () => {
    expect(SIMPLE_NAV.map((item) => item.view)).toEqual(["dictation", "subtitles", "transcription", "assistant", "settings"]);
    expect(SIMPLE_NAV.map((item) => item.label)).toEqual(["语音输入", "字幕工具", "录音转写", "更多功能", "设置"]);
  });
});
