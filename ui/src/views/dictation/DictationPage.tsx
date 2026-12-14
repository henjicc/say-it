import { useState } from "react";
import { useT } from "@/i18n";
import { Bookmark, Keyboard, Layers, ListChecks, MousePointer2, SlidersHorizontal, Sparkles } from "lucide-react";
import { FloatingOrbIcon } from "@/components/ui/icons";
import { Pill } from "@/components/ui/Pill";
import { Switch } from "@/components/ui/Switch";
import { InspectorBody, InspectorHeader, MasterDetail, NodeList, type NodeItem } from "@/components/layout/MasterDetail";
import { isMacOS } from "@/lib/platform";
import { useDictPrefs, type DictPrefs } from "@/store/useDictPrefs";
import { useDictationStore } from "@/store/useDictationStore";
import { useImeStore } from "@/store/useImeStore";
import { useSearchHitHighlight } from "@/features/settings/SettingsSearch";
import { useUiStore, type DictationNodeKey } from "@/store/useUiStore";
import { LocalRulesPanel } from "@/views/LocalRulesPanel";
import { QuickSnippetsPanel } from "@/views/QuickSnippetsPanel";
import { SmartTextPanel } from "@/views/SmartTextPanel";
import { DictationProfilesPanel } from "@/views/DictationProfilesPanel";
import { ImeSettingsPanel } from "@/views/ime/ImeSettingsPanel";
import { BasicsSection, GestureSection, OrbSection } from "./DictationSections";

const iconProps = { strokeWidth: 1.6, "aria-hidden": true } as const;

const PANEL_ID = "dictation-node-panel";

const NODE_ORDER: readonly DictationNodeKey[] = isMacOS
  ? ["basics", "orb", "gesture", "smart", "rules", "snippets", "profiles"]
  : ["basics", "orb", "gesture", "smart", "rules", "snippets", "profiles", "ime"];

export function DictationPage() {
  const t = useT();
  const nodeTitles: Record<DictationNodeKey, string> = {
    basics: t("dictation.page.node.basics"),
    smart: t("dictation.page.node.smart"),
    rules: t("dictation.page.node.rules"),
    snippets: t("dictation.page.node.snippets"),
    profiles: t("dictation.page.node.profiles"),
    orb: t("dictation.page.node.orb"),
    gesture: t("dictation.page.node.gesture"),
    ime: t("dictation.page.node.ime"),
  };
  const rawNode = useUiStore((s) => s.dictationNode);
  const node: DictationNodeKey = isMacOS && rawNode === "ime" ? "basics" : rawNode;
  const setNode = useUiStore((s) => s.setDictationNode);
  const prefs = useDictPrefs((s) => s.prefs);
  const patch = useDictPrefs((s) => s.patch);
  const enabledProfilesCount = useDictationStore((s) =>
    s.profiles.filter((profile) => profile.enabled && (Boolean(profile.keyCode.trim()) || profile.matchers.length > 0)).length,
  );
  const imeEnabled = useImeStore((s) => Boolean(s.status?.enabled));
  const [saveError, setSaveError] = useState("");
  useSearchHitHighlight("dictation", node, PANEL_ID);
  const toggle = (changes: Partial<DictPrefs>) => {
    setSaveError("");
    void patch(changes).catch((error) => setSaveError(t("dictation.common.saveFailed", { error: String(error) })));
  };
  const errorLine = saveError && <p role="alert" className="-mt-2 mb-4 text-xs text-[var(--color-err)]">{saveError}</p>;

  const items: NodeItem<DictationNodeKey>[] = [
    // 顺序即流程：怎么开始说话 → 说完默认怎么处理 → 哪些场景或快捷键换一套方案。
    { key: "basics", label: nodeTitles.basics, icon: <SlidersHorizontal {...iconProps} /> },
    { key: "orb", label: nodeTitles.orb, icon: <FloatingOrbIcon strokeWidth={1.7} /> },
    { key: "gesture", label: nodeTitles.gesture, icon: <MousePointer2 {...iconProps} /> },
    { key: "smart", label: nodeTitles.smart, icon: <Sparkles {...iconProps} />, off: !prefs.smartProcessingEnabled, dividerBefore: true },
    { key: "rules", label: nodeTitles.rules, icon: <ListChecks {...iconProps} />, off: !prefs.localRulesEnabled },
    {
      key: "snippets",
      label: nodeTitles.snippets,
      icon: <Bookmark {...iconProps} />,
      off: !prefs.snippetsEnabled,
      badge: prefs.snippets.filter((item) => item.enabled).length > 0
        ? String(prefs.snippets.filter((item) => item.enabled).length)
        : undefined,
    },
    {
      key: "profiles",
      label: nodeTitles.profiles,
      icon: <Layers {...iconProps} />,
      badge: enabledProfilesCount > 0 ? String(enabledProfilesCount) : undefined,
      dividerBefore: true,
    },
    ...(!isMacOS
      ? [{
        key: "ime" as const,
        label: nodeTitles.ime,
        icon: <Keyboard {...iconProps} />,
        tag: "Beta",
        off: !imeEnabled,
        dividerBefore: true,
      }]
      : []),
  ];

  return (
    <MasterDetail
      title={t("dictation.page.title")}
      activeKey={node}
      keyOrder={NODE_ORDER}
      list={<NodeList ariaLabel={t("dictation.page.navAria")} items={items} active={node} onSelect={setNode} />}
    >
      <div id={PANEL_ID} className="contents">
        {node === "basics" && <><InspectorHeader title={nodeTitles.basics} /><InspectorBody><BasicsSection /></InspectorBody></>}
        {node === "smart" && (
          <>
            <InspectorHeader
              title={nodeTitles.smart}
              right={<Switch checked={prefs.smartProcessingEnabled} onChange={(value) => toggle({ smartProcessingEnabled: value })} label={t("dictation.page.enableSmart")} />}
            />
            {errorLine}
            <SmartTextPanel />
          </>
        )}
        {node === "rules" && (
          <>
            <InspectorHeader
              title={nodeTitles.rules}
              right={<Switch checked={prefs.localRulesEnabled} onChange={(value) => toggle({ localRulesEnabled: value })} label={t("dictation.page.enableRules")} />}
            />
            {errorLine}
            <LocalRulesPanel />
          </>
        )}
        {node === "snippets" && (
          <>
            <InspectorHeader
              title={nodeTitles.snippets}
              right={<Switch checked={prefs.snippetsEnabled} onChange={(value) => toggle({ snippetsEnabled: value })} label={t("dictation.page.enableSnippets")} />}
            />
            {errorLine}
            <QuickSnippetsPanel />
          </>
        )}
        {node === "profiles" && <DictationProfilesPanel />}
        {node === "orb" && <><InspectorHeader title={nodeTitles.orb} /><InspectorBody><OrbSection page /></InspectorBody></>}
        {node === "gesture" && <><InspectorHeader title={nodeTitles.gesture} /><InspectorBody><GestureSection page /></InspectorBody></>}
        {!isMacOS && node === "ime" && (
          <>
            <InspectorHeader
              title={(
                <span className="inline-flex items-center gap-2">
                  <span>{nodeTitles.ime}</span>
                  <Pill className="px-1.5 py-0 text-[11px] font-medium">Beta</Pill>
                </span>
              )}
            />
            <InspectorBody>
              <ImeSettingsPanel />
            </InspectorBody>
          </>
        )}
      </div>
    </MasterDetail>
  );
}
