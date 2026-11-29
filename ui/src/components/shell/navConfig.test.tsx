import { describe, expect, it } from "vitest";
import { proNavGroups, SIMPLE_NAV } from "./navConfig";

describe("开发者入口", () => {
  it("只在开发者模式下出现", () => {
    expect(proNavGroups(true).flat().map((item) => item.view)).toContain("developer");
    expect(proNavGroups(false).flat().map((item) => item.view)).not.toContain("developer");
  });
});

describe("简单模式导航", () => {
  it("只保留语音输入、实时字幕和录音转写三项核心任务", () => {
    expect(SIMPLE_NAV.map((item) => item.view)).toEqual(["dictation", "subtitles", "transcription"]);
  });
});
