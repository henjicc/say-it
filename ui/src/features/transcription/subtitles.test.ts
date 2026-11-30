import { describe, expect, it } from "vitest";
import {
  buildCues,
  formatExportContent,
  formatTypography,
  speakerText,
} from "@/features/transcription/subtitles";
import type { TranscriptionResult } from "@/store/useTranscriptionStore";

const sentence = (text: string, speakerId?: number) => ({ beginTime: 0, endTime: 0, text, speakerId, words: [] });

describe("speakerText", () => {
  it("合并同一说话人连续的句子并标出说话人", () => {
    const result: TranscriptionResult = {
      transcripts: [{ text: "", sentences: [sentence("先说预算。", 0), sentence("下周定。", 0), sentence("好的。", 1)] }],
    };
    expect(speakerText(result)).toBe("说话人 0：先说预算。下周定。\n\n说话人 1：好的。");
  });

  it("没有说话人信息时与纯文本一致", () => {
    const result: TranscriptionResult = { transcripts: [{ text: "全文", sentences: [sentence("全文")] }] };
    expect(speakerText(result)).toBe("全文");
  });
});

describe("buildCues & formatTypography", () => {
  it("锚定原句切片时不劈开 BPE 英文子词，并自动补中英空格、规范大小写与去行尾弱标点", () => {
    const result: TranscriptionResult = {
      transcripts: [
        {
          text: "",
          sentences: [
            {
              beginTime: 0,
              endTime: 6000,
              text: "测试一下示例设备Nova Pro 9的屏幕，再用ChatGPT检查这个app和UI排版，",
              words: [
                { beginTime: 0, endTime: 400, text: "测试一下" },
                { beginTime: 400, endTime: 700, text: "示例设备" },
                { beginTime: 700, endTime: 850, text: "N" },
                { beginTime: 850, endTime: 1000, text: "ova" },
                { beginTime: 1000, endTime: 1200, text: "Pro" },
                { beginTime: 1200, endTime: 1500, text: "9" },
                { beginTime: 1500, endTime: 2400, text: "的屏幕", punctuation: "，" },
                { beginTime: 2600, endTime: 2900, text: "再用" },
                { beginTime: 2900, endTime: 3100, text: "Chat" },
                { beginTime: 3100, endTime: 3250, text: "G" },
                { beginTime: 3250, endTime: 3400, text: "PT" },
                { beginTime: 3400, endTime: 4200, text: "检查这个" },
                { beginTime: 4200, endTime: 4500, text: "app" },
                { beginTime: 4500, endTime: 4800, text: "和" },
                { beginTime: 4800, endTime: 5100, text: "UI" },
                { beginTime: 5100, endTime: 5800, text: "排版", punctuation: "，" },
              ],
            },
          ],
        },
      ],
    };

    const cues = buildCues(result, { maxWidth: 22 });
    expect(cues.map((cue) => cue.text)).toEqual([
      "测试一下示例设备 Nova Pro 9 的屏幕",
      "再用 ChatGPT 检查这个 App 和 UI 排版",
    ]);
  });

  it("支持自定义词库大小写且不误伤普通英文单词", () => {
    expect(formatTypography("用sayit做一份spec文档，apple不错？", {
      stripTrailingPunctuation: true,
      customTerms: ["SayIt"],
    })).toBe("用 SayIt 做一份 Spec 文档，apple 不错？");
  });

  it("支持导出 SRT、VTT、LRC 和带时间文本", () => {
    const cues = [{ id: "1", beginMs: 1200, endMs: 3500, text: "你好世界" }];
    expect(formatExportContent("vtt", cues)).toContain("WEBVTT\n\n00:00:01.200 --> 00:00:03.500\n你好世界");
    expect(formatExportContent("lrc", cues)).toBe("[00:01.20]你好世界");
    expect(formatExportContent("timedTxt", cues)).toBe("[00:01] 你好世界");
  });
});
