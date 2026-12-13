import { describe, expect, it } from "vitest";
import {
  applyRulesPure,
  defaultLocalRules,
  mergeLocalRules,
  parseFindRulesFromText,
  parseRegexRulesFromText,
  serializeFindRulesToText,
  serializeRegexRulesToText,
  type LocalRule,
} from "./localRulesEngine";

const LEGACY_FILLERS_CORE: LocalRule = {
  id: "fillers-core",
  enabled: false,
  builtin: true,
  name: "去语气词（嗯/呃/唉/哎…）",
  pattern: "(?:嗯|呃|唉|呣|哎|噢|喔|唔|咦|嗯哼|呵呵)+",
  flags: "g",
  replacement: "",
  note: "这些字几乎不构成正常词语，任意位置出现都按语气词删除。可在此自行增减。",
};

describe("本地规则升级合并", () => {
  it("没改过的内置规则升级到当前预置，用户改过的开关和内容保留", () => {
    const presets = defaultLocalRules();
    const edited = { ...presets.find((r) => r.id === "fillers-soft")!, pattern: "我的写法", enabled: false };
    const merged = mergeLocalRules([LEGACY_FILLERS_CORE, edited]);

    const core = merged.find((r) => r.id === "fillers-core")!;
    expect(core.pattern).toBe(presets.find((r) => r.id === "fillers-core")!.pattern);
    expect(core.enabled).toBe(false);
    expect(merged.find((r) => r.id === "fillers-soft")).toEqual(edited);
  });

  it("新增的内置规则插在预置顺序里的位置，不追加到删除句末标点之后", () => {
    const stored = defaultLocalRules().filter((r) => r.id !== "dedupe-stutter");
    const ids = mergeLocalRules(stored).map((r) => r.id);
    expect(ids.indexOf("dedupe-stutter")).toBe(ids.indexOf("fillers-en") + 1);
  });
});

describe("默认规则", () => {
  it("清掉语气词、句首口头禅和口吃重复，保留叹词、实义的“这个”和问号", () => {
    const text = "嗯，然后我我觉得可以。嗯，然后的话哎呀太宽了。这个可不行，你觉得呢？";
    expect(applyRulesPure(text, defaultLocalRules())).toBe("我觉得可以。哎呀太宽了。这个可不行，你觉得呢？");
  });

  it("不误删有意思的追问、短回复和隔着标点的分句", () => {
    const rules = defaultLocalRules();
    expect(applyRulesPure("他走了。然后呢？", rules)).toBe("他走了。然后呢？");
    expect(applyRulesPure("然后呢", rules)).toBe("然后呢");
    expect(applyRulesPure("哦。", rules)).toBe("哦");
    expect(applyRulesPure("你相信我，我们能赢。", rules)).toBe("你相信我，我们能赢");
    expect(applyRulesPure("然后然后我觉得可以", rules)).toBe("我觉得可以");
  });
});

describe("热词别名、黑名单与批量文本编辑", () => {
  it("支持别名替换与上下文黑名单，并高效处理上千词条", () => {
    const bulk: LocalRule[] = Array.from({ length: 2000 }, (_, i) => ({
      id: `hot-${i}`,
      enabled: true,
      name: "",
      pattern: "",
      flags: "gi",
      mode: "find",
      find: `测试热词${i}`,
      aliases: [`term_${i}`],
      replacement: `替换词${i}`,
    }));
    bulk.push({
      id: "claude",
      enabled: true,
      name: "",
      pattern: "",
      flags: "gi",
      mode: "find",
      find: "克劳德",
      aliases: ["cloud"],
      blacklist: ["weather", "天气"],
      replacement: "Claude",
    });

    expect(applyRulesPure("今天用克劳德和cloud写代码，命中term_1999", bulk)).toBe(
      "今天用Claude和Claude写代码，命中替换词1999",
    );
    expect(applyRulesPure("check the weather cloud today", bulk)).toBe("check the weather cloud today");
    expect(applyRulesPure("今天天气不错，cloud很低", bulk)).toBe("今天天气不错，cloud很低");
    expect(applyRulesPure("unweathered cloud code", bulk)).toBe("unweathered Claude code");
  });

  it("纯文本批量导入与序列化往返保持别名、黑名单和大小写设置", () => {
    const parsed = parseFindRulesFromText(
      [
        "# 注释行",
        "克劳德, cloud = Claude ! weather, 天气",
        "[Aa] Go = Go语言",
      ].join("\n"),
    );
    expect(parsed).toHaveLength(2);
    expect(parsed[0]).toMatchObject({
      mode: "find",
      find: "克劳德",
      aliases: ["cloud"],
      replacement: "Claude",
      blacklist: ["weather", "天气"],
      flags: "gi",
    });
    expect(parsed[1]).toMatchObject({
      mode: "find",
      find: "Go",
      replacement: "Go语言",
      flags: "g",
    });
    const text = serializeFindRulesToText(parsed);
    expect(text).toContain("克劳德, cloud = Claude ! weather, 天气");
    expect(text).toContain("[Aa] Go = Go语言");
  });

  it("自定义正则批量解析支持黑名单并报告语法错误", () => {
    const { rules, errors } = parseRegexRulesFromText(
      "/\\bfoo\\b/gi => bar ! keepfoo\n/([/g => broken",
    );
    expect(rules).toHaveLength(1);
    expect(errors).toHaveLength(1);
    expect(applyRulesPure("use foo here", rules)).toBe("use bar here");
    expect(applyRulesPure("keepfoo use foo here", rules)).toBe("keepfoo use foo here");
    expect(serializeRegexRulesToText(rules)).toBe("/\\bfoo\\b/gi => bar ! keepfoo");
  });
});
