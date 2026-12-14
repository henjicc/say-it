import { Languages, MessageCircleQuestion, PencilLine } from "lucide-react";
import { InspectorHeader, MasterDetail, NodeList, type NodeItem } from "@/components/layout/MasterDetail";
import { FeatureDemo, type FeatureDemoKind } from "@/components/FeatureDemo";
import { shortcutLabel } from "@/features/dictation/hotkeys";
import { shortcutBindingsQuery } from "@/features/hotkeys/catalog";
import { useCachedQuery } from "@/hooks/useCachedQuery";
import { useT } from "@/i18n";
import { useUiStore, type AssistantActionKey } from "@/store/useUiStore";
import { AssistantFeaturePanel } from "@/views/VoiceAssistantPanel";

const iconProps = { strokeWidth: 1.6, "aria-hidden": true } as const;

const DEMO_KIND: Record<AssistantActionKey, FeatureDemoKind> = {
  translateSpeech: "translate",
  editSelection: "edit",
  ask: "ask",
};

export function AssistantPage() {
  const t = useT();
  const action = useUiStore((s) => s.assistantAction);
  const setAction = useUiStore((s) => s.setAssistantAction);
  const bindings = useCachedQuery(shortcutBindingsQuery);
  const binding = bindings.data?.find((entry) => entry.target.kind === "assistant" && entry.target.action === action);
  const items: NodeItem<AssistantActionKey>[] = [
    { key: "translateSpeech", label: t("assistant.action.translateSpeech"), icon: <Languages {...iconProps} /> },
    { key: "editSelection", label: t("assistant.action.editSelection"), icon: <PencilLine {...iconProps} /> },
    { key: "ask", label: t("assistant.action.ask"), icon: <MessageCircleQuestion {...iconProps} /> },
  ];
  const demo = (
    <FeatureDemo
      kind={DEMO_KIND[action]}
      keyLabel={(binding && shortcutLabel(binding)) || undefined}
      hold={binding?.triggerMode === "pressHold"}
    />
  );
  return (
    <MasterDetail
      title={t("assistant.page.title")}
      activeKey={action}
      keyOrder={items.map((item) => item.key)}
      list={<NodeList ariaLabel={t("assistant.page.actionListAria")} items={items} active={action} onSelect={setAction} />}
    >
      <InspectorHeader title={items.find((item) => item.key === action)?.label} />
      <AssistantFeaturePanel key={action} action={action} demo={demo} />
    </MasterDetail>
  );
}
