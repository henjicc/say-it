import { describe, expect, it } from "vitest";
import { defaultLocalRules, type LocalRule } from "@/features/dictation/localRulesEngine";
import type { EditableCue } from "@/features/transcription/subtitles";
import {
  applyLocalRulesToCues,
  applyLocalRulesToPlainText,
  countEnabledCustomFindRules,
  resolveSubtitlePresetRules,
} from "./localOptimize";

function sampleCues(): EditableCue[] {
  return [
    { id: "c1", beginMs: 0, endMs: 1200, text: "嗯" },
    { id: "c2", beginMs: 1200, endMs: 4000, text: "那个，我我想做个测试Demo。" },
    { id: "c3", beginMs: 4000, endMs: 6500, text: "今天天气不错" },
  ];
}

describe("字幕本地优化 localOptimize", () => {
  it("去除语气词与口头禅预设会移除独立语气词条目并保持其余条目的时间戳不变", () => {
    // 即使全部用户规则都被关掉，快捷预设依然只针对本次操作启用对应规则，不改动用户配置。
    const disabledRules = defaultLocalRules().map((rule) => ({ ...rule, enabled: false }));
    const presetRules = resolveSubtitlePresetRules("fillers", disabledRules);
    const result = applyLocalRulesToCues(sampleCues(), presetRules);

    expect(result.removedCount).toBe(1);
    expect(result.changedCount).toBe(2);
    expect(result.cues).toEqual([
      { id: "c2", beginMs: 1200, endMs: 4000, text: "我我想做个测试Demo。" },
      { id: "c3", beginMs: 4000, endMs: 6500, text: "今天天气不错" },
    ]);
  });

  it("去除口吃重复预设只合并重复词，不误删语气词", () => {
    const presetRules = resolveSubtitlePresetRules("stutter", defaultLocalRules());
    const result = applyLocalRulesToCues(sampleCues(), presetRules);

    expect(result.removedCount).toBe(0);
    expect(result.changedCount).toBe(1);
    expect(result.cues[0].text).toBe("嗯");
    expect(result.cues[1].text).toBe("那个，我想做个测试Demo。");
  });

  it("标点与空格规整预设会补全中英文空格并清理连续标点", () => {
    const cues: EditableCue[] = [
      { id: "p1", beginMs: 0, endMs: 2000, text: "，测试Demo，，效果不错" },
    ];
    const presetRules = resolveSubtitlePresetRules("punctuation", defaultLocalRules());
    const result = applyLocalRulesToCues(cues, presetRules);

    expect(result.changedCount).toBe(1);
    expect(result.cues[0].text).toBe("测试 Demo，效果不错");
  });

  it("仅应用自定义替换预设只跑已启用的查找替换规则", () => {
    const customRules: LocalRule[] = [
      ...defaultLocalRules(),
      {
        id: "find-1",
        enabled: true,
        name: "",
        mode: "find",
        find: "Demo",
        pattern: "",
        flags: "gi",
        replacement: "示例",
      },
      {
        id: "find-2",
        enabled: false,
        name: "",
        mode: "find",
        find: "测试",
        pattern: "",
        flags: "gi",
        replacement: "演示",
      },
    ];

    expect(countEnabledCustomFindRules(customRules)).toBe(1);
    const presetRules = resolveSubtitlePresetRules("custom-find", customRules);
    const result = applyLocalRulesToCues(sampleCues(), presetRules);

    expect(result.removedCount).toBe(0);
    expect(result.changedCount).toBe(1);
    expect(result.cues[0].text).toBe("嗯");
    expect(result.cues[1].text).toBe("那个，我我想做个测试示例。");
  });

  it("未命中任何规则时返回原数组引用，避免污染撤销栈", () => {
    const clean: EditableCue[] = [
      { id: "ok1", beginMs: 0, endMs: 2000, text: "一切正常" },
    ];
    const result = applyLocalRulesToCues(clean, defaultLocalRules());
    expect(result.changedCount).toBe(0);
    expect(result.cues).toBe(clean);
  });

  it("纯文本转写应用本地规则时保留说话人前缀", () => {
    const text = "说话人 1：嗯，我我想测试Demo\n说话人 2：好的";
    const output = applyLocalRulesToPlainText(text, defaultLocalRules());
    expect(output).toBe("说话人 1：我想测试 Demo\n说话人 2：好的");
  });
});
