import { useT } from "@/i18n";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Group, Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
import { Tabs } from "@/components/ui/Tabs";
import {
  useSubtitleStore,
  type SubtitleTranslationLayout,
  type SubtitleTranslationOrder,
} from "@/store/useSubtitleStore";
import { Switch } from "@/components/ui/Switch";
import { TranslationModelRow } from "@/features/translation/TranslationModelRow";
import { useTranslationLanguageOptions } from "@/features/translation/languages";


export function SubtitleTranslationPanel() {
  const t = useT();
  const prefs = useSubtitleStore((s) => s.prefs);
  const patch = useSubtitleStore((s) => s.patch);
  const enabled = prefs.translationEnabled;
  const { sourceOptions, targetOptions } = useTranslationLanguageOptions(prefs.translationSourceLang, prefs.translationTargetLang);

  return (
    <InspectorBody>
      <Group>
        <Row label={t("subtitles.translation.enable")} hint={t("subtitles.translation.enableHint")}>
          <Switch checked={enabled} onChange={(translationEnabled) => patch({ translationEnabled })} label={t("subtitles.translation.enable")} />
        </Row>
        {enabled && <TranslationModelRow hint={t("subtitles.translation.modelHint")} />}
      </Group>

      {enabled && (
        <Group title={t("subtitles.translation.groupLanguageDisplay")}>
          <Row label={t("subtitles.translation.sourceLang")}>
            <Select
              className={ROW_CONTROL_W}
              aria-label={t("subtitles.translation.sourceLang")}
              value={prefs.translationSourceLang}
              onChange={(event) => patch({ translationSourceLang: event.target.value })}
            >
              {sourceOptions.map((option) => (
                <option key={option.value} value={option.value} disabled={option.disabled}>
                  {option.label}
                </option>
              ))}
            </Select>
          </Row>
          <Row label={t("subtitles.translation.targetLang")}>
            <Select
              className={ROW_CONTROL_W}
              aria-label={t("subtitles.translation.targetLang")}
              value={prefs.translationTargetLang}
              onChange={(event) => patch({ translationTargetLang: event.target.value })}
            >
              {targetOptions.map((option) => (
                <option key={option.value} value={option.value} disabled={option.disabled}>
                  {option.label}
                </option>
              ))}
            </Select>
          </Row>
          <Row label={t("subtitles.translation.layout")} hint={t("subtitles.translation.layoutHint")}>
            <Tabs<SubtitleTranslationLayout>
              variant="view"
              ariaLabel={t("subtitles.translation.layoutAria")}
              tabs={[
                { key: "bilingual", label: t("subtitles.translation.layoutBilingual") },
                { key: "translationOnly", label: t("subtitles.translation.layoutOnly") },
              ]}
              active={prefs.translationLayout}
              onChange={(translationLayout) => patch({ translationLayout })}
            />
          </Row>
          {prefs.translationLayout === "bilingual" && (
            <Row label={t("subtitles.translation.order")}>
              <Tabs<SubtitleTranslationOrder>
                variant="view"
                ariaLabel={t("subtitles.translation.order")}
                tabs={[
                  { key: "sourceFirst", label: t("subtitles.translation.orderSourceFirst") },
                  { key: "translationFirst", label: t("subtitles.translation.orderTranslationFirst") },
                ]}
                active={prefs.translationOrder}
                onChange={(translationOrder) => patch({ translationOrder })}
              />
            </Row>
          )}
        </Group>
      )}
    </InspectorBody>
  );
}
