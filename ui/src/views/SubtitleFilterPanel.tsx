import { useEffect, useMemo, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { Download, FileText, Plus, Search, Trash2, Upload } from "lucide-react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Checkbox } from "@/components/ui/Checkbox";
import { Group, Reveal, Row, ROW_CONTROL_W, SubRows } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Input, Select, Textarea } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { Tooltip } from "@/components/ui/Tooltip";
import { useT } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";
import {
  applySubtitleFilterPreview,
  normalizeFilterTermKey,
  parseImportedFilterFile,
  parseSubtitleFilterText,
  serializeSubtitleFilterText,
  useSubtitleFilterStore,
  type SubtitleFilterMaskMode,
} from "@/store/useSubtitleFilterStore";
import { notify, notifyError } from "@/store/useToastStore";

function splitAliasesInput(raw: string): string[] {
  return raw
    .split(/[,，、|]+/)
    .map((item) => item.trim())
    .filter(Boolean);
}

function SubtitleFilterContent({ compact = false }: { compact?: boolean }) {
  const t = useT();
  const config = useSubtitleFilterStore((s) => s.config);
  const load = useSubtitleFilterStore((s) => s.load);
  const patch = useSubtitleFilterStore((s) => s.patch);

  const [newTerm, setNewTerm] = useState("");
  const [newAliases, setNewAliases] = useState("");
  const [newReplacement, setNewReplacement] = useState("");
  const [search, setSearch] = useState("");
  const [bulkOpen, setBulkOpen] = useState(false);
  const [bulkText, setBulkText] = useState("");
  const [previewInput, setPreviewInput] = useState("");
  const [customMaskDraft, setCustomMaskDraft] = useState(config.customMask);

  useEffect(() => {
    void load(true).catch(() => {
      /* 读取失败保留未加载态，后续写入会重新拉取 */
    });
  }, [load]);

  useEffect(() => {
    setCustomMaskDraft(config.customMask);
  }, [config.customMask]);

  const filteredRules = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return config.rules;
    return config.rules.filter((rule) =>
      rule.term.toLowerCase().includes(q)
      || rule.replacement.toLowerCase().includes(q)
      || rule.aliases.some((alias) => alias.toLowerCase().includes(q)),
    );
  }, [config.rules, search]);

  const commitPatch = async (partial: Parameters<typeof patch>[0]): Promise<boolean> => {
    try {
      await patch(partial);
      return true;
    } catch (error) {
      notifyError(t("subtitles.filter.saveFailed", { error: String(error) }));
      return false;
    }
  };

  const handleAddRule = async () => {
    const term = newTerm.trim();
    const termKey = normalizeFilterTermKey(term);
    if (!term || !termKey) return;
    const aliases = splitAliasesInput(newAliases).filter((a) => Boolean(normalizeFilterTermKey(a)));
    const replacement = newReplacement.trim();
    const existingIdx = config.rules.findIndex((r) => normalizeFilterTermKey(r.term) === termKey);
    const nextRules = existingIdx >= 0
      ? config.rules.map((r, idx) =>
          idx === existingIdx
            ? {
                ...r,
                aliases: Array.from(new Set([...r.aliases, ...aliases])),
                replacement: replacement || r.replacement,
                enabled: true,
              }
            : r,
        )
      : [
          {
            id: `sf-${crypto.randomUUID()}`,
            term,
            aliases,
            replacement,
            enabled: true,
          },
          ...config.rules,
        ];
    const ok = await commitPatch({ rules: nextRules });
    if (ok) {
      setNewTerm("");
      setNewAliases("");
      setNewReplacement("");
    }
  };

  const handleToggleRule = async (id: string, enabled: boolean) => {
    await commitPatch({
      rules: config.rules.map((rule) => (rule.id === id ? { ...rule, enabled } : rule)),
    });
  };

  const handleDeleteRule = async (id: string) => {
    await commitPatch({
      rules: config.rules.filter((rule) => rule.id !== id),
    });
  };

  const handleToggleBulk = () => {
    if (!bulkOpen) {
      setBulkText(serializeSubtitleFilterText(config.rules));
      setBulkOpen(true);
    } else {
      setBulkOpen(false);
    }
  };

  const handleApplyBulk = async () => {
    const existingEnabledByKey = new Map(
      config.rules.map((r) => [normalizeFilterTermKey(r.term), r.enabled]),
    );
    const parsed = parseSubtitleFilterText(bulkText).map((rule) => {
      const prevEnabled = existingEnabledByKey.get(normalizeFilterTermKey(rule.term));
      return prevEnabled === undefined ? rule : { ...rule, enabled: prevEnabled };
    });
    const ok = await commitPatch({ rules: parsed });
    if (ok) {
      setBulkOpen(false);
      notify(t("subtitles.filter.bulkSaved", { count: parsed.length }));
    }
  };

  const handleImportFile = async () => {
    try {
      const selected = await open({
        multiple: false,
        title: t("subtitles.filter.importTitle"),
        filters: [{ name: t("subtitles.filter.fileFilterName"), extensions: ["txt", "json"] }],
      });
      if (!selected || typeof selected !== "string") return;
      const content = await cmd<string>(CMD.readTextFile, { path: selected });
      const fileName = selected.split(/[/\\]/).pop() ?? "filter.txt";
      const imported = parseImportedFilterFile(content, fileName);
      if (imported.length === 0) {
        notifyError(t("subtitles.filter.importEmpty"));
        return;
      }
      const existingByTerm = new Map(config.rules.map((r) => [normalizeFilterTermKey(r.term), r]));
      for (const item of imported) {
        const key = normalizeFilterTermKey(item.term);
        if (!key) continue;
        const prev = existingByTerm.get(key);
        if (prev) {
          existingByTerm.set(key, {
            ...prev,
            aliases: Array.from(new Set([...prev.aliases, ...item.aliases])),
            replacement: item.replacement || prev.replacement,
            enabled: item.enabled,
          });
        } else {
          existingByTerm.set(key, item);
        }
      }
      const ok = await commitPatch({ rules: Array.from(existingByTerm.values()) });
      if (ok) {
        notify(t("subtitles.filter.importedCount", { count: imported.length }));
      }
    } catch (error) {
      notifyError(t("subtitles.filter.importFailed", { error: String(error) }));
    }
  };

  const handleExportFile = async () => {
    try {
      const target = await save({
        title: t("subtitles.filter.exportTitle"),
        defaultPath: "sayit-subtitle-filter.txt",
        filters: [
          { name: "TXT", extensions: ["txt"] },
          { name: "JSON", extensions: ["json"] },
        ],
      });
      if (!target) return;
      const isJson = /\.json$/i.test(target);
      const content = isJson
        ? JSON.stringify(config, null, 2)
        : serializeSubtitleFilterText(config.rules);
      await cmd(CMD.saveTextFile, { path: target, content });
      notify(t("subtitles.filter.exported"));
    } catch (error) {
      notifyError(t("subtitles.filter.exportFailed", { error: String(error) }));
    }
  };

  const previewOutput = useMemo(() => {
    if (!previewInput.trim()) return "";
    // 效果测试始终试跑当前词库，方便在未开启总开关或仅勾选译文时提前验证规则。
    return applySubtitleFilterPreview(
      previewInput,
      { ...config, enabled: true, filterOriginal: true },
      "original",
    );
  }, [previewInput, config]);

  return (
    <>
      <Group title={compact ? undefined : t("subtitles.filter.groupSettings")}>
        <Row label={t("subtitles.filter.enable")} hint={t("subtitles.filter.enableHint")}>
          <Switch
            checked={config.enabled}
            onChange={(enabled) => void commitPatch({ enabled })}
            label={t("subtitles.filter.enable")}
          />
        </Row>
        <Reveal open={config.enabled}>
          <SubRows>
            <Row label={t("subtitles.filter.scope")} hint={t("subtitles.filter.scopeHint")}>
              <div className="flex items-center gap-4 text-[13px]">
                <label className="inline-flex cursor-pointer items-center gap-1.5 text-[var(--color-fg)]">
                  <Checkbox
                    size="sm"
                    checked={config.filterOriginal}
                    onChange={(event) => void commitPatch({ filterOriginal: event.target.checked })}
                  />
                  <span>{t("subtitles.filter.scopeOriginal")}</span>
                </label>
                <label className="inline-flex cursor-pointer items-center gap-1.5 text-[var(--color-fg)]">
                  <Checkbox
                    size="sm"
                    checked={config.filterTranslation}
                    onChange={(event) => void commitPatch({ filterTranslation: event.target.checked })}
                  />
                  <span>{t("subtitles.filter.scopeTranslation")}</span>
                </label>
              </div>
            </Row>
            <Row label={t("subtitles.filter.maskMode")} hint={t("subtitles.filter.maskModeHint")}>
              <Select
                className={ROW_CONTROL_W}
                aria-label={t("subtitles.filter.maskMode")}
                value={config.maskMode}
                onChange={(event) => void commitPatch({ maskMode: event.target.value as SubtitleFilterMaskMode })}
              >
                <option value="stars">{t("subtitles.filter.maskStars")}</option>
                <option value="custom">{t("subtitles.filter.maskCustom")}</option>
              </Select>
            </Row>
            <Reveal open={config.maskMode === "custom"}>
              <SubRows>
                <Row label={t("subtitles.filter.customMaskLabel")}>
                  <Input
                    className={ROW_CONTROL_W}
                    value={customMaskDraft}
                    maxLength={64}
                    aria-label={t("subtitles.filter.customMaskLabel")}
                    onChange={(event) => setCustomMaskDraft(event.target.value)}
                    onBlur={() => {
                      const trimmed = customMaskDraft.trim();
                      if (!trimmed) {
                        setCustomMaskDraft(config.customMask);
                        return;
                      }
                      if (trimmed !== config.customMask) {
                        void commitPatch({ customMask: trimmed });
                      }
                    }}
                  />
                </Row>
              </SubRows>
            </Reveal>
            <Row label={t("subtitles.filter.holdback")} hint={t("subtitles.filter.holdbackHint")}>
              <Switch
                checked={config.holdbackEnabled}
                onChange={(holdbackEnabled) => void commitPatch({ holdbackEnabled })}
                label={t("subtitles.filter.holdback")}
              />
            </Row>
          </SubRows>
        </Reveal>
      </Group>

      <Group
        title={t("subtitles.filter.groupLexicon", { count: config.rules.length })}
        description={t("subtitles.filter.lexiconHint")}
        right={
          <div className="flex items-center gap-1">
            <Tooltip content={bulkOpen ? t("subtitles.filter.backToList") : t("subtitles.filter.bulkEdit")}>
              <IconButton
                size="sm"
                title=""
                aria-pressed={bulkOpen}
                label={bulkOpen ? t("subtitles.filter.backToList") : t("subtitles.filter.bulkEdit")}
                onClick={handleToggleBulk}
                className={bulkOpen ? "bg-[var(--accent-soft)] text-[var(--color-accent-text)]" : undefined}
              >
                <FileText className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              </IconButton>
            </Tooltip>
            <Tooltip content={t("subtitles.filter.import")}>
              <IconButton size="sm" title="" label={t("subtitles.filter.import")} onClick={() => void handleImportFile()}>
                <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              </IconButton>
            </Tooltip>
            <Tooltip content={t("subtitles.filter.export")}>
              <IconButton
                size="sm"
                title=""
                label={t("subtitles.filter.export")}
                disabled={config.rules.length === 0}
                onClick={() => void handleExportFile()}
              >
                <Upload className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              </IconButton>
            </Tooltip>
          </div>
        }
      >
        {bulkOpen ? (
          <div className="space-y-2.5 pt-1">
            <Textarea
              rows={compact ? 7 : 9}
              value={bulkText}
              onChange={(event) => setBulkText(event.target.value)}
              placeholder={t("subtitles.filter.bulkPlaceholder")}
              className="font-mono text-[12.5px]"
            />
            <div className="flex items-center justify-between gap-2 text-xs text-[var(--color-fg-subtle)]">
              <span>{t("subtitles.filter.bulkFormatNote")}</span>
              <div className="flex items-center gap-2">
                <Button size="sm" variant="text" onClick={() => setBulkOpen(false)}>
                  {t("common.action.cancel")}
                </Button>
                <Button size="sm" variant="primary" onClick={() => void handleApplyBulk()}>
                  {t("subtitles.filter.applyBulk")}
                </Button>
              </div>
            </div>
          </div>
        ) : (
          <div className="space-y-2.5 pt-1">
            <div className="flex flex-wrap items-center gap-2">
              <Input
                value={newTerm}
                onChange={(event) => setNewTerm(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void handleAddRule();
                  }
                }}
                placeholder={t("subtitles.filter.termPlaceholder")}
                aria-label={t("subtitles.filter.termPlaceholder")}
                className="min-w-[140px] flex-1"
              />
              <Input
                value={newAliases}
                onChange={(event) => setNewAliases(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void handleAddRule();
                  }
                }}
                placeholder={t("subtitles.filter.aliasesPlaceholder")}
                aria-label={t("subtitles.filter.aliasesPlaceholder")}
                className="w-40"
              />
              <Input
                value={newReplacement}
                onChange={(event) => setNewReplacement(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void handleAddRule();
                  }
                }}
                placeholder={t("subtitles.filter.replacementPlaceholder")}
                aria-label={t("subtitles.filter.replacementPlaceholder")}
                className="w-32"
              />
              <Button
                size="sm"
                variant="primary"
                disabled={!newTerm.trim()}
                onClick={() => void handleAddRule()}
              >
                <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                <span>{t("subtitles.filter.add")}</span>
              </Button>
            </div>

            {config.rules.length > 5 && (
              <div className="relative">
                <Search
                  className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--color-fg-faint)]"
                  strokeWidth={1.75}
                  aria-hidden
                />
                <Input
                  value={search}
                  onChange={(event) => setSearch(event.target.value)}
                  placeholder={t("subtitles.filter.searchPlaceholder")}
                  className="pl-8"
                />
              </div>
            )}

            {filteredRules.length === 0 ? (
              <div className="px-2 py-5 text-center text-xs text-[var(--color-fg-subtle)]">
                {config.rules.length === 0
                  ? t("subtitles.filter.empty")
                  : t("subtitles.filter.noSearchMatch")}
              </div>
            ) : (
              <div className="flex flex-col gap-0.5">
                {filteredRules.map((rule) => (
                  <div
                    key={rule.id}
                    className="-mx-2 flex items-center justify-between gap-3 rounded-[var(--radius-sm)] px-2 py-1.5 text-[13px] transition-colors hover:bg-[var(--color-row-hover)]"
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      <Checkbox
                        size="sm"
                        checked={rule.enabled}
                        aria-label={rule.term}
                        onChange={(event) => void handleToggleRule(rule.id, event.target.checked)}
                      />
                      <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <span
                            className={
                              rule.enabled
                                ? "truncate font-medium text-[var(--color-fg)]"
                                : "truncate text-[var(--color-fg-faint)] line-through"
                            }
                          >
                            {rule.term}
                          </span>
                          {rule.aliases.length > 0 && (
                            <span className="truncate text-xs text-[var(--color-fg-subtle)]">
                              ({rule.aliases.join(" / ")})
                            </span>
                          )}
                          <span className="text-xs text-[var(--color-fg-faint)]">→</span>
                          <span className="rounded-[var(--radius-xs)] bg-[var(--color-track)] px-1.5 py-0.5 text-[11px] text-[var(--color-fg-muted)]">
                            {rule.replacement || (config.maskMode === "custom" ? config.customMask : "***")}
                          </span>
                        </div>
                      </div>
                    </div>
                    <IconButton
                      size="sm"
                      label={t("subtitles.filter.deleteRule", { term: rule.term })}
                      onClick={() => void handleDeleteRule(rule.id)}
                    >
                      <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                    </IconButton>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </Group>

      {!compact && (
        <Group title={t("subtitles.filter.groupPreview")}>
          <div className="space-y-2 pt-1">
            <Input
              value={previewInput}
              onChange={(event) => setPreviewInput(event.target.value)}
              placeholder={t("subtitles.filter.previewPlaceholder")}
              aria-label={t("subtitles.filter.groupPreview")}
            />
            {previewInput.trim() && (
              <div className="select-text rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-2 text-[13px] text-[var(--color-fg)]">
                {previewOutput}
              </div>
            )}
          </div>
        </Group>
      )}
    </>
  );
}

/** 专业模式「字幕 → 过滤」独立检查器页面。 */
export function SubtitleFilterPanel() {
  return (
    <InspectorBody>
      <SubtitleFilterContent />
    </InspectorBody>
  );
}

/** 简易模式「字幕工具 → 实时字幕 → 词语过滤 → 管理」弹出的配置窗口，与专业模式共用同一套状态与规则。 */
export function SubtitleFilterModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  const t = useT();
  return (
    <Modal
      open={open}
      onClose={onClose}
      title={t("subtitles.filter.modalTitle")}
      className="max-w-[580px]"
      footer={
        <Button size="sm" variant="primary" onClick={onClose}>
          {t("subtitles.hub.done")}
        </Button>
      }
    >
      <div className="flex flex-col gap-5">
        <SubtitleFilterContent compact />
      </div>
    </Modal>
  );
}
