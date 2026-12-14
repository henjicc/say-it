import { useState } from "react";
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

const NODE_TITLES: Record<DictationNodeKey, string> = {
  basics: "基础",
  smart: "智能处理",
  rules: "本地规则",
  snippets: "快捷短语",
  profiles: "听写方案",
  orb: "悬浮球",
  gesture: "鼠标手势",
  ime: "输入法",
};

const NODE_ORDER: readonly DictationNodeKey[] = isMacOS
  ? ["basics", "orb", "gesture", "smart", "rules", "snippets", "profiles"]
  : ["basics", "orb", "gesture", "smart", "rules", "snippets", "profiles", "ime"];

export function DictationPage() {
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
    void patch(changes).catch((error) => setSaveError(`保存失败：${String(error)}`));
  };
  const errorLine = saveError && <p role="alert" className="-mt-2 mb-4 text-xs text-[var(--color-err)]">{saveError}</p>;

  const items: NodeItem<DictationNodeKey>[] = [
    // 顺序即流程：怎么开始说话 → 说完默认怎么处理 → 哪些场景或快捷键换一套方案。
    { key: "basics", label: NODE_TITLES.basics, icon: <SlidersHorizontal {...iconProps} /> },
    { key: "orb", label: NODE_TITLES.orb, icon: <FloatingOrbIcon strokeWidth={1.7} /> },
    { key: "gesture", label: NODE_TITLES.gesture, icon: <MousePointer2 {...iconProps} /> },
    { key: "smart", label: NODE_TITLES.smart, icon: <Sparkles {...iconProps} />, off: !prefs.smartProcessingEnabled, dividerBefore: true },
    { key: "rules", label: NODE_TITLES.rules, icon: <ListChecks {...iconProps} />, off: !prefs.localRulesEnabled },
    {
      key: "snippets",
      label: NODE_TITLES.snippets,
      icon: <Bookmark {...iconProps} />,
      off: !prefs.snippetsEnabled,
      badge: prefs.snippets.filter((item) => item.enabled).length > 0
        ? String(prefs.snippets.filter((item) => item.enabled).length)
        : undefined,
    },
    {
      key: "profiles",
      label: NODE_TITLES.profiles,
      icon: <Layers {...iconProps} />,
      badge: enabledProfilesCount > 0 ? String(enabledProfilesCount) : undefined,
      dividerBefore: true,
    },
    ...(!isMacOS
      ? [{
        key: "ime" as const,
        label: NODE_TITLES.ime,
        icon: <Keyboard {...iconProps} />,
        tag: "Beta",
        off: !imeEnabled,
        dividerBefore: true,
      }]
      : []),
  ];

  return (
    <MasterDetail
      title="语音输入"
      activeKey={node}
      keyOrder={NODE_ORDER}
      list={<NodeList ariaLabel="语音输入设置" items={items} active={node} onSelect={setNode} />}
    >
      <div id={PANEL_ID} className="contents">
        {node === "basics" && <><InspectorHeader title={NODE_TITLES.basics} /><InspectorBody><BasicsSection /></InspectorBody></>}
        {node === "smart" && (
          <>
            <InspectorHeader
              title={NODE_TITLES.smart}
              right={<Switch checked={prefs.smartProcessingEnabled} onChange={(value) => toggle({ smartProcessingEnabled: value })} label="启用智能处理" />}
            />
            {errorLine}
            <SmartTextPanel />
          </>
        )}
        {node === "rules" && (
          <>
            <InspectorHeader
              title={NODE_TITLES.rules}
              right={<Switch checked={prefs.localRulesEnabled} onChange={(value) => toggle({ localRulesEnabled: value })} label="启用本地规则" />}
            />
            {errorLine}
            <LocalRulesPanel />
          </>
        )}
        {node === "snippets" && (
          <>
            <InspectorHeader
              title={NODE_TITLES.snippets}
              right={<Switch checked={prefs.snippetsEnabled} onChange={(value) => toggle({ snippetsEnabled: value })} label="启用快捷短语" />}
            />
            {errorLine}
            <QuickSnippetsPanel />
          </>
        )}
        {node === "profiles" && <DictationProfilesPanel />}
        {node === "orb" && <><InspectorHeader title={NODE_TITLES.orb} /><InspectorBody><OrbSection page /></InspectorBody></>}
        {node === "gesture" && <><InspectorHeader title={NODE_TITLES.gesture} /><InspectorBody><GestureSection page /></InspectorBody></>}
        {!isMacOS && node === "ime" && (
          <>
            <InspectorHeader
              title={(
                <span className="inline-flex items-center gap-2">
                  <span>{NODE_TITLES.ime}</span>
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
