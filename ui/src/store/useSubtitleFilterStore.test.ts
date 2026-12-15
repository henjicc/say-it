import { describe, expect, it } from "vitest";
import {
  applySubtitleFilterPreview,
  defaultSubtitleFilterConfig,
  parseImportedFilterFile,
  parseSubtitleFilterText,
  serializeSubtitleFilterText,
} from "./useSubtitleFilterStore";

describe("useSubtitleFilterStore 工具函数", () => {
  it("解析与序列化带别名、自定义替换和注释的批量词表", () => {
    const parsed = parseSubtitleFilterText(`
      # 直播屏蔽词
      CCP
      President Xi | 习主席, XJP => [已屏蔽]
      SteamID_9527 = [隐私]
      ---
    `);
    expect(parsed).toHaveLength(3);
    expect(parsed[0]).toMatchObject({ term: "CCP", aliases: [], replacement: "" });
    expect(parsed[1]).toMatchObject({
      term: "President Xi",
      aliases: ["习主席", "XJP"],
      replacement: "[已屏蔽]",
    });
    expect(parsed[2]).toMatchObject({ term: "SteamID_9527", aliases: [], replacement: "[隐私]" });

    const serialized = serializeSubtitleFilterText(parsed);
    expect(serialized).toContain("President Xi | 习主席, XJP => [已屏蔽]");
    expect(serialized).toContain("SteamID_9527 => [隐私]");
  });

  it("支持导入 JSON 对象/数组与纯文本文件", () => {
    const fromJson = parseImportedFilterFile(
      JSON.stringify({ rules: [{ term: "Alpha", aliases: ["A1"], replacement: "***" }] }),
      "stream.json",
    );
    expect(fromJson).toHaveLength(1);
    expect(fromJson[0]).toMatchObject({ term: "Alpha", aliases: ["A1"], replacement: "***" });

    const fromTxt = parseImportedFilterFile("Beta | B1 => [MASK]\n", "stream.txt");
    expect(fromTxt).toHaveLength(1);
    expect(fromTxt[0]).toMatchObject({ term: "Beta", aliases: ["B1"], replacement: "[MASK]" });
  });

  it("前端预览过滤支持点号分隔、大小写、不跨逗号误杀与原文/译文分别开关", () => {
    const config = {
      ...defaultSubtitleFilterConfig(),
      enabled: true,
      filterOriginal: true,
      filterTranslation: false,
      rules: [
        { id: "1", term: "CCP", aliases: [], replacement: "", enabled: true },
        { id: "2", term: "President Xi", aliases: ["XJP"], replacement: "[MASK]", enabled: true },
        { id: "3", term: "不安全", aliases: [], replacement: "", enabled: true },
      ],
    };
    expect(applySubtitleFilterPreview("Join C.C.P. and President Xi (accp ok)", config, "original"))
      .toBe("Join ***. and [MASK] (accp ok)");
    expect(applySubtitleFilterPreview("这事不，安全第一", config, "original"))
      .toBe("这事不，安全第一");
    expect(applySubtitleFilterPreview("C.C.P. 译文不过滤", config, "translation"))
      .toBe("C.C.P. 译文不过滤");
  });
});
