import { useEffect } from "react";
import { AlignLeft, FileAudio, Languages, RadioTower, ShieldBan, SlidersHorizontal, Type } from "lucide-react";
import { useT } from "@/i18n";
import { Button } from "@/components/ui/Button";
import { Group } from "@/components/ui/Group";
import { InspectorBody, InspectorHeader, MasterDetail, NodeList, type NodeItem } from "@/components/layout/MasterDetail";
import { ExportMenuButton } from "@/components/transcription/ExportMenuButton";
import { cn } from "@/lib/cn";
import {
  exportLiveSubtitles,
  hideSubtitlePreview,
  LIVE_SUBTITLE_EXPORT_FORMATS,
  showSubtitlePreview,
  syncSubtitleIndicator,
  toggleSubtitles,
} from "@/features/subtitles/controller";
import type { ExportFormat } from "@/features/transcription/subtitles";
import { useSubtitleStore } from "@/store/useSubtitleStore";
import { useSubtitleFilterStore } from "@/store/useSubtitleFilterStore";
import { notify, notifyError } from "@/store/useToastStore";
import { useUiStore, type SubtitleNodeKey } from "@/store/useUiStore";
import { SubtitleFilterPanel } from "@/views/SubtitleFilterPanel";
import { SubtitleStylePanel } from "@/views/SubtitleStylePanel";
import { SubtitleTranslationPanel } from "@/views/SubtitleTranslationPanel";
import { ObsOverlayPanel, SpoutOutputPanel } from "@/views/ObsOverlayPanel";
import { TranscriptAlignPanel } from "@/views/TranscriptAlignPanel";
import { FileRecognitionPanel, TranscriptionModelRow, useTranscriptionSettings } from "@/views/TranscriptionView";
import { SubtitleAsrRow, SubtitleModeRow, SubtitleOutputRow, SubtitleShortcutRow, SubtitleSourceRow } from "./SubtitleSections";

const iconProps = { strokeWidth: 1.6, "aria-hidden": true } as const;

/** 生成字幕文件的两项：选文件识别，或按已有文稿对齐。 */
const FILE_NODES: SubtitleNodeKey[] = ["fromRecording", "align"];

function AlignNode() {
  useTranscriptionSettings();
  return <><Group><TranscriptionModelRow forSubtitles /></Group><TranscriptAlignPanel /></>;
}

/** 字幕运行与预览的生命周期由 Rust 持有；本页只负责样式草稿的即时同步和离开时关闭预览。 */
export function useSubtitlePreviewLifecycle(active = true) {
  const previewOpen = useSubtitleStore((s) => s.previewActive);
  const running = useSubtitleStore((s) => s.running);
  const prefs = useSubtitleStore((s) => s.prefs);
  useEffect(() => {
    if (running || previewOpen) syncSubtitleIndicator(prefs);
  }, [prefs, running, previewOpen]);
  useEffect(() => {
    if (!active && useSubtitleStore.getState().previewActive) {
      void hideSubtitlePreview();
    }
  }, [active]);
  useEffect(() => () => {
    if (useSubtitleStore.getState().previewActive) void hideSubtitlePreview();
  }, []);
}

export function SubtitleRunButton({ className, size }: { className?: string; size?: "sm" }) {
  const t = useT();
  const running = useSubtitleStore((s) => s.running);
  return (
    <Button variant={running ? "danger" : "primary"} size={size} className={className} onClick={toggleSubtitles}>
      {running ? t("subtitles.page.stopCaptions") : t("subtitles.page.startCaptions")}
    </Button>
  );
}

export function SubtitlesPage() {
  const t = useT();
  useSubtitlePreviewLifecycle();
  const node = useUiStore((s) => s.subtitleNode);
  const setNode = useUiStore((s) => s.setSubtitleNode);
  const prefs = useSubtitleStore((s) => s.prefs);
  const running = useSubtitleStore((s) => s.running);
  const previewActive = useSubtitleStore((s) => s.previewActive);
  const recordCount = useSubtitleStore((s) => s.recordCount);
  const filterEnabled = useSubtitleFilterStore((s) => s.config.enabled);

  const handleLiveExport = async (format: ExportFormat) => {
    try {
      const path = await exportLiveSubtitles(format);
      if (path) notify(t("subtitles.hub.exported"));
    } catch (error) {
      notifyError(t("subtitles.hub.exportFailed", { error: String(error) }));
    }
  };
  const loadFilter = useSubtitleFilterStore((s) => s.load);

  useEffect(() => {
    void loadFilter().catch(() => {});
  }, [loadFilter]);

  const titles: Record<SubtitleNodeKey, string> = {
    basics: t("subtitles.page.node.basics"),
    translation: t("subtitles.page.node.translation"),
    filter: t("subtitles.page.node.filter"),
    style: t("subtitles.page.node.style"),
    output: t("subtitles.page.node.output"),
    fromRecording: t("subtitles.page.node.fromRecording"),
    align: t("subtitles.page.node.align"),
  };

  const fileNode = FILE_NODES.includes(node);
  const items: NodeItem<SubtitleNodeKey>[] = [
    {
      key: "basics",
      label: titles.basics,
      icon: <SlidersHorizontal {...iconProps} />,
      headingBefore: {
        label: t("subtitles.page.groupLive"),
        action: <span className={cn("text-xs", running ? "text-[var(--color-accent-text)]" : "text-[var(--color-fg-faint)]")}>{running ? t("subtitles.page.statusRunning") : t("subtitles.page.statusIdle")}</span>,
      },
    },
    { key: "translation", label: titles.translation, icon: <Languages {...iconProps} />, off: !prefs.translationEnabled },
    { key: "filter", label: titles.filter, icon: <ShieldBan {...iconProps} />, off: !filterEnabled },
    { key: "style", label: titles.style, icon: <Type {...iconProps} /> },
    { key: "output", label: titles.output, icon: <RadioTower {...iconProps} /> },
    { key: "fromRecording", label: titles.fromRecording, icon: <FileAudio {...iconProps} />, headingBefore: { label: t("subtitles.page.groupGenerate") } },
    { key: "align", label: titles.align, icon: <AlignLeft {...iconProps} /> },
  ];

  return (
    <MasterDetail
      wide={fileNode}
      title={t("subtitles.page.title")}
      activeKey={node}
      keyOrder={items.map((item) => item.key)}
      list={<NodeList ariaLabel={t("subtitles.page.navAria")} items={items} active={node} onSelect={setNode} />}
    >
      <InspectorHeader
        title={titles[node]}
        right={!fileNode && <>
          {recordCount > 0 && (
            <ExportMenuButton
              variant="ghost"
              formats={LIVE_SUBTITLE_EXPORT_FORMATS}
              onSelect={(format) => void handleLiveExport(format)}
            />
          )}
          <Button
            size="sm"
            aria-pressed={previewActive}
            disabled={running}
            onClick={() => { void (previewActive ? hideSubtitlePreview() : showSubtitlePreview(prefs)); }}
          >
            {previewActive ? t("subtitles.page.closePreview") : t("subtitles.page.preview")}
          </Button>
          <SubtitleRunButton size="sm" />
        </>}
      />
      {node === "basics" && (
        <InspectorBody>
          <Group title={t("subtitles.page.groupTrigger")}><SubtitleShortcutRow /></Group>
          <Group title={t("subtitles.page.groupRecognition")}><SubtitleSourceRow /><SubtitleAsrRow /></Group>
        </InspectorBody>
      )}
      {node === "translation" && <SubtitleTranslationPanel />}
      {node === "filter" && <SubtitleFilterPanel />}
      {node === "style" && <InspectorBody><Group><SubtitleModeRow /></Group><SubtitleStylePanel /></InspectorBody>}
      {node === "output" && (
        <InspectorBody>
          <Group><SubtitleOutputRow /></Group>
          {prefs.outputMode === "spout2" ? <SpoutOutputPanel /> : <ObsOverlayPanel />}
        </InspectorBody>
      )}
      {node === "fromRecording" && <InspectorBody><FileRecognitionPanel output="subtitles" /></InspectorBody>}
      {node === "align" && <InspectorBody><AlignNode /></InspectorBody>}
    </MasterDetail>
  );
}
