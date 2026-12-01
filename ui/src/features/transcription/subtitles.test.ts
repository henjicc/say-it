import { describe, expect, it } from "vitest";
import {
  buildCues,
  buildPauseAnnotatedTranscript,
  findBestSplitOffset,
  formatExportContent,
  formatTypography,
  hasWordTimestamps,
  parseSubtitleText,
  shiftCuesTiming,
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

  it("支持导出 SRT、VTT、LRC 和无时间戳 TXT", () => {
    const cues = [{ id: "1", beginMs: 1200, endMs: 3500, text: "你好世界" }];
    expect(formatExportContent("vtt", cues)).toContain("WEBVTT\n\n00:00:01.200 --> 00:00:03.500\n你好世界");
    expect(formatExportContent("lrc", cues)).toBe("[00:01.20]你好世界");
    expect(formatExportContent("txt", cues)).toBe("你好世界");
  });

  it("无标点连续长口播不会劈开复合名词和动宾短语，优先在自然语意处均衡断句", () => {
    const chars = Array.from("今天咱们试着自己做一个完全免费无广的格式转换工具分享给大家");
    const result: TranscriptionResult = {
      transcripts: [
        {
          text: "",
          sentences: [
            {
              beginTime: 0,
              endTime: chars.length * 150,
              text: chars.join(""),
              words: chars.map((ch, i) => ({
                beginTime: i * 150,
                endTime: (i + 1) * 150,
                text: ch,
              })),
            },
          ],
        },
      ],
    };

    const cues = buildCues(result, { maxWidth: 22 });
    expect(cues.length).toBeGreaterThanOrEqual(2);
    expect(cues.some((cue) => cue.text.includes("格式转换工具"))).toBe(true);
    expect(cues.every((cue) => !cue.text.endsWith("的") && !cue.text.endsWith("格式") && !cue.text.endsWith("无"))).toBe(true);
  });

  it("长句先按分句标点切分，不把下一分句的开头跨逗号硬拼到前一句末尾", () => {
    const text = "前半段主要负责后台构建，而后面剩下的大部分日常操作呢基本都是在本地完成的。";
    const chars = Array.from(text);
    const result: TranscriptionResult = {
      transcripts: [
        {
          text,
          sentences: [
            {
              beginTime: 0,
              endTime: chars.length * 120,
              text,
              words: chars.map((ch, i) => ({
                beginTime: i * 120,
                endTime: (i + 1) * 120,
                text: ch,
              })),
            },
          ],
        },
      ],
    };

    const cues = buildCues(result, { maxWidth: 22 });
    expect(cues[0]?.text).toBe("前半段主要负责后台构建");
    expect(cues.slice(1).join("")).not.toContain("，");
  });

  it("展开跨词合并的中文 BPE token 后可准确识别真实词边界，不误伤多字词尾字", () => {
    const text = "这样就能一边看着菜单一边在示例软件里逐项核对结果";
    const tokens = ["这样", "就能", "一边", "看着", "菜", "单一", "边", "在示例", "软件", "里", "逐项", "核对", "结果"];
    let t = 0;
    const result: TranscriptionResult = {
      transcripts: [
        {
          text,
          sentences: [
            {
              beginTime: 0,
              endTime: tokens.length * 200,
              text,
              words: tokens.map((token) => {
                const beginTime = t;
                t += 200;
                return { beginTime, endTime: t, text: token };
              }),
            },
          ],
        },
      ],
    };

    const cues = buildCues(result, { maxWidth: 16 });
    expect(cues.map((cue) => cue.text)).toEqual([
      "这样就能一边看着菜单",
      "一边在示例软件里逐项核对结果",
    ]);
  });

  it("手动拆分选点吸附到词与语意边界，不从英文词或复合词中间切开", () => {
    const text = "大家平时开发的时候呢经常需要同时跑代码设计UI";
    const cut = findBestSplitOffset(text, 0.5);
    const left = text.slice(0, cut);
    const right = text.slice(cut);
    expect(left.endsWith("呢") || right.startsWith("经常")).toBe(true);
    expect(`${left}${right}`).toBe(text);
  });

  it("结合波形停顿区间与 ASR 词间间隙在合法词边界插入 [停顿] 标记", () => {
    const result: TranscriptionResult = {
      transcripts: [
        {
          text: "",
          sentences: [
            {
              beginTime: 0,
              endTime: 3000,
              text: "先介绍方案再演示功能效果",
              words: [
                { beginTime: 0, endTime: 500, text: "先介绍" },
                { beginTime: 500, endTime: 1000, text: "方案" },
                { beginTime: 1000, endTime: 1800, text: "再演示" },
                { beginTime: 2200, endTime: 3000, text: "功能效果" },
              ],
            },
          ],
        },
      ],
    };
    expect(hasWordTimestamps(result)).toBe(true);
    const annotated = buildPauseAnnotatedTranscript(result, [{ beginMs: 900, endMs: 1150 }]);
    expect(annotated).toBe("先介绍方案 [停顿] 再演示 [停顿] 功能效果");
  });
});

describe("parseSubtitleText & shiftCuesTiming", () => {
  it("解析 SRT 与 WebVTT 字幕并支持整体时间偏移", () => {
    const srt = "1\r\n00:00:01,200 --> 00:00:03,500\r\n第一句字幕\r\n\r\n2\r\n00:00:04,000 --> 00:00:06,250\r\n第二句\r\n换行内容\r\n";
    const cues = parseSubtitleText(srt);
    expect(cues).toHaveLength(2);
    expect(cues[0]).toMatchObject({ beginMs: 1200, endMs: 3500, text: "第一句字幕" });
    expect(cues[1]).toMatchObject({ beginMs: 4000, endMs: 6250, text: "第二句\n换行内容" });

    const vtt = "WEBVTT\n\n00:01.500 --> 00:03.000\n短时间码格式\n";
    const vttCues = parseSubtitleText(vtt);
    expect(vttCues).toHaveLength(1);
    expect(vttCues[0]).toMatchObject({ beginMs: 1500, endMs: 3000, text: "短时间码格式" });

    const shifted = shiftCuesTiming(cues, -1500);
    expect(shifted[0].beginMs).toBe(0);
    expect(shifted[0].endMs).toBe(2000);
    expect(shifted[1].beginMs).toBe(2500);
    expect(shifted[1].endMs).toBe(4750);
  });
});
