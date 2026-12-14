import { useMemo, useState } from "react";
import { useI18n } from "@/i18n";
import { Button } from "@/components/ui/Button";
import { Group, Reveal, Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { NumberInput, Select } from "@/components/ui/Input";
import { Switch } from "@/components/ui/Switch";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { FeatureDemo } from "@/components/FeatureDemo";
import { SmartLlmRow } from "@/views/smart-text/ModelRows";
import { useActiveAppContextToggle } from "@/features/models/OnlineScreenNoticeModal";
import { SceneAppsModal } from "@/views/smart-text/SceneAppsModal";
import { SmartTemplateManager } from "@/views/smart-text/SmartTemplateManager";
import {
  DEFAULT_SMART_PROCESSING_MIN_CHARS,
  MAX_SMART_PROCESSING_MIN_CHARS,
  POLISH_SCENE_GROUPS,
  displaySmartTemplateName,
  useDictPrefs,
  type PolishLevel,
} from "@/store/useDictPrefs";
import { useUiStore } from "@/store/useUiStore";

export function SmartTextPanel() {
  const { t, locale } = useI18n();
  const prefs = useDictPrefs((state) => state.prefs);
  const patch = useDictPrefs((state) => state.patch);
  const setDictationNode = useUiStore((state) => state.setDictationNode);
  const templates = prefs.smartTemplates;
  const active = templates.find((template) => template.id === prefs.smartTemplateId) ?? templates[0];
  const [managerOpen, setManagerOpen] = useState(false);
  const [sceneAppsOpen, setSceneAppsOpen] = useState(false);
  const contextToggle = useActiveAppContextToggle(t("dictation.smartText.appContext"));

  const polishLevelOptions = useMemo<TabItem<PolishLevel>[]>(() => [
    { key: "light", label: t("dictation.polishLevel.light") },
    { key: "medium", label: t("dictation.polishLevel.medium") },
    { key: "high", label: t("dictation.polishLevel.high") },
  ], [t]);

  return (
    <InspectorBody>
      <Group>
        <FeatureDemo kind="polish" />
        <SmartLlmRow />
        <Row
          label={t("dictation.smartText.appContext")}
          controlId="smart-text-app-context"
          hint={t("dictation.smartText.appContextHint")}
        >
          <Switch
            id="smart-text-app-context"
            checked={prefs.activeAppContextEnabled}
            onChange={contextToggle.toggle}
          />
        </Row>
        <Reveal open={prefs.activeAppContextEnabled}>
          <Row
            label={t("dictation.smartText.redaction")}
            controlId="smart-text-app-context-redact"
            hint={t("dictation.smartText.redactionHint")}
          >
            <Switch
              id="smart-text-app-context-redact"
              checked={prefs.activeAppContextRedactionEnabled}
              onChange={(checked) => void patch({ activeAppContextRedactionEnabled: checked })}
            />
          </Row>
        </Reveal>
        <Row label={t("dictation.smartText.timing")}>
          <Select
            className={ROW_CONTROL_W}
            aria-label={t("dictation.smartText.timing")}
            value={prefs.smartProcessingMinChars === 0 ? "always" : "minimum"}
            onChange={(event) => void patch({
              smartProcessingMinChars: event.target.value === "always"
                ? 0
                : prefs.smartProcessingMinChars || DEFAULT_SMART_PROCESSING_MIN_CHARS,
            })}
          >
            <option value="always">{t("dictation.smartText.timingAlways")}</option>
            <option value="minimum">{t("dictation.smartText.timingMinimum")}</option>
          </Select>
        </Row>
        <Reveal open={prefs.smartProcessingMinChars > 0}>
          <Row
            label={t("dictation.smartText.minChars")}
            hint={t("dictation.smartText.minCharsHint", { count: prefs.smartProcessingMinChars })}
          >
            <NumberInput
              className="w-32"
              aria-label={t("dictation.smartText.minChars")}
              min={1}
              max={MAX_SMART_PROCESSING_MIN_CHARS}
              step={10}
              value={prefs.smartProcessingMinChars || DEFAULT_SMART_PROCESSING_MIN_CHARS}
              onValueChange={(value) => void patch({ smartProcessingMinChars: value })}
            />
          </Row>
        </Reveal>
        <Row label={t("dictation.smartText.template")} controlId="smart-text-template">
          <Select
            id="smart-text-template"
            className="w-40"
            value={active?.id ?? ""}
            onChange={(event) => void patch({ smartTemplateId: event.target.value })}
          >
            {templates.map((template) => (
              <option key={template.id} value={template.id}>
                {displaySmartTemplateName(template, locale)}
              </option>
            ))}
          </Select>
          <Button size="sm" onClick={() => setManagerOpen(true)}>
            {t("dictation.smartText.manageTemplates")}
          </Button>
        </Row>
        <Row
          label={t("dictation.smartText.lexicon")}
          hint={t("dictation.smartText.lexiconHint")}
        >
          <Button
            size="sm"
            variant="text"
            onClick={() => useUiStore.setState({ view: "lexicon", lexiconSection: "hotwords" })}
          >
            {t("dictation.smartText.goLexicon")}
          </Button>
        </Row>
        <Row
          label={t("dictation.smartText.localRules")}
          controlId="smart-text-local-rules"
          hint={t("dictation.smartText.localRulesHint")}
        >
          <Button size="sm" variant="text" onClick={() => setDictationNode("rules")}>
            {t("dictation.smartText.manageRules")}
          </Button>
          <Switch
            id="smart-text-local-rules"
            checked={prefs.localRulesEnabled}
            onChange={(checked) => void patch({ localRulesEnabled: checked })}
            label={t("dictation.smartText.enableLocalRules")}
          />
        </Row>
      </Group>

      <Group
        title={t("dictation.smartText.polishLevelTitle")}
        description={t("dictation.smartText.polishLevelDesc")}
        right={
          <Button variant="text" size="sm" onClick={() => setSceneAppsOpen(true)}>
            {t("dictation.smartText.editSceneApps")}
          </Button>
        }
      >
        {POLISH_SCENE_GROUPS.map((group) => {
          const groupLabel = t(`dictation.sceneGroup.${group.key}`);
          return (
            <Row key={group.key} label={groupLabel}>
              <Tabs<PolishLevel>
                variant="view"
                ariaLabel={t("dictation.smartText.polishLevelAria", { group: groupLabel })}
                tabs={polishLevelOptions}
                active={prefs.smartPolishLevels[group.scenes[0]]}
                onChange={(level) => void patch({
                  smartPolishLevels: {
                    ...prefs.smartPolishLevels,
                    ...Object.fromEntries(group.scenes.map((scene) => [scene, level])),
                  },
                })}
              />
            </Row>
          );
        })}
      </Group>

      <SceneAppsModal
        open={sceneAppsOpen}
        onClose={() => setSceneAppsOpen(false)}
      />

      <SmartTemplateManager
        open={managerOpen}
        onClose={() => setManagerOpen(false)}
      />
      {contextToggle.modal}
    </InspectorBody>
  );
}
