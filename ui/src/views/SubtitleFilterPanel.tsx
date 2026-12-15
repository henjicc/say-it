import { useEffect, useMemo, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { Download, Upload } from "lucide-react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Checkbox } from "@/components/ui/Checkbox";
import { Group, Reveal, Row, ROW_CONTROL_W, SubRows } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Input, Select } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { Tooltip } from "@/components/ui/Tooltip";
import { useI18n, type MessageKey } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";
import type { LocalRule } from "@/features/dictation/localRulesEngine";
import {
  buildSubtitleFilterPreviewOptions,
  mergeImportedSubtitleFilterRules,
  parseImportedFilterFile,
  serializeSubtitleFilterText,
  useSubtitleFilterStore,
  type SubtitleFilterMaskMode,
} from "@/store/useSubtitleFilterStore";
import { notify, notifyError } from "@/store/useToastStore";
import { LocalRulesEditor } from "@/views/LocalRulesPanel";

function SubtitleFilterContent({ compact = false }: { compact?: boolean }) {
  const { t, locale } = useI18n();
  const config = useSubtitleFilterStore((s) => s.config);
  const load = useSubtitleFilterStore((s) => s.load);
  const patch = useSubtitleFilterStore((s) => s.patch);

  const [customMaskDraft, setCustomMaskDraft] = useState(config.customMask);
  const [saveError, setSaveError] = useState("");

  useEffect(() => {
    void load(true).catch(() => {
      /* 读取失败保留未加载态，后续写入会重新拉取 */
    });
  }, [load]);

  useEffect(() => {
    setCustomMaskDraft(config.customMask);
  }, [config.customMask]);

  const commitPatch = async (partial: Parameters<typeof patch>[0]): Promise<boolean> => {
    setSaveError("");
    try {
      await patch(partial);
      return true;
    } catch (error) {
      notifyError(t("subtitles.filter.saveFailed", { error: String(error) }));
      return false;
    }
  };

  const handleChangeRules = (
    actionKey: MessageKey,
    updater: (current: LocalRule[]) => LocalRule[],
  ) => {
    setSaveError("");
    void patch((current) => ({ rules: updater(current.rules) })).catch((error) => {
      setSaveError(t("dictation.localRules.actionFailed", { action: t(actionKey), error: String(error) }));
    });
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
      const imported = parseImportedFilterFile(content, fileName, locale);
      if (imported.length === 0) {
        notifyError(t("subtitles.filter.importEmpty"));
        return;
      }
      const ok = await commitPatch((current) => ({
        rules: mergeImportedSubtitleFilterRules(current.rules, imported),
      }));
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

  const previewOptions = useMemo(
    () => buildSubtitleFilterPreviewOptions(config),
    [config.maskMode, config.customMask],
  );

  const importExportActions = (
    <div className="flex items-center gap-1">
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
  );

  return (
    <>
      <Group
        title={compact ? undefined : t("subtitles.filter.groupSettings")}
        description={compact ? undefined : t("subtitles.filter.lexiconHint")}
      >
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
                    maxLength={128}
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

      <LocalRulesEditor
        rules={config.rules}
        onChangeRules={handleChangeRules}
        saveError={saveError}
        findGroupRight={importExportActions}
        findReplacePlaceholder={t("subtitles.filter.replaceDefaultPlaceholder")}
        allowBareTermBulk
        previewOptions={previewOptions}
        defaultPreviewSample={t("subtitles.filter.previewSample")}
        showPreview={!compact}
      />
    </>
  );
}

/** 专业模式「字幕 → 过滤」独立检查器页面（与本地规则共用底层引擎与规则编辑器）。 */
export function SubtitleFilterPanel() {
  return (
    <InspectorBody>
      <SubtitleFilterContent />
    </InspectorBody>
  );
}

/** 简易模式「字幕工具 → 实时字幕 → 词语过滤 → 管理」弹出的配置窗口，与专业模式共用同一套状态与规则。 */
export function SubtitleFilterModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  const { t } = useI18n();
  return (
    <Modal
      open={open}
      onClose={onClose}
      title={t("subtitles.filter.modalTitle")}
      className="h-[78vh] max-h-[680px] max-w-2xl"
      footer={
        <Button size="sm" variant="primary" onClick={onClose}>
          {t("subtitles.hub.done")}
        </Button>
      }
    >
      <div className="flex flex-col gap-6">
        <SubtitleFilterContent compact />
      </div>
    </Modal>
  );
}
