import { Tooltip } from "@/components/ui/Tooltip";
import { useEffect, useRef, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Input, Textarea } from "@/components/ui/Input";
import { CheckField } from "@/components/ui/Field";
import { Group } from "@/components/ui/Group";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Checkbox } from "@/components/ui/Checkbox";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { cn } from "@/lib/cn";
import { useDictPrefs, type DictPrefs } from "@/store/useDictPrefs";
import { validateRule, type LocalRule } from "@/features/dictation/localRulesEngine";
import { runLocalRules } from "@/features/dictation/localRules";

const PREVIEW_SAMPLE = "嗯那个，我我想说的是，这个功能其实挺好的额。";

const FLAG_OPTIONS: { flag: string; label: string }[] = [
  { flag: "g", label: "全局" },
  { flag: "i", label: "忽略大小写" },
  { flag: "m", label: "多行" },
];

function newRule(): LocalRule {
  return {
    id: crypto.randomUUID(),
    enabled: true,
    name: "自定义规则",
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

export function LocalRulesPanel({ embedded = false }: { embedded?: boolean } = {}) {
  const prefs = useDictPrefs((s) => s.prefs);
  const patch = useDictPrefs((s) => s.patch);
  const resetLocalRules = useDictPrefs((s) => s.resetLocalRules);
  const rules = prefs.localRules;
  const regexRules = rules.filter((r) => r.mode !== "find");
  const findRules = rules.filter((r) => r.mode === "find");

  const [editingId, setEditingId] = useState<string | null>(null);
  const [previewIn, setPreviewIn] = useState(PREVIEW_SAMPLE);
  const [previewOut, setPreviewOut] = useState("");
  const [previewNote, setPreviewNote] = useState("");
  const [saveError, setSaveError] = useState("");
  const debounce = useRef<ReturnType<typeof setTimeout> | null>(null);

  // 试运行：在 worker 里跑当前规则，展示处理结果。打开页面时立即跑，之后的修改防抖。
  const previewed = useRef(false);
  const previewSeq = useRef(0);
  useEffect(() => {
    if (debounce.current) clearTimeout(debounce.current);
    const delay = previewed.current ? 250 : 0;
    const seq = ++previewSeq.current;
    debounce.current = setTimeout(async () => {
      previewed.current = true;
      const res = await runLocalRules(previewIn, rules);
      if (seq !== previewSeq.current) return;
      setPreviewOut(res.text);
      setPreviewNote(
        res.timedOut
          ? "处理超时，已回退原文（检查是否有灾难性回溯的正则）"
          : res.error
            ? `出错：${res.error}`
            : "",
      );
    }, delay);
    return () => {
      if (debounce.current) clearTimeout(debounce.current);
    };
  }, [previewIn, rules]);

  // 保存失败必须说出来。
  //
  // 后端 `validate_rules` 会拒绝写不完整的正则（例如刚敲到 `([`），而这些调用原本是
  // 裸着的浮动 promise：错误被吞掉、store 不更新、受控输入框无声回滚，用户只看到自己
  // 刚打的字消失了。更糟的是下一次成功保存用的是渲染时捕获的旧数组，会把这中间的
  // 改动一并清掉——所以负载也改成基于写入时的最新状态计算。
  const save = (label: string, updater: (current: DictPrefs) => Partial<DictPrefs>) => {
    setSaveError("");
    void patch(updater).catch((error) => setSaveError(`${label}失败：${String(error)}`));
  };
  const saveRules = (
    label: string,
    updater: (current: LocalRule[]) => LocalRule[],
  ) => save(label, (current) => ({ localRules: updater(current.localRules) }));

  const updateRule = (id: string, partial: Partial<LocalRule>) => {
    saveRules("保存规则", (current) =>
      current.map((r) => (r.id === id ? { ...r, ...partial } : r)),
    );
  };
  // 正则规则统一排在查找替换规则之前；上移/下移只在正则规则内部重排。
  const moveRule = (index: number, dir: -1 | 1) => {
    const target = index + dir;
    if (target < 0 || target >= regexRules.length) return;
    saveRules("调整顺序", (current) => {
      const regex = current.filter((rule) => rule.mode !== "find");
      const find = current.filter((rule) => rule.mode === "find");
      if (target >= regex.length || index >= regex.length) return current;
      const next = regex.slice();
      [next[index], next[target]] = [next[target], next[index]];
      return [...next, ...find];
    });
  };
  const deleteRule = (id: string) => {
    saveRules("删除规则", (current) => current.filter((r) => r.id !== id));
    if (editingId === id) setEditingId(null);
  };
  const addRule = () => {
    const rule = newRule();
    saveRules("新增规则", (current) => [
      ...current.filter((item) => item.mode !== "find"),
      rule,
      ...current.filter((item) => item.mode === "find"),
    ]);
    setEditingId(rule.id);
  };
  const addFindRule = () => {
    const rule = newFindRule();
    saveRules("新增规则", (current) => [...current, rule]);
  };
  const toggleFlag = (rule: LocalRule, flag: string, on: boolean) => {
    const set = new Set(rule.flags.split(""));
    if (on) set.add(flag);
    else set.delete(flag);
    updateRule(rule.id, { flags: FLAG_OPTIONS.map((o) => o.flag).filter((f) => set.has(f)).join("") });
  };

  const content = (
    <>
      <Group title="查找替换" description="查找完整单词时，英文紧贴中文或两侧有空格、标点都能匹配。">
        {findRules.map((rule) => (
          <div key={rule.id} className="flex min-h-[var(--row-h)] items-center gap-2">
            <Checkbox
              checked={rule.enabled}
              onChange={(e) => updateRule(rule.id, { enabled: e.target.checked })}
              title={rule.enabled ? "已启用" : "已停用"}
            />
            <Input
              value={rule.find ?? ""}
              placeholder="查找，例如 Cloud Code"
              spellCheck={false}
              onChange={(e) => updateRule(rule.id, { find: e.target.value })}
              size="sm" className="flex-1"
            />
            <span className="shrink-0 text-[var(--color-fg-faint)]">→</span>
            <Input
              value={rule.replacement}
              placeholder="替换为，留空 = 删除"
              spellCheck={false}
              onChange={(e) => updateRule(rule.id, { replacement: e.target.value })}
              size="sm" className="flex-1"
            />
            <label
              title="忽略大小写"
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
              variant="dangerText"
              className="shrink-0"
              label="删除查找替换规则"
              onClick={() => deleteRule(rule.id)}
            >
              <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
            </IconButton>
          </div>
        ))}
        <div className="flex items-center py-2.5">
          <Button size="sm" onClick={addFindRule}>
            <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
            添加查找替换
          </Button>
        </div>
      </Group>

      <Group title="正则规则">
        {regexRules.map((rule, i) => {
          const err = validateRule(rule.pattern, rule.flags);
          const open = editingId === rule.id;
          return (
            <div key={rule.id}>
              <div className="flex min-h-[var(--row-h)] items-center gap-2.5">
                <Checkbox
                  checked={rule.enabled}
                  onChange={(e) => updateRule(rule.id, { enabled: e.target.checked })}
                  title={rule.enabled ? "已启用" : "已停用"}
                />
                <Tooltip content={rule.note}><button
                  type="button"
                  onClick={() => setEditingId(open ? null : rule.id)}
                  aria-expanded={open}
                  className={cn(
                    "flex min-w-0 flex-1 items-center gap-2 text-left text-[13px]",
                    rule.enabled ? "text-[var(--color-fg)]" : "text-[var(--color-fg-subtle)]",
                  )}
                >
                  <span className="truncate">{rule.name || "（未命名规则）"}</span>
                  {rule.builtin && (
                    <span className="shrink-0 rounded-[var(--radius-sm)] bg-[var(--color-surface-strong)] px-1.5 py-0.5 text-[10px] text-[var(--color-fg-subtle)]">
                      内置
                    </span>
                  )}
                  {err && (
                    <span className="shrink-0 text-[11px] text-[var(--color-err)]" title={err}>
                      ● 正则错误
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
                  <Input
                    value={rule.name}
                    placeholder="规则名称"
                    onChange={(e) => updateRule(rule.id, { name: e.target.value })}
                    size="sm"
                  />
                  <div className="flex items-center gap-2">
                    <Input
                      value={rule.pattern}
                      placeholder="正则表达式，例如 (?:嗯|呃)+"
                      spellCheck={false}
                      onChange={(e) => updateRule(rule.id, { pattern: e.target.value })}
                      size="sm"
                      className={cn("flex-1 font-mono", err && "border-[var(--color-err)]")}
                    />
                    <span className="shrink-0 text-xs text-[var(--color-fg-subtle)]">替换为</span>
                    <Input
                      value={rule.replacement}
                      placeholder="留空 = 删除"
                      spellCheck={false}
                      onChange={(e) => updateRule(rule.id, { replacement: e.target.value })}
                      size="sm" className="flex-1 font-mono"
                    />
                  </div>
                  {err && <p className="text-[11px] text-[var(--color-err)]">正则错误：{err}</p>}
                  <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5">
                    {FLAG_OPTIONS.map((opt) => (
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
                        title="上移"
                        disabled={i === 0}
                        onClick={() => moveRule(i, -1)}
                      >
                        ↑
                      </Button>
                      <Button
                        size="sm"
                        className="w-[var(--control-h-sm)] px-0"
                        title="下移"
                        disabled={i === regexRules.length - 1}
                        onClick={() => moveRule(i, 1)}
                      >
                        ↓
                      </Button>
                      <IconButton
                        size="sm"
                        variant="dangerText"
                        label={rule.builtin ? "内置规则不可删除（可停用）" : "删除正则规则"}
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
            添加正则规则
          </Button>
          <Button size="sm" variant="danger" onClick={resetLocalRules}>
            恢复内置默认
          </Button>
          <span className="text-xs text-[var(--color-fg-subtle)]">恢复默认会清除自定义规则。</span>
        </div>
      </Group>

      <Group title="试运行">
        <div className="flex flex-col gap-2 p-3.5">
          <label htmlFor="local-rules-preview-input" className="text-xs text-[var(--color-fg-subtle)]">输入</label>
          <Textarea
            id="local-rules-preview-input"
            rows={3}
            spellCheck={false}
            value={previewIn}
            onChange={(e) => setPreviewIn(e.target.value)}
          />
        </div>
        <div className="flex flex-col gap-2 p-3.5">
          <label htmlFor="local-rules-preview-output" className="text-xs text-[var(--color-fg-subtle)]">输出</label>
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
      {saveError && <p role="alert" className="text-xs text-[var(--color-err)]">{saveError}</p>}
    </>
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
  title = "本地规则",
  showToggle = false,
}: {
  open: boolean;
  onClose: () => void;
  title?: string;
  showToggle?: boolean;
}) {
  const enabled = useDictPrefs((s) => s.prefs.localRulesEnabled);
  const patch = useDictPrefs((s) => s.patch);

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={title}
      className="h-[78vh] max-h-[680px] max-w-2xl"
      footer={
        <>
          {showToggle && (
            <label className="mr-auto flex cursor-pointer items-center gap-2 text-xs text-[var(--color-fg-muted)]">
              <Switch
                checked={enabled}
                onChange={(value) => void patch({ localRulesEnabled: value })}
                label={`启用${title}`}
              />
              <span>{enabled ? "已开启" : "已关闭"}</span>
            </label>
          )}
          <Button size="sm" variant="primary" onClick={onClose}>
            完成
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
