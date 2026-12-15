import { describe, expect, it } from "vitest";
import {
  applySubtitleFilterPreview,
  defaultSubtitleFilterConfig,
  mergeImportedSubtitleFilterRules,
  parseImportedFilterFile,
  serializeSubtitleFilterText,
} from "./useSubtitleFilterStore";

describe("useSubtitleFilterStore（复用本地规则引擎）", () => {
  it("支持导入纯文本查找词、别名、黑名单、正则与 JSON 文件", () => {
    const fromTxt = parseImportedFilterFile(`
      # 直播过滤规则
      CCP
      President Xi | 习主席, XJP => [已屏蔽] ! history
      /1[3-9]\\d{9}/g => [手机号]
      ---
    `, "stream.txt");
    expect(fromTxt).toHaveLength(3);
    expect(fromTxt[0]).toMatchObject({ mode: "regex", pattern: "1[3-9]\\d{9}", replacement: "[手机号]" });
    expect(fromTxt[1]).toMatchObject({ mode: "find", find: "CCP", replacement: "" });
    expect(fromTxt[2]).toMatchObject({
      mode: "find",
      find: "President Xi",
      aliases: ["习主席", "XJP"],
      blacklist: ["history"],
      replacement: "[已屏蔽]",
    });

    const serialized = serializeSubtitleFilterText(fromTxt);
    expect(serialized).toContain("President Xi, 习主席, XJP = [已屏蔽] ! history");
    expect(serialized).toContain("/1[3-9]\\d{9}/g => [手机号]");

    const fromJson = parseImportedFilterFile(
      JSON.stringify({ rules: [{ term: "Alpha", aliases: ["A1"], replacement: "***" }] }),
      "stream.json",
    );
    expect(fromJson).toHaveLength(1);
    expect(fromJson[0]).toMatchObject({ mode: "find", find: "Alpha", aliases: ["A1"], replacement: "***" });
  });

  it("导入合并按归一化主词合并别名并更新同名正则", () => {
    const existing = parseImportedFilterFile("CCP = [旧]\n/\\d{4}/g => [数字]", "a.txt");
    const incoming = parseImportedFilterFile("C.C.P. | 中共 = [新]\n/\\d{4}/g => [码]", "b.txt");
    const merged = mergeImportedSubtitleFilterRules(existing, incoming);
    expect(merged).toHaveLength(2);
    const findRule = merged.find((r) => r.mode === "find");
    expect(findRule?.aliases).toEqual(["中共"]);
    expect(findRule?.replacement).toBe("[新]");
    const regexRule = merged.find((r) => r.mode === "regex");
    expect(regexRule?.replacement).toBe("[码]");
  });

  it("前端预览共用本地规则引擎：支持模糊分隔符、默认星号、黑名单、正则与原文/译文独立开关", () => {
    const config = {
      ...defaultSubtitleFilterConfig(),
      enabled: true,
      filterOriginal: true,
      filterTranslation: false,
      rules: [
        { id: "1", enabled: true, name: "", mode: "find" as const, find: "CCP", pattern: "", flags: "gi", replacement: "" },
        { id: "2", enabled: true, name: "", mode: "find" as const, find: "President Xi", aliases: ["XJP"], blacklist: ["history"], pattern: "", flags: "gi", replacement: "[MASK]" },
        { id: "3", enabled: true, name: "", mode: "find" as const, find: "不安全", pattern: "", flags: "gi", replacement: "" },
        { id: "4", enabled: true, name: "手机号", mode: "regex" as const, find: "", pattern: "1[3-9]\\d(\\d{4})(\\d{4})", flags: "g", replacement: "1**$2" },
      ],
    };
    expect(applySubtitleFilterPreview("Join C.C.P. and President Xi (accp ok), 13812345678", config, "original"))
      .toBe("Join ***. and [MASK] (accp ok), 1**5678");
    expect(applySubtitleFilterPreview("Read history about President Xi", config, "original"))
      .toBe("Read history about President Xi");
    expect(applySubtitleFilterPreview("这事不，安全第一", config, "original"))
      .toBe("这事不，安全第一");
    expect(applySubtitleFilterPreview("C.C.P. 译文不过滤", config, "translation"))
      .toBe("C.C.P. 译文不过滤");
  });
});
