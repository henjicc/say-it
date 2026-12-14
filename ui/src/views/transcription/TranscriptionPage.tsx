import { useMemo } from "react";
import { FileAudio, SlidersHorizontal, Users } from "lucide-react";
import { useT } from "@/i18n";
import { InspectorHeader, MasterDetail, NodeList, type NodeItem } from "@/components/layout/MasterDetail";
import { useTranscriptionStore, type TranscriptionTab } from "@/store/useTranscriptionStore";
import { TranscriptionView } from "@/views/TranscriptionView";

const iconProps = { strokeWidth: 1.6, "aria-hidden": true } as const;

export function TranscriptionPage() {
  const t = useT();
  const tab = useTranscriptionStore((s) => s.tab);
  const setTab = useTranscriptionStore((s) => s.setTab);
  const titles: Record<TranscriptionTab, string> = useMemo(
    () => ({
      meeting: t("transcription.page.tab.meeting"),
      transcribe: t("transcription.page.tab.transcribe"),
      settings: t("transcription.page.tab.settings"),
    }),
    [t],
  );
  const items: NodeItem<TranscriptionTab>[] = useMemo(
    () => [
      { key: "meeting", label: titles.meeting, icon: <Users {...iconProps} /> },
      { key: "transcribe", label: titles.transcribe, icon: <FileAudio {...iconProps} /> },
      { key: "settings", label: titles.settings, icon: <SlidersHorizontal {...iconProps} /> },
    ],
    [titles],
  );
  return (
    <MasterDetail
      wide={tab !== "settings"}
      title={t("transcription.page.title")}
      activeKey={tab}
      keyOrder={items.map((item) => item.key)}
      list={<NodeList ariaLabel={t("transcription.page.navAria")} items={items} active={tab} onSelect={setTab} />}
    >
      <InspectorHeader title={titles[tab]} />
      <TranscriptionView />
    </MasterDetail>
  );
}
