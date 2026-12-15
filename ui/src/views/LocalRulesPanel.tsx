import { Tooltip } from "@/components/ui/Tooltip";
import { useEffect, useMemo, useRef, useState } from "react";
import { useI18n, useT, type MessageKey } from "@/i18n";
import { FileText, Plus, SlidersHorizontal, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Input, Textarea } from "@/components/ui/Input";
import { CheckField } from "@/components/ui/Field";
import { Group } from "@/components/ui/Group";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Checkbox } from "@/components/ui/Checkbox";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { Tabs } from "@/components/ui/Tabs";
import { cn } from "@/lib/cn";
import { isImeComposing } from "@/lib/ime";
import { useDictPrefs } from "@/store/useDictPrefs";
import {
  displayLocalRuleName,
  displayLocalRuleNote,
  parseFindRulesFromText,
  parseRegexRulesFromText,
  serializeFindRulesToText,
  serializeRegexRulesToText,
  splitRuleTerms,
  validateRule,
  type ApplyRulesOptions,
  type LocalRule,
} from "@/features/dictation/localRulesEngine";
import { runLocalRules } from "@/features/dictation/localRules";

const FLAG_KEYS = ["g", "i", "m"] as const;

function newRule(name: string): LocalRule {
  return {
    id: crypto.randomUUID(),
    enabled: true,
    name,
    pattern: "",
    flags: "g",
    replacement: "",
  };
}

function newFindRule(): LocalRule {
  return {
    id: crypto.randomUUID(),
    enabled: true,
    name: "",
    pattern: "",
    flags: "gi",
    replacement: "",
    mode: "find",
    find: "",
  };
}

/**
 * 规则行内草稿输入框：聚焦编辑期间始终由本地同步状态驱动，失焦、非组合态回车或卸载时再提交。
 * 避免别名/黑名单的 `splitRuleTerms().join(", ")` 与后端 trim/去重合并在打字或中文输入法组合期间
 * 改写 DOM 值，从而打断输入法或吞掉逗号与空格。
 */
function DraftRuleInput({
  value,
  onCommit,
  onBlur,
  onKeyDown,
  ...props
}: Omit<React.ComponentProps<typeof Input>, "value" | "onChange"> & {
  value: string;
  onCommit: (next: string) => void;
}) {
  const [editingValue, setEditingValue] = useState<string | null>(null);
  const editingRef = useRef<string | null>(null);
  const externalValueRef = useRef(value);
  const onCommitRef = useRef(onCommit);
  externalValueRef.current = value;
  onCommitRef.current = onCommit;

  const commitIfDirty = () => {
    const pending = editingRef.current;
    editingRef.current = null;
    if (pending !== null && pending !== externalValueRef.current) {
      onCommitRef.current(pending);
    }
  };

  useEffect(() => () => commitIfDirty(), []);

  return (
    <Input
      {...props}
      value={editingValue ?? value}
      onChange={(event) => {
        const next = event.target.value;
        editingRef.current = next;
        setEditingValue(next);
      }}
      onBlur={(event) => {
        commitIfDirty();
        setEditingValue(null);
        onBlur?.(event);
      }}
      onKeyDown={(event) => {
        if (event.key === "Enter" && !isImeComposing(event)) {
          event.currentTarget.blur();
        }
        onKeyDown?.(event);
      }}
    />
  );
}

export interface LocalRulesEditorProps {
  rules: LocalRule[];
  onChangeRules: (actionKey: MessageKey, updater: (current: LocalRule[]) => LocalRule[]) => void;
  saveError?: string;
  onResetDefaults?: () => void;
  findGroupRight?: React.ReactNode;
  findReplacePlaceholder?: string;
  allowBareTermBulk?: boolean;
  previewOptions?: ApplyRulesOptions;
  defaultPreviewSample?: string;
  showPreview?: boolean;
}

/** 听写「本地规则」与实时字幕「过滤」共用的查找替换 + 正则表达式规则编辑器。 */
export function LocalRulesEditor({
  rules,
  onChangeRules,
  saveError = "",
  onResetDefaults,
  findGroupRight,
  findReplacePlaceholder,
  allowBareTermBulk = false,
  previewOptions,
  defaultPreviewSample: defaultPreviewSampleProp,
  showPreview = true,
}: LocalRulesEditorProps) {
  const { t, locale } = useI18n();
  const regexRules = rules.filter((r) => r.mode !== "find");
  const findRules = rules.filter((r) => r.mode === "find");

  const flagOptions = useMemo<{ flag: string; label: string }[]>(() => [
    { flag: "g", label: t("dictation.localRules.flag.g") },
    { flag: "i", label: t("dictation.localRules.flag.i") },
    { flag: "m", label: t("dictation.localRules.flag.m") },
  ], [t]);

  const [editingId, setEditingId] = useState<string | null>(null);
  const [expandedFindId, setExpandedFindId] = useState<string | null>(null);
  const [findSearch, setFindSearch] = useState("");
  const [findVisibleLimit, setFindVisibleLimit] = useState(50);
  const [bulkOpen, setBulkOpen] = useState(false);
  const [bulkTab, setBulkTab] = useState<"find" | "regex">("find");
  const [bulkFindText, setBulkFindText] = useState("");
  const [bulkRegexText, setBulkRegexText] = useState("");
  const [bulkError, setBulkError] = useState("");
  const defaultPreviewSample = defaultPreviewSampleProp ?? t("dictation.localRules.previewSample");
  const prevDefaultSampleRef = useRef(defaultPreviewSample);
  const [previewIn, setPreviewIn] = useState(defaultPreviewSample);
  const [previewOut, setPreviewOut] = useState("");
  const [previewNote, setPreviewNote] = useState("");
  const debounce = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    if (prevDefaultSampleRef.current !== defaultPreviewSample) {
      setPreviewIn((current) => (current === prevDefaultSampleRef.current ? defaultPreviewSample : current));
      prevDefaultSampleRef.current = defaultPreviewSample;
    }
  }, [defaultPreviewSample]);

  const filteredFindRules = useMemo(() => {
    const q = findSearch.trim().toLowerCase();
    if (!q) return findRules;
    return findRules.filter((r) =>
      (r.find ?? "").toLowerCase().includes(q)
      || r.replacement.toLowerCase().includes(q)
      || (r.aliases ?? []).some((a) => a.toLowerCase().includes(q))
      || (r.blacklist ?? []).some((b) => b.toLowerCase().includes(q)),
    );
  }, [findRules, findSearch]);
  const visibleFindRules = filteredFindRules.slice(0, findVisibleLimit);

  const bulkFindCount = useMemo(
    () => (bulkOpen && bulkTab === "find" ? parseFindRulesFromText(bulkFindText, { allowBareTerm: allowBareTermBulk }).length : 0),
    [bulkOpen, bulkTab, bulkFindText, allowBareTermBulk],
  );
  const bulkRegexCount = useMemo(
    () => (bulkOpen && bulkTab === "regex" ? parseRegexRulesFromText(bulkRegexText, locale).rules.length : 0),
    [bulkOpen, bulkTab, bulkRegexText, locale],
  );

  const openBulkEditor = (tab: "find" | "regex") => {
    setBulkTab(tab);
    setBulkFindText(serializeFindRulesToText(rules));
    setBulkRegexText(serializeRegexRulesToText(rules));
    setBulkError("");
    setBulkOpen(true);
  };

  const applyBulkEdit = () => {
    setBulkError("");
    if (bulkTab === "find") {
      const nextFind = parseFindRulesFromText(bulkFindText, { allowBareTerm: allowBareTermBulk });
      onChangeRules("dictation.localRules.action.bulkFind", (current) => [
        ...current.filter((item) => item.mode !== "find"),
        ...nextFind,
      ]);
      setBulkOpen(false);
      return;
    }
    const { rules: nextCustomRegex, errors } = parseRegexRulesFromText(bulkRegexText, locale);
    if (errors.length > 0) {
      setBulkError(errors.slice(0, 5).join(t("dictation.localRules.errorSep")));
      return;
    }
    onChangeRules("dictation.localRules.action.bulkRegex", (current) => [
      ...current.filter((item) => item.mode !== "find" && item.builtin),
      ...nextCustomRegex,
      ...current.filter((item) => item.mode === "find"),
    ]);
    setBulkOpen(false);
  };

  // 试运行：在 worker 里跑当前规则，展示处理结果。打开页面时立即跑，之后的修改防抖。
  const previewed = useRef(false);
  const previewSeq = useRef(0);
  useEffect(() => {
    if (!showPreview) return;
    if (debounce.current) clearTimeout(debounce.current);
    const delay = previewed.current ? 250 : 0;
    const seq = ++previewSeq.current;
    debounce.current = setTimeout(async () => {
      previewed.current = true;
      const res = await runLocalRules(previewIn, rules, undefined, previewOptions);
      if (seq !== previewSeq.current) return;
      setPreviewOut(res.text);
      setPreviewNote(
        res.timedOut
          ? t("dictation.localRules.previewTimedOut")
          : res.error
            ? t("dictation.localRules.previewError", { error: res.error })
            : "",
      );
    }, delay);
    return () => {
      if (debounce.current) clearTimeout(debounce.current);
    };
  }, [showPreview, previewIn, rules, previewOptions, t]);

  const updateRule = (id: string, partial: Partial<LocalRule>) => {
    onChangeRules("dictation.localRules.action.save", (current) =>
      current.map((r) => (r.id === id ? { ...r, ...partial } : r)),
    );
  };
  // 正则规则统一排在查找替换规则之前；上移/下移只在正则规则内部重排。
  const moveRule = (index: number, dir: -1 | 1) => {
    const target = index + dir;
    if (target < 0 || target >= regexRules.length) return;
    onChangeRules("dictation.localRules.action.reorder", (current) => {
      const regex = current.filter((rule) => rule.mode !== "find");
      const find = current.filter((rule) => rule.mode === "find");
      if (target >= regex.length || index >= regex.length) return current;
      const next = regex.slice();
      [next[index], next[target]] = [next[target], next[index]];
      return [...next, ...find];
    });
  };
  const deleteRule = (id: string) => {
    onChangeRules("dictation.localRules.action.delete", (current) => current.filter((r) => r.id !== id));
    if (editingId === id) setEditingId(null);
  };
  const addRule = () => {
    const rule = newRule(t("dictation.localRules.newRuleName"));
    onChangeRules("dictation.localRules.action.add", (current) => [
      ...current.filter((item) => item.mode !== "find"),
      rule,
      ...current.filter((item) => item.mode === "find"),
    ]);
    setEditingId(rule.id);
  };
  const addFindRule = () => {
    const rule = newFindRule();
    onChangeRules("dictation.localRules.action.add", (current) => [...current, rule]);
  };
  const toggleFlag = (rule: LocalRule, flag: string, on: boolean) => {
    const set = new Set(rule.flags.split(""));
    if (on) set.add(flag);
    else set.delete(flag);
    updateRule(rule.id, { flags: FLAG_KEYS.filter((f) => set.has(f)).join("") });
  };

  return (
    <>
      <Group
        title={findRules.length > 0
          ? t("dictation.localRules.findGroupTitleCount", { count: findRules.length })
          : t("dictation.localRules.findGroupTitle")}
        description={t("dictation.localRules.findGroupDesc")}
        right={findGroupRight}
      >
        {findRules.length > 10 && (
          <div className="py-2">
            <Input
              size="sm"
              value={findSearch}
              placeholder={t("dictation.localRules.searchFindPlaceholder", { count: findRules.length })}
              onChange={(e) => {
                setFindSearch(e.target.value);
                setFindVisibleLimit(50);
              }}
            />
          </div>
        )}
        {visibleFindRules.map((rule) => {
          const expanded = expandedFindId === rule.id;
          const aliasCount = (rule.aliases ?? []).filter((a) => a.trim()).length;
          const blacklistCount = (rule.blacklist ?? []).filter((b) => b.trim()).length;
          const listSep = locale === "en" ? ", " : "、";
          return (
            <div key={rule.id} className="flex flex-col gap-1.5 py-1">
              <div className="flex min-h-[var(--row-h)] items-center gap-2">
                <Checkbox
                  checked={rule.enabled}
                  onChange={(e) => updateRule(rule.id, { enabled: e.target.checked })}
                  title={rule.enabled ? t("dictation.common.enabled") : t("dictation.common.disabled")}
                />
                <DraftRuleInput
                  value={rule.find ?? ""}
                  placeholder={t("dictation.localRules.findInputPlaceholder")}
                  spellCheck={false}
                  onCommit={(find) => updateRule(rule.id, { find })}
                  size="sm" className="flex-1"
                />
                <span className="shrink-0 text-[var(--color-fg-faint)]">→</span>
                <DraftRuleInput
                  value={rule.replacement}
                  placeholder={findReplacePlaceholder ?? t("dictation.localRules.replaceInputPlaceholder")}
                  spellCheck={false}
                  onCommit={(replacement) => updateRule(rule.id, { replacement })}
                  size="sm" className="flex-1"
                />
                <label
                  title={t("dictation.localRules.ignoreCaseTitle")}
                  className="flex shrink-0 items-center gap-1 text-[11px] text-[var(--color-fg-subtle)]"
                >
                  <Checkbox
                    size="sm"
                    checked={rule.flags?.includes("i") ?? false}
                    onChange={(e) => updateRule(rule.id, { flags: e.target.checked ? "gi" : "g" })}
                  />
                  Aa
                </label>
                <IconButton
                  size="sm"
                  className={cn(
                    "shrink-0",
                    (expanded || aliasCount > 0 || blacklistCount > 0) && "text-[var(--color-accent-text)]",
                  )}
                  label={
                    aliasCount > 0 || blacklistCount > 0
                      ? t("dictation.localRules.aliasBlacklistSummary", { aliases: aliasCount, blacklist: blacklistCount })
                      : t("dictation.localRules.aliasBlacklistSetup")
                  }
                  onClick={() => setExpandedFindId(expanded ? null : rule.id)}
                >
                  <SlidersHorizontal className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                </IconButton>
                <IconButton
                  size="sm"
                  variant="dangerText"
                  className="shrink-0"
                  label={t("dictation.localRules.deleteFindAria")}
                  onClick={() => deleteRule(rule.id)}
                >
                  <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                </IconButton>
              </div>
              {!expanded && (aliasCount > 0 || blacklistCount > 0) && (
                <div className="flex flex-wrap items-center gap-2 pl-7 text-[11px] text-[var(--color-fg-subtle)]">
                  {aliasCount > 0 && <span>{t("dictation.localRules.aliasesPrefix", { items: (rule.aliases ?? []).join(listSep) })}</span>}
                  {blacklistCount > 0 && <span>{t("dictation.localRules.blacklistPrefix", { items: (rule.blacklist ?? []).join(listSep) })}</span>}
                </div>
              )}
              {expanded && (
                <div className="grid grid-cols-1 gap-2 pb-1.5 pl-7 sm:grid-cols-2">
                  <DraftRuleInput
                    size="sm"
                    spellCheck={false}
                    value={(rule.aliases ?? []).join(", ")}
                    placeholder={t("dictation.localRules.aliasesPlaceholder")}
                    onCommit={(raw) => {
                      const aliases = splitRuleTerms(raw);
                      updateRule(rule.id, { aliases: aliases.length > 0 ? aliases : undefined });
                    }}
                  />
                  <DraftRuleInput
                    size="sm"
                    spellCheck={false}
                    value={(rule.blacklist ?? []).join(", ")}
                    placeholder={t("dictation.localRules.blacklistPlaceholder")}
                    onCommit={(raw) => {
                      const blacklist = splitRuleTerms(raw);
                      updateRule(rule.id, { blacklist: blacklist.length > 0 ? blacklist : undefined });
                    }}
                  />
                </div>
              )}
            </div>
          );
        })}
        {filteredFindRules.length > findVisibleLimit && (
          <div className="flex items-center gap-2 py-1.5 text-xs text-[var(--color-fg-subtle)]">
            <Button size="sm" onClick={() => setFindVisibleLimit((n) => n + 50)}>
              {t("dictation.localRules.showMore", { remaining: filteredFindRules.length - findVisibleLimit })}
            </Button>
            <span>{t("dictation.localRules.bulkHint")}</span>
          </div>
        )}
        <div className="flex flex-wrap items-center gap-2 py-2.5">
          <Button size="sm" onClick={addFindRule}>
            <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
            {t("dictation.localRules.addFind")}
          </Button>
          <Button size="sm" onClick={() => openBulkEditor("find")}>
            <FileText className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
            {t("dictation.localRules.bulkEdit")}
          </Button>
        </div>
      </Group>

      <Group title={t("dictation.localRules.regexGroupTitle")}>
        {regexRules.map((rule, i) => {
          const err = validateRule(rule.pattern, rule.flags);
          const open = editingId === rule.id;
          const displayName = displayLocalRuleName(rule, locale);
          const displayNote = displayLocalRuleNote(rule, locale);
          return (
            <div key={rule.id}>
              <div className="flex min-h-[var(--row-h)] items-center gap-2.5">
                <Checkbox
                  checked={rule.enabled}
                  onChange={(e) => updateRule(rule.id, { enabled: e.target.checked })}
                  title={rule.enabled ? t("dictation.common.enabled") : t("dictation.common.disabled")}
                />
                <Tooltip content={displayNote}><button
                  type="button"
                  onClick={() => setEditingId(open ? null : rule.id)}
                  aria-expanded={open}
                  className={cn(
                    "flex min-w-0 flex-1 items-center gap-2 text-left text-[13px]",
                    rule.enabled ? "text-[var(--color-fg)]" : "text-[var(--color-fg-subtle)]",
                  )}
                >
                  <span className="truncate">{displayName || t("dictation.localRules.unnamed")}</span>
                  {rule.builtin && (
                    <span className="shrink-0 rounded-[var(--radius-sm)] bg-[var(--color-surface-strong)] px-1.5 py-0.5 text-[10px] text-[var(--color-fg-subtle)]">
                      {t("dictation.localRules.builtinBadge")}
                    </span>
                  )}
                  {err && (
                    <span className="shrink-0 text-[11px] text-[var(--color-err)]" title={err}>
                      {t("dictation.localRules.regexErrorBadge")}
                    </span>
                  )}
                </button></Tooltip>
                <span
                  aria-hidden
                  className={cn(
                    "shrink-0 text-[var(--color-fg-faint)] transition-transform",
                    open && "rotate-90",
                  )}
                >
                  ›
                </span>
              </div>

              {open && (
                <div className="flex flex-col gap-2 pr-3.5 pb-3.5 pl-[42px]">
                  <DraftRuleInput
                    value={displayName}
                    placeholder={t("dictation.localRules.ruleNamePlaceholder")}
                    onCommit={(name) => updateRule(rule.id, { name })}
                    size="sm"
                  />
                  <div className="flex items-center gap-2">
                    <DraftRuleInput
                      value={rule.pattern}
                      placeholder={t("dictation.localRules.patternPlaceholder")}
                      spellCheck={false}
                      onCommit={(pattern) => updateRule(rule.id, { pattern })}
                      size="sm"
                      className={cn("flex-1 font-mono", err && "border-[var(--color-err)]")}
                    />
                    <span className="shrink-0 text-xs text-[var(--color-fg-subtle)]">{t("dictation.localRules.replaceWith")}</span>
                    <DraftRuleInput
                      value={rule.replacement}
                      placeholder={t("dictation.localRules.emptyDeletes")}
                      spellCheck={false}
                      onCommit={(replacement) => updateRule(rule.id, { replacement })}
                      size="sm" className="flex-1 font-mono"
                    />
                  </div>
                  {err && <p className="text-[11px] text-[var(--color-err)]">{t("dictation.localRules.regexErrorDetail", { error: err })}</p>}
                  <DraftRuleInput
                    value={(rule.blacklist ?? []).join(", ")}
                    placeholder={t("dictation.localRules.regexBlacklistPlaceholder")}
                    spellCheck={false}
                    onCommit={(raw) => {
                      const blacklist = splitRuleTerms(raw);
                      updateRule(rule.id, { blacklist: blacklist.length > 0 ? blacklist : undefined });
                    }}
                    size="sm"
                  />
                  <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5">
                    {flagOptions.map((opt) => (
                      <CheckField
                        key={opt.flag}
                        checked={rule.flags.includes(opt.flag)}
                        onChange={(v) => toggleFlag(rule, opt.flag, v)}
                        className="text-xs text-[var(--color-fg-muted)]"
                      >
                        {opt.label}
                      </CheckField>
                    ))}
                    <div className="ml-auto flex items-center gap-1">
                      <Button
                        size="sm"
                        className="w-[var(--control-h-sm)] px-0"
                        title={t("dictation.common.moveUp")}
                        disabled={i === 0}
                        onClick={() => moveRule(i, -1)}
                      >
                        ↑
                      </Button>
                      <Button
                        size="sm"
                        className="w-[var(--control-h-sm)] px-0"
                        title={t("dictation.common.moveDown")}
                        disabled={i === regexRules.length - 1}
                        onClick={() => moveRule(i, 1)}
                      >
                        ↓
                      </Button>
                      <IconButton
                        size="sm"
                        variant="dangerText"
                        label={rule.builtin ? t("dictation.localRules.builtinNoDelete") : t("dictation.localRules.deleteRegexAria")}
                        disabled={rule.builtin}
                        onClick={() => deleteRule(rule.id)}
                      >
                        <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                      </IconButton>
                    </div>
                  </div>
                </div>
              )}
            </div>
          );
        })}
        <div className="flex flex-wrap items-center gap-2 py-2.5">
          <Button size="sm" onClick={addRule}>
            <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
            {t("dictation.localRules.addRegex")}
          </Button>
          <Button size="sm" onClick={() => openBulkEditor("regex")}>
            <FileText className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
            {t("dictation.localRules.bulkEditRegex")}
          </Button>
          {onResetDefaults && (
            <>
              <Button size="sm" variant="danger" onClick={onResetDefaults}>
                {t("dictation.localRules.resetDefaults")}
              </Button>
              <span className="text-xs text-[var(--color-fg-subtle)]">{t("dictation.localRules.resetDefaultsHint")}</span>
            </>
          )}
        </div>
      </Group>

      {showPreview && (
        <Group title={t("dictation.localRules.previewGroupTitle")}>
          <div className="flex flex-col gap-2 p-3.5">
            <label htmlFor="local-rules-preview-input" className="text-xs text-[var(--color-fg-subtle)]">{t("dictation.localRules.previewInput")}</label>
            <Textarea
              id="local-rules-preview-input"
              rows={3}
              spellCheck={false}
              value={previewIn}
              onChange={(e) => setPreviewIn(e.target.value)}
            />
          </div>
          <div className="flex flex-col gap-2 p-3.5">
            <label htmlFor="local-rules-preview-output" className="text-xs text-[var(--color-fg-subtle)]">{t("dictation.localRules.previewOutput")}</label>
            <Textarea
              id="local-rules-preview-output"
              rows={3}
              readOnly
              spellCheck={false}
              value={previewOut}
              className="bg-[var(--color-bg)]"
            />
            {previewNote && <p className="text-[11px] text-[var(--color-err)]">{previewNote}</p>}
          </div>
        </Group>
      )}
      {saveError && <p role="alert" className="text-xs text-[var(--color-err)]">{saveError}</p>}

      <Modal
        open={bulkOpen}
        onClose={() => setBulkOpen(false)}
        title={t("dictation.localRules.bulkModalTitle")}
        className="max-w-2xl"
        footer={
          <>
            <span className="mr-auto text-xs text-[var(--color-fg-subtle)]">
              {bulkTab === "find"
                ? t("dictation.localRules.bulkValidFind", { count: bulkFindCount })
                : t("dictation.localRules.bulkValidRegex", { count: bulkRegexCount })}
            </span>
            <Button size="sm" onClick={() => setBulkOpen(false)}>{t("dictation.common.cancel")}</Button>
            <Button size="sm" variant="primary" onClick={applyBulkEdit}>{t("dictation.localRules.applySave")}</Button>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <Tabs
            variant="view"
            ariaLabel={t("dictation.localRules.bulkTabsAria")}
            tabs={[
              { key: "find", label: t("dictation.localRules.bulkTabFind") },
              { key: "regex", label: t("dictation.localRules.bulkTabRegex") },
            ]}
            active={bulkTab}
            onChange={(key) => {
              setBulkTab(key as "find" | "regex");
              setBulkError("");
            }}
          />
          {bulkTab === "find" ? (
            <>
              <p className="text-xs leading-relaxed text-[var(--color-fg-subtle)]">
                {t("dictation.localRules.bulkFindDescPrefix")}
                <code>{t("dictation.localRules.bulkFindDescFormat")}</code>
                {t("dictation.localRules.bulkFindDescMid1")}
                <code>#</code>
                {t("dictation.localRules.bulkFindDescMid2")}
                <code>[Aa] </code>
                {t("dictation.localRules.bulkFindDescSuffix")}
              </p>
              <Textarea
                rows={14}
                spellCheck={false}
                className="font-mono text-xs"
                placeholder={t("dictation.localRules.bulkFindPlaceholder")}
                value={bulkFindText}
                onChange={(e) => setBulkFindText(e.target.value)}
              />
            </>
          ) : (
            <>
              <p className="text-xs leading-relaxed text-[var(--color-fg-subtle)]">
                {t("dictation.localRules.bulkFindDescPrefix")}
                <code>{t("dictation.localRules.bulkRegexDescFormat")}</code>
                {t("dictation.localRules.bulkFindDescMid1")}
                <code>#</code>
                {t("dictation.localRules.bulkRegexDescSuffix")}
              </p>
              <Textarea
                rows={14}
                spellCheck={false}
                className="font-mono text-xs"
                placeholder={t("dictation.localRules.bulkRegexPlaceholder")}
                value={bulkRegexText}
                onChange={(e) => setBulkRegexText(e.target.value)}
              />
            </>
          )}
          {bulkError && <p role="alert" className="text-xs text-[var(--color-err)]">{bulkError}</p>}
        </div>
      </Modal>
    </>
  );
}

export function LocalRulesPanel({ embedded = false }: { embedded?: boolean } = {}) {
  const t = useT();
  const prefs = useDictPrefs((s) => s.prefs);
  const patch = useDictPrefs((s) => s.patch);
  const resetLocalRules = useDictPrefs((s) => s.resetLocalRules);
  const [saveError, setSaveError] = useState("");

  // 保存失败必须说出来：后端 validate_rules 会拒绝不完整正则，基于写入时最新状态计算避免覆盖。
  const saveRules = (
    actionKey: MessageKey,
    updater: (current: LocalRule[]) => LocalRule[],
  ) => {
    setSaveError("");
    void patch((current) => ({ localRules: updater(current.localRules) })).catch((error) =>
      setSaveError(t("dictation.localRules.actionFailed", { action: t(actionKey), error: String(error) })),
    );
  };

  const content = (
    <LocalRulesEditor
      rules={prefs.localRules}
      onChangeRules={saveRules}
      saveError={saveError}
      onResetDefaults={resetLocalRules}
    />
  );

  if (embedded) {
    return <div className="flex flex-col gap-6">{content}</div>;
  }

  return (
    <InspectorBody
      className={cn(
        "transition-opacity",
        !prefs.localRulesEnabled && "pointer-events-none opacity-40",
      )}
    >
      {content}
    </InspectorBody>
  );
}

/** 语音输入与录音转写共用的本地规则管理弹窗，直接复用 LocalRulesPanel。 */
export function LocalRulesModal({
  open,
  onClose,
  title,
  showToggle = false,
}: {
  open: boolean;
  onClose: () => void;
  title?: string;
  showToggle?: boolean;
}) {
  const t = useT();
  const resolvedTitle = title ?? t("dictation.localRules.title");
  const enabled = useDictPrefs((s) => s.prefs.localRulesEnabled);
  const patch = useDictPrefs((s) => s.patch);

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={resolvedTitle}
      className="h-[78vh] max-h-[680px] max-w-2xl"
      footer={
        <>
          {showToggle && (
            <label className="mr-auto flex cursor-pointer items-center gap-2 text-xs text-[var(--color-fg-muted)]">
              <Switch
                checked={enabled}
                onChange={(value) => void patch({ localRulesEnabled: value })}
                label={t("dictation.localRules.enableLabel", { title: resolvedTitle })}
              />
              <span>{enabled ? t("dictation.common.stateOn") : t("dictation.common.stateOff")}</span>
            </label>
          )}
          <Button size="sm" variant="primary" onClick={onClose}>
            {t("dictation.common.done")}
          </Button>
        </>
      }
    >
      <div className={cn("transition-opacity", showToggle && !enabled && "pointer-events-none opacity-45")}>
        <LocalRulesPanel embedded />
      </div>
    </Modal>
  );
}
