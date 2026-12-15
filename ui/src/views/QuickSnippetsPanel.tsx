import { useEffect, useMemo, useRef, useState } from "react";
import { useI18n, useT } from "@/i18n";
import { Pencil, Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Input, Textarea } from "@/components/ui/Input";
import { Group, Row } from "@/components/ui/Group";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Modal } from "@/components/ui/Modal";
import { Pill } from "@/components/ui/Pill";
import { Switch } from "@/components/ui/Switch";
import { Tooltip } from "@/components/ui/Tooltip";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { CMD, cmd } from "@/lib/tauri";
import {
  MAX_QUICK_SNIPPETS,
  useDictPrefs,
  type QuickSnippet,
} from "@/store/useDictPrefs";

interface SnippetMatchResult {
  matched: boolean;
  snippetId: string | null;
  trigger: string | null;
  matchKind: "exact" | "homophone" | "shortcutCode" | null;
  output: string;
}

function splitAliases(raw: string, primaryTrigger: string): string[] {
  return Array.from(new Set(
    raw
      .split(/[,，、;\n]+/)
      .map((item) => item.trim().slice(0, 64))
      .filter((item) => Boolean(item) && item !== primaryTrigger),
  )).slice(0, 20);
}

function normalizeShortcutCodeInput(raw: string): string {
  return raw.replace(/[^a-zA-Z]/g, "").toLowerCase().slice(0, 24);
}

export function QuickSnippetsPanel({ embedded = false }: { embedded?: boolean } = {}) {
  const { t, locale } = useI18n();
  const prefs = useDictPrefs((s) => s.prefs);
  const patch = useDictPrefs((s) => s.patch);
  const snippets = prefs.snippets;

  const dynamicVariables = useMemo<Array<{ token: string; label: string; hint: string }>>(() => [
    { token: "{{date}}", label: t("dictation.snippets.var.date"), hint: t("dictation.snippets.var.dateHint") },
    { token: "{{time}}", label: t("dictation.snippets.var.time"), hint: t("dictation.snippets.var.timeHint") },
    { token: "{{datetime}}", label: t("dictation.snippets.var.datetime"), hint: t("dictation.snippets.var.datetimeHint") },
    { token: "{{weekday}}", label: t("dictation.snippets.var.weekday"), hint: t("dictation.snippets.var.weekdayHint") },
    { token: "{{clipboard}}", label: t("dictation.snippets.var.clipboard"), hint: t("dictation.snippets.var.clipboardHint") },
  ], [t]);

  const summarizeContent = (content: string): string => {
    const lines = content
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter(Boolean);
    if (lines.length === 0) return t("dictation.snippets.emptyContent");
    const first = lines[0];
    return lines.length > 1 ? t("dictation.snippets.moreLines", { first, count: lines.length - 1 }) : first;
  };

  const matchKindLabel = (kind: SnippetMatchResult["matchKind"]): string => {
    if (kind === "exact") return t("dictation.snippets.matchExact");
    if (kind === "homophone") return t("dictation.snippets.matchHomophone");
    if (kind === "shortcutCode") return t("dictation.snippets.matchShortcutCode");
    return "";
  };

  const [search, setSearch] = useState("");
  const [saveError, setSaveError] = useState("");

  // 新建/编辑弹窗状态
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [draftTrigger, setDraftTrigger] = useState("");
  const [draftAliases, setDraftAliases] = useState("");
  const [draftCode, setDraftCode] = useState("");
  const codeComposingRef = useRef(false);
  const [draftContent, setDraftContent] = useState("");
  const [editorError, setEditorError] = useState("");
  const [editorSaving, setEditorSaving] = useState(false);
  const contentRef = useRef<HTMLTextAreaElement>(null);

  // 实时试跑预览
  const [testInput, setTestInput] = useState("");
  const [testResult, setTestResult] = useState<SnippetMatchResult | null>(null);
  const [testError, setTestError] = useState("");
  const testTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const testSeqRef = useRef(0);

  const filteredSnippets = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return snippets;
    return snippets.filter((item) =>
      item.trigger.toLowerCase().includes(q)
      || item.shortcutCode.toLowerCase().includes(q)
      || item.content.toLowerCase().includes(q)
      || item.aliases.some((alias) => alias.toLowerCase().includes(q)),
    );
  }, [snippets, search]);

  useEffect(() => {
    if (testTimer.current) clearTimeout(testTimer.current);
    const trimmed = testInput.trim();
    if (!trimmed) {
      testSeqRef.current += 1;
      setTestResult(null);
      setTestError("");
      return;
    }
    const seq = ++testSeqRef.current;
    testTimer.current = setTimeout(() => {
      void cmd<SnippetMatchResult>(CMD.testQuickSnippetMatch, {
        input: trimmed,
        snippets,
        homophoneEnabled: prefs.snippetsHomophoneMatch,
      })
        .then((res) => {
          if (seq !== testSeqRef.current) return;
          setTestResult(res);
          setTestError("");
        })
        .catch((error) => {
          if (seq !== testSeqRef.current) return;
          setTestResult(null);
          setTestError(t("dictation.snippets.testFailed", { error: String(error) }));
        });
    }, 150);
    return () => {
      if (testTimer.current) clearTimeout(testTimer.current);
    };
  }, [testInput, snippets, prefs.snippetsHomophoneMatch, t]);

  const commitSnippets = (updater: (current: QuickSnippet[]) => QuickSnippet[]) => {
    setSaveError("");
    void patch((current) => ({ snippets: updater(current.snippets) }))
      .catch((error) => setSaveError(t("dictation.common.saveFailed", { error: String(error) })));
  };

  const openCreate = () => {
    if (snippets.length >= MAX_QUICK_SNIPPETS) {
      setSaveError(t("dictation.snippets.maxLimit", { max: MAX_QUICK_SNIPPETS }));
      return;
    }
    setEditingId(null);
    setDraftTrigger("");
    setDraftAliases("");
    setDraftCode("");
    setDraftContent("");
    setEditorError("");
    setEditorOpen(true);
  };

  const openEdit = (item: QuickSnippet) => {
    setEditingId(item.id);
    setDraftTrigger(item.trigger);
    setDraftAliases(item.aliases.join(locale === "en" ? ", " : "、"));
    setDraftCode(item.shortcutCode);
    setDraftContent(item.content);
    setEditorError("");
    setEditorOpen(true);
  };

  const insertVariable = (token: string) => {
    const el = contentRef.current;
    if (!el) {
      setDraftContent((prev) => prev + token);
      return;
    }
    const start = el.selectionStart ?? draftContent.length;
    const end = el.selectionEnd ?? start;
    const next = draftContent.slice(0, start) + token + draftContent.slice(end);
    setDraftContent(next);
    requestAnimationFrame(() => {
      el.focus();
      const cursor = start + token.length;
      el.setSelectionRange(cursor, cursor);
    });
  };

  const saveDraft = async () => {
    const trigger = draftTrigger.trim().slice(0, 64);
    const shortcutCode = isMacOS ? "" : normalizeShortcutCodeInput(draftCode);
    const content = draftContent;
    if (!trigger && !shortcutCode) {
      setEditorError(
        isMacOS ? t("dictation.snippets.errTriggerRequiredMac") : t("dictation.snippets.errTriggerRequiredWin"),
      );
      return;
    }
    if (!content.trim()) {
      setEditorError(t("dictation.snippets.errContentRequired"));
      return;
    }
    if (content.length > 20_000) {
      setEditorError(t("dictation.snippets.errContentTooLong"));
      return;
    }
    const aliases = splitAliases(draftAliases, trigger);
    const existing = editingId ? snippets.find((item) => item.id === editingId) : undefined;
    const nextEntry: QuickSnippet = {
      id: editingId ?? crypto.randomUUID(),
      enabled: existing ? existing.enabled : true,
      trigger,
      aliases,
      shortcutCode: isMacOS ? (existing?.shortcutCode ?? "") : shortcutCode,
      content,
    };
    setEditorError("");
    setEditorSaving(true);
    try {
      await patch((current) => ({
        snippets: editingId
          ? current.snippets.map((item) => (item.id === editingId ? nextEntry : item))
          : [nextEntry, ...current.snippets],
      }));
      setEditorOpen(false);
    } catch (error) {
      setEditorError(t("dictation.common.saveFailed", { error: String(error) }));
    } finally {
      setEditorSaving(false);
    }
  };

  const toggleItem = (id: string, enabled: boolean) => {
    commitSnippets((current) =>
      current.map((item) => (item.id === id ? { ...item, enabled } : item)),
    );
  };

  const removeItem = (id: string) => {
    commitSnippets((current) => current.filter((item) => item.id !== id));
  };

  const content = (
    <>
      {saveError && (
        <p role="alert" className="-mt-2 text-xs text-[var(--color-err)]">
          {saveError}
        </p>
      )}

      <Group>
        <Row
          label={t("dictation.snippets.homophoneLabel")}
          hint={t("dictation.snippets.homophoneHint")}
        >
          <Switch
            checked={prefs.snippetsHomophoneMatch}
            onChange={(value) => {
              setSaveError("");
              void patch({ snippetsHomophoneMatch: value })
                .catch((error) => setSaveError(t("dictation.common.saveFailed", { error: String(error) })));
            }}
            label={t("dictation.snippets.homophoneLabel")}
          />
        </Row>
      </Group>

      <Group
        title={snippets.length > 0
          ? t("dictation.snippets.listTitleCount", { count: snippets.length })
          : t("dictation.snippets.listTitle")}
        right={
          <div className="flex items-center gap-2">
            {snippets.length > 0 && (
              <Input
                size="sm"
                className="w-40"
                placeholder={t("dictation.snippets.searchPlaceholder")}
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                aria-label={t("dictation.snippets.searchAria")}
              />
            )}
            <Button size="sm" variant="primary" onClick={openCreate}>
              <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              {t("dictation.snippets.newSnippet")}
            </Button>
          </div>
        }
      >
        {snippets.length === 0 ? (
          <div className="flex flex-col items-start gap-2 px-1 py-4 text-[13px] text-[var(--color-fg-subtle)]">
            <p>{t("dictation.snippets.emptyHint")}</p>
          </div>
        ) : filteredSnippets.length === 0 ? (
          <div className="px-1 py-4 text-[13px] text-[var(--color-fg-subtle)]">
            {t("dictation.snippets.noMatch")}
          </div>
        ) : (
          <div className="flex flex-col">
            {filteredSnippets.map((item) => (
              <div
                key={item.id}
                className={cn(
                  "group flex items-center gap-3 rounded-[var(--radius-sm)] px-2 py-2.5 transition-colors hover:bg-[var(--color-row-hover)]",
                  !item.enabled && "opacity-55",
                )}
              >
                <Switch
                  checked={item.enabled}
                  onChange={(value) => toggleItem(item.id, value)}
                  label={t("dictation.snippets.enableItemAria", { name: item.trigger || item.shortcutCode })}
                />
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="truncate text-[13.5px] font-medium text-[var(--color-fg)]">
                      {item.trigger || t("dictation.snippets.codeOnly")}
                    </span>
                    {item.shortcutCode && (
                      <Tooltip content={isMacOS ? t("dictation.snippets.codeTooltipMac") : t("dictation.snippets.codeTooltipWin")}>
                        <Pill className="font-mono text-[11px] text-[var(--color-accent-text)]">
                          {item.shortcutCode}
                        </Pill>
                      </Tooltip>
                    )}
                    {item.aliases.slice(0, 3).map((alias) => (
                      <Pill key={alias} className="text-[11px]">
                        {alias}
                      </Pill>
                    ))}
                    {item.aliases.length > 3 && (
                      <span className="text-[11px] text-[var(--color-fg-faint)]">
                        +{item.aliases.length - 3}
                      </span>
                    )}
                  </div>
                  <p className="mt-0.5 truncate text-xs text-[var(--color-fg-subtle)]">
                    {summarizeContent(item.content)}
                  </p>
                </div>
                <div className="flex flex-none items-center gap-1">
                  <Tooltip content={t("dictation.common.edit")}>
                    <IconButton
                      size="sm"
                      label={t("dictation.snippets.editItemAria", { name: item.trigger || item.shortcutCode })}
                      title=""
                      onClick={() => openEdit(item)}
                    >
                      <Pencil className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                    </IconButton>
                  </Tooltip>
                  <Tooltip content={t("dictation.common.delete")}>
                    <IconButton
                      size="sm"
                      variant="dangerText"
                      label={t("dictation.snippets.deleteItemAria", { name: item.trigger || item.shortcutCode })}
                      title=""
                      onClick={() => removeItem(item.id)}
                    >
                      <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                    </IconButton>
                  </Tooltip>
                </div>
              </div>
            ))}
          </div>
        )}
      </Group>

      {snippets.length > 0 && (
        <Group title={t("dictation.snippets.testTitle")}>
          <div className="flex flex-col gap-2 px-1 py-1">
            <Input
              size="sm"
              placeholder={t("dictation.snippets.testPlaceholder")}
              value={testInput}
              onChange={(e) => setTestInput(e.target.value)}
              aria-label={t("dictation.snippets.testAria")}
            />
            {testError && <p role="alert" className="text-xs text-[var(--color-err)]">{testError}</p>}
            {testResult && (
              <div
                className={cn(
                  "text-xs",
                  embedded
                    ? "border-t border-[var(--color-line)] pt-2"
                    : "rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-2",
                )}
              >
                <div className="flex items-center gap-2 text-[var(--color-fg-subtle)]">
                  <span className={testResult.matched ? "font-medium text-[var(--color-ok)]" : ""}>
                    {testResult.matched
                      ? t("dictation.snippets.testMatched", {
                          kind: matchKindLabel(testResult.matchKind),
                          trigger: testResult.trigger || testInput.trim(),
                        })
                      : t("dictation.snippets.testUnmatched")}
                  </span>
                </div>
                {testResult.matched && (
                  <pre className="mt-1.5 max-h-36 overflow-auto whitespace-pre-wrap break-words font-sans text-[13px] leading-relaxed text-[var(--color-fg)] select-text">
                    {testResult.output}
                  </pre>
                )}
              </div>
            )}
          </div>
        </Group>
      )}

      <Modal
        open={editorOpen}
        onClose={editorSaving ? undefined : () => setEditorOpen(false)}
        title={editingId ? t("dictation.snippets.modalEditTitle") : t("dictation.snippets.modalCreateTitle")}
        className="max-w-lg"
        footer={
          <>
            <Button size="sm" variant="ghost" disabled={editorSaving} onClick={() => setEditorOpen(false)}>
              {t("dictation.common.cancel")}
            </Button>
            <Button size="sm" variant="primary" disabled={editorSaving} onClick={() => void saveDraft()}>
              {t("dictation.common.save")}
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-4">
          <label className="flex flex-col gap-1.5">
            <span className="text-xs font-medium text-[var(--color-fg-muted)]">
              {t("dictation.snippets.triggerLabel")}
            </span>
            <Input
              autoFocus
              placeholder={t("dictation.snippets.triggerPlaceholder")}
              value={draftTrigger}
              onChange={(e) => {
                setDraftTrigger(e.target.value);
                setEditorError("");
              }}
            />
          </label>

          <div className={cn("grid grid-cols-1 gap-3", !isMacOS && "sm:grid-cols-2")}>
            <label className="flex flex-col gap-1.5">
              <Tooltip content={t("dictation.snippets.aliasesTooltip")}>
                <span tabIndex={0} className="ui-help-label w-fit text-xs font-medium text-[var(--color-fg-muted)]">
                  {t("dictation.snippets.aliasesLabel")}
                </span>
              </Tooltip>
              <Input
                placeholder={t("dictation.snippets.aliasesPlaceholder")}
                value={draftAliases}
                onChange={(e) => setDraftAliases(e.target.value)}
              />
            </label>

            {!isMacOS && (
              <label className="flex flex-col gap-1.5">
                <Tooltip content={t("dictation.snippets.codeTooltip")}>
                  <span tabIndex={0} className="ui-help-label w-fit text-xs font-medium text-[var(--color-fg-muted)]">
                    {t("dictation.snippets.codeLabel")}
                  </span>
                </Tooltip>
                <Input
                  placeholder={t("dictation.snippets.codePlaceholder")}
                  value={draftCode}
                  onCompositionStart={() => {
                    codeComposingRef.current = true;
                  }}
                  onCompositionEnd={(e) => {
                    codeComposingRef.current = false;
                    setDraftCode(normalizeShortcutCodeInput(e.currentTarget.value));
                  }}
                  onChange={(e) => {
                    setDraftCode(
                      codeComposingRef.current
                        ? e.target.value
                        : normalizeShortcutCodeInput(e.target.value),
                    );
                  }}
                />
              </label>
            )}
          </div>

          <div className="flex flex-col gap-1.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <Tooltip content={t("dictation.snippets.contentTooltip")}>
                <span tabIndex={0} className="ui-help-label text-xs font-medium text-[var(--color-fg-muted)]">
                  {t("dictation.snippets.contentLabel")}
                </span>
              </Tooltip>
              <div className="flex flex-wrap items-center gap-1">
                {dynamicVariables.map((item) => (
                  <Tooltip key={item.token} content={t("dictation.snippets.insertVarTooltip", { hint: item.hint, token: item.token })}>
                    <Button
                      size="sm"
                      variant="text"
                      type="button"
                      className="px-1.5 text-[11px] text-[var(--color-fg-subtle)]"
                      onClick={() => insertVariable(item.token)}
                    >
                      +{item.label}
                    </Button>
                  </Tooltip>
                ))}
              </div>
            </div>
            <Textarea
              ref={contentRef}
              rows={6}
              placeholder={t("dictation.snippets.contentPlaceholder")}
              value={draftContent}
              onChange={(e) => {
                setDraftContent(e.target.value);
                setEditorError("");
              }}
            />
          </div>

          {editorError && (
            <p role="alert" className="text-xs text-[var(--color-err)]">
              {editorError}
            </p>
          )}
        </div>
      </Modal>
    </>
  );

  if (embedded) {
    return <div className="flex flex-col gap-6">{content}</div>;
  }

  return (
    <InspectorBody
      className={cn(
        "transition-opacity",
        !prefs.snippetsEnabled && "pointer-events-none opacity-40",
      )}
    >
      <div inert={!prefs.snippetsEnabled} className="contents">
        {content}
      </div>
    </InspectorBody>
  );
}

/** 简易模式与弹窗复用入口，保持与 LocalRulesModal 一致的交互。 */
export function QuickSnippetsModal({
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
  const resolvedTitle = title ?? t("dictation.snippets.title");
  const enabled = useDictPrefs((s) => s.prefs.snippetsEnabled);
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
                onChange={(value) => void patch({ snippetsEnabled: value })}
                label={t("dictation.snippets.enableLabel", { title: resolvedTitle })}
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
      <div
        inert={showToggle && !enabled}
        className={cn("transition-opacity", showToggle && !enabled && "pointer-events-none opacity-45")}
      >
        <QuickSnippetsPanel embedded />
      </div>
    </Modal>
  );
}
