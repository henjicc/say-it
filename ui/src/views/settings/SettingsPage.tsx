import { useMemo } from "react";
import { Activity, AudioWaveform, History, Info, Keyboard, LayoutGrid } from "lucide-react";
import { InspectorBody, InspectorHeader, MasterDetail, NodeList, type NodeItem } from "@/components/layout/MasterDetail";
import { SettingsSearch, useSearchHitHighlight } from "@/features/settings/SettingsSearch";
import { useT } from "@/i18n";
import { useUiStore, type SettingsSectionKey } from "@/store/useUiStore";
import { SettingsStartupPanel } from "@/views/SettingsStartupPanel";
import { SettingsSetupPanel } from "@/views/SettingsSetupPanel";
import { SettingsUpdateSection } from "@/views/SettingsUpdateSection";
import { SettingsAppearancePanel } from "@/views/SettingsAppearancePanel";
import { SettingsMicCuePanel } from "@/views/SettingsMicCuePanel";
import { SettingsKeyBindingsPanel } from "@/views/SettingsKeyBindingsPanel";
import { SettingsHistoryPanel } from "@/views/SettingsHistoryPanel";
import { AudioProcessingPanel, DataResetSection, DiagnosticSection } from "@/views/SettingsAdvancedPanel";
import { DictationDebugSection } from "@/views/settings/DictationDebugSection";

const iconProps = { strokeWidth: 1.6, "aria-hidden": true } as const;

const PANEL_ID = "settings-section-panel";

export function SettingsPage() {
  const t = useT();
  const section = useUiStore((s) => s.settingsSection);
  const setSection = useUiStore((s) => s.setSettingsSection);
  const goToSearchHit = useUiStore((s) => s.goToSearchHit);
  const openAbout = useUiStore((s) => s.openAbout);
  useSearchHitHighlight("settings", section, PANEL_ID);

  const items = useMemo<NodeItem<SettingsSectionKey>[]>(() => [
    { key: "general", label: t("settings.page.section.general"), icon: <LayoutGrid {...iconProps} /> },
    { key: "audio", label: t("settings.page.section.audio"), icon: <AudioWaveform {...iconProps} /> },
    { key: "keys", label: t("settings.page.section.keys"), icon: <Keyboard {...iconProps} /> },
    { key: "history", label: t("settings.page.section.history"), icon: <History {...iconProps} /> },
    { key: "diagnostics", label: t("settings.page.section.diagnostics"), icon: <Activity {...iconProps} /> },
  ], [t]);

  return (
    <MasterDetail
      title={t("settings.page.title")}
      activeKey={section}
      keyOrder={items.map((item) => item.key)}
      list={
        <div className="flex flex-col gap-3">
          <SettingsSearch onSelect={(item) => goToSearchHit({ id: `${item.id}:${Date.now()}`, view: item.target.view, section: item.target.section, targetText: item.targetText })} />
          <NodeList ariaLabel={t("settings.page.navAria")} items={items} active={section} onSelect={setSection} />
        </div>
      }
      listFooter={
        <button
          type="button"
          onClick={openAbout}
          className="flex h-[34px] items-center gap-2.5 rounded-[var(--radius-sm)] px-2.5 text-[13px] text-[var(--color-fg-subtle)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"
        >
          <Info className="h-4 w-4" {...iconProps} />{t("settings.page.about")}
        </button>
      }
    >
      <InspectorHeader title={items.find((item) => item.key === section)?.label} />
      <div id={PANEL_ID}>
        {section === "general" && <InspectorBody className="gap-8"><SettingsStartupPanel /><SettingsAppearancePanel /><SettingsUpdateSection /><SettingsSetupPanel /></InspectorBody>}
        {section === "audio" && <div className="flex flex-col gap-4"><SettingsMicCuePanel /><AudioProcessingPanel /></div>}
        {section === "keys" && <SettingsKeyBindingsPanel />}
        {section === "history" && <SettingsHistoryPanel />}
        {section === "diagnostics" && <InspectorBody className="gap-8"><DiagnosticSection /><DictationDebugSection /><DataResetSection /></InspectorBody>}
      </div>
    </MasterDetail>
  );
}
