import { useEffect, useMemo, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { Box, Info, LayoutGrid, Play, Volume2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { ColorInput } from "@/components/ui/ColorInput";
import { CrossSlide, type SlideDirection } from "@/components/ui/CrossSlide";
import { Group, Reveal, Row, SubRows } from "@/components/ui/Group";
import { Modal } from "@/components/ui/Modal";
import { ScrollFade } from "@/components/ui/ScrollFade";
import { Switch } from "@/components/ui/Switch";
import { Tabs } from "@/components/ui/Tabs";
import { useI18n, type LocalePreference, type MessageKey } from "@/i18n";
import { cn } from "@/lib/cn";
import { previewCue } from "@/lib/cues";
import { useCachedQuery } from "@/hooks/useCachedQuery";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useThemeStore, type TonePreference } from "@/store/useThemeStore";
import { useUiStore, type SimpleSettingsSectionKey } from "@/store/useUiStore";
import { MicInputLevelRow } from "@/features/audio/MicControls";
import { MicRow } from "@/views/dictation/DictationSections";
import { ModelsPage } from "@/views/models/ModelsPage";
import { localizedCueLabel, SettingsMicCuePanel } from "@/views/SettingsMicCuePanel";
import { EnvironmentStatus, setupStatusQuery } from "@/views/SettingsSetupPanel";
import { DataRootSection, useStartupSettings } from "@/views/SettingsStartupPanel";
import { SettingsUpdateSection } from "@/views/SettingsUpdateSection";
import { McpIntegrationSection } from "@/views/McpIntegrationSection";

const SECTION_ORDER: readonly SimpleSettingsSectionKey[] = ["general", "models", "audio", "about"];

const ACCENT_PRESETS: ReadonlyArray<{ value: string; labelKey: MessageKey }> = [
  { value: "#2563EB", labelKey: "settings.simple.accent.blue" },
  { value: "#7C3AED", labelKey: "settings.simple.accent.violet" },
  { value: "#059669", labelKey: "settings.simple.accent.emerald" },
  { value: "#EA580C", labelKey: "settings.simple.accent.orange" },
  { value: "#E11D48", labelKey: "settings.simple.accent.rose" },
];

export function SimpleSettings() {
  const { t, preference, setPreference } = useI18n();
  const sections = useMemo<Array<{ key: SimpleSettingsSectionKey; label: string; icon: React.ReactNode }>>(() => [
    { key: "general", label: t("settings.simple.section.general"), icon: <LayoutGrid className="h-4 w-4" strokeWidth={1.6} aria-hidden /> },
    { key: "models", label: t("settings.simple.section.models"), icon: <Box className="h-4 w-4" strokeWidth={1.6} aria-hidden /> },
    { key: "audio", label: t("settings.simple.section.audio"), icon: <Volume2 className="h-4 w-4" strokeWidth={1.6} aria-hidden /> },
    { key: "about", label: t("settings.simple.section.about"), icon: <Info className="h-4 w-4" strokeWidth={1.6} aria-hidden /> },
  ], [t]);

  const section = useUiStore((s) => s.simpleSettingsSection);
  const setSection = useUiStore((s) => s.setSimpleSettingsSection);
  const [prevSection, setPrevSection] = useState<SimpleSettingsSectionKey>(section);
  const [sectionDir, setSectionDir] = useState<SlideDirection>(0);
  if (section !== prevSection) {
    const prevIdx = SECTION_ORDER.indexOf(prevSection);
    const nextIdx = SECTION_ORDER.indexOf(section);
    setPrevSection(section);
    setSectionDir(nextIdx > prevIdx ? 1 : -1);
  }
  const [envOpen, setEnvOpen] = useState(false);
  const [cueModalOpen, setCueModalOpen] = useState(false);
  const [appVersion, setAppVersion] = useState("");

  const layoutMode = useUiStore((s) => s.layoutMode);
  const switchLayoutMode = useUiStore((s) => s.switchLayoutMode);
  const openAbout = useUiStore((s) => s.openAbout);
  const theme = useThemeStore((s) => s.theme);
  const patchTheme = useThemeStore((s) => s.patch);
  const resetTheme = useThemeStore((s) => s.reset);
  const { startup, startupMsg, saveStartup } = useStartupSettings();

  const dictPrefs = useDictPrefs((s) => s.prefs);
  const patchDict = useDictPrefs((s) => s.patch);
  const { data: setupStatus, error: setupError, refresh: refreshSetup } = useCachedQuery(setupStatusQuery);

  useEffect(() => {
    if (section !== "about") return;
    getVersion().then(setAppVersion).catch(() => setAppVersion(""));
  }, [section]);

  const pendingChecks = setupStatus
    ? setupStatus.checks.filter((check) => check.status !== "ready").length
    : 0;

  return (
    <div className="flex min-h-0 flex-1 overflow-hidden">
      <aside
        aria-label={t("settings.simple.navAria")}
        className="flex w-[196px] flex-none flex-col gap-0.5 border-r border-[var(--color-line)] px-3 py-4"
      >
        {sections.map((item) => {
          const active = section === item.key;
          return (
            <button
              key={item.key}
              type="button"
              aria-current={active ? "page" : undefined}
              onClick={() => setSection(item.key)}
              className={cn(
                "flex h-[34px] w-full cursor-pointer items-center gap-2.5 rounded-[var(--radius-sm)] border px-2.5 text-left text-[13px] transition-colors duration-[var(--dur-base)]",
                "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                active
                  ? "border-[var(--accent-soft-border)] bg-[var(--accent-soft)] font-medium text-[var(--color-accent-text)]"
                  : "border-transparent text-[var(--color-fg-muted)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
              )}
            >
              <span className="flex-none">{item.icon}</span>
              <span className="truncate">{item.label}</span>
            </button>
          );
        })}
      </aside>

      <CrossSlide
        activeKey={section}
        direction={sectionDir}
        axis="y"
        layout="fill"
        surfaceClassName="bg-[var(--color-bg)]"
      >
        {section === "models" ? (
          <div className="flex min-h-0 min-w-0 flex-1">
            <ModelsPage simple />
          </div>
        ) : (
          <ScrollFade as="main" className="h-full min-w-0 flex-1" viewportClassName="px-9 py-6">
            <div className="flex max-w-[560px] flex-col gap-6">
            {section === "general" && (
              <>
                <h1 className="text-[18px] font-semibold tracking-tight text-[var(--color-fg)]">{t("settings.simple.section.general")}</h1>

                <Group title={t("settings.simple.interfaceGroup")} right={<Button size="sm" variant="text" onClick={resetTheme}>{t("settings.appearance.restoreDefault")}</Button>}>
                  <Row
                    label={t("settings.appearance.layoutMode")}
                    hint={t("settings.simple.layoutModeHint")}
                  >
                    <Tabs<"simple" | "pro">
                      variant="view"
                      ariaLabel={t("settings.appearance.layoutMode")}
                      tabs={[
                        { key: "simple", label: t("settings.appearance.layoutSimple") },
                        { key: "pro", label: t("settings.appearance.layoutPro") },
                      ]}
                      active={layoutMode}
                      onChange={(mode) => switchLayoutMode(mode)}
                    />
                  </Row>
                  <Row label={t("common.language")} hint={t("common.language.hint")}>
                    <Tabs<LocalePreference>
                      variant="view"
                      ariaLabel={t("common.language")}
                      tabs={[
                        { key: "system", label: t("common.language.system") },
                        { key: "zh", label: t("common.language.zh") },
                        { key: "en", label: t("common.language.en") },
                      ]}
                      active={preference}
                      onChange={(next) => setPreference(next)}
                    />
                  </Row>
                  <Row label={t("settings.simple.toneLabel")}>
                    <Tabs<TonePreference>
                      variant="view"
                      ariaLabel={t("settings.simple.toneLabel")}
                      tabs={[
                        { key: "system", label: t("settings.appearance.toneSystem") },
                        { key: "light", label: t("settings.simple.toneLight") },
                        { key: "dark", label: t("settings.simple.toneDark") },
                      ]}
                      active={theme.tone}
                      onChange={(tone) => patchTheme({ tone })}
                    />
                  </Row>
                  <Row label={t("settings.simple.accentLabel")}>
                    <div className="flex items-center gap-2">
                      {ACCENT_PRESETS.map((preset) => {
                        const selected = theme.accent.toUpperCase() === preset.value;
                        const label = t(preset.labelKey);
                        return (
                          <button
                            key={preset.value}
                            type="button"
                            title={label}
                            aria-label={label}
                            aria-pressed={selected}
                            onClick={() => patchTheme({ accent: preset.value })}
                            className={cn(
                              "h-[18px] w-[18px] cursor-pointer rounded-full transition-transform hover:scale-110 focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                              selected && "ring-2 ring-[var(--color-fg)] ring-offset-2 ring-offset-[var(--color-bg)]",
                            )}
                            style={{ backgroundColor: preset.value }}
                          />
                        );
                      })}
                      <ColorInput
                        value={theme.accent}
                        onChange={(accent) => patchTheme({ accent })}
                        label={t("settings.simple.customAccent")}
                        className="ml-1 h-6 w-6 p-0.5"
                      />
                    </div>
                  </Row>
                </Group>

                <Group title={t("settings.simple.startupGroup")}>
                  <Row label={t("settings.simple.autostartLabel")}>
                    <Switch
                      checked={Boolean(startup.autostart)}
                      label={t("settings.simple.autostartLabel")}
                      onChange={(v) => void saveStartup({ autostart: v, silentStart: startup.silentStart })}
                    />
                  </Row>
                  <Reveal open={Boolean(startup.autostart)}>
                    <SubRows>
                      <Row label={t("settings.simple.silentStartLabel")} hint={t("settings.simple.silentStartHint")}>
                        <Switch
                          checked={Boolean(startup.silentStart)}
                          label={t("settings.simple.silentStartLabel")}
                          onChange={(v) => void saveStartup({ autostart: startup.autostart, silentStart: v })}
                        />
                      </Row>
                    </SubRows>
                  </Reveal>
                  {startupMsg && <p role="status" className="py-1 text-xs text-[var(--color-fg-subtle)]">{startupMsg}</p>}
                </Group>

                <DataRootSection />
                <McpIntegrationSection />
              </>
            )}

            {section === "audio" && (
              <>
                <h1 className="text-[18px] font-semibold tracking-tight text-[var(--color-fg)]">{t("settings.simple.section.audio")}</h1>

                <Group title={t("settings.simple.inputDeviceGroup")}>
                  <MicRow />
                  <MicInputLevelRow />
                </Group>

                <Group title={t("settings.micCue.cuesGroup")}>
                  <Row label={t("settings.simple.cueToggle")} hint={t("settings.simple.cueToggleHint")}>
                    <Switch
                      checked={dictPrefs.cueEnabled}
                      label={t("settings.simple.cueToggle")}
                      onChange={(cueEnabled) => void patchDict({ cueEnabled })}
                    />
                  </Row>
                  <Reveal open={dictPrefs.cueEnabled}>
                    <SubRows>
                      <Row label={t("settings.simple.currentCue")}>
                        <span className="text-[13px] text-[var(--color-fg-muted)]">
                          {localizedCueLabel(dictPrefs.cueStart, t)} / {localizedCueLabel(dictPrefs.cueEnd, t)}
                        </span>
                        <Button
                          size="sm"
                          onClick={() => previewCue(dictPrefs.cueStart, "start")}
                        >
                          <Play className="h-3 w-3" aria-hidden />
                          {t("settings.simple.previewCue")}
                        </Button>
                        <Button size="sm" onClick={() => setCueModalOpen(true)}>
                          {t("settings.simple.changeCue")}
                        </Button>
                      </Row>
                    </SubRows>
                  </Reveal>
                </Group>
              </>
            )}

            {section === "about" && (
              <>
                <h1 className="text-[18px] font-semibold tracking-tight text-[var(--color-fg)]">{t("settings.simple.section.about")}</h1>

                <Group title={t("settings.simple.envAndGuideGroup")}>
                  <Row
                    label={t("settings.simple.envRowLabel")}
                    message={
                      setupError
                        ? <span className="text-[var(--color-err)]">{t("settings.setup.checkFailed")}</span>
                        : pendingChecks > 0
                          ? t(pendingChecks === 1 ? "settings.setup.pendingCountOne" : "settings.setup.pendingCountOther", { count: pendingChecks })
                          : t("settings.simple.envAllNormal")
                    }
                  >
                    <span
                      className={cn(
                        "rounded-[var(--radius-xs)] px-1.5 py-0.5 text-[11px]",
                        !setupError && pendingChecks === 0
                          ? "bg-[color-mix(in_srgb,var(--color-ok)_14%,transparent)] text-[var(--color-ok)]"
                          : "bg-[color-mix(in_srgb,var(--color-warn)_16%,transparent)] text-[var(--color-warn)]",
                      )}
                    >
                      {!setupError && pendingChecks === 0 ? t("settings.simple.envAllReadyBadge") : t("settings.setup.statusPending")}
                    </span>
                    <Button size="sm" onClick={() => setEnvOpen(true)}>{t("settings.simple.envViewDetails")}</Button>
                  </Row>
                  <Row label={t("settings.simple.guideRowLabel")}>
                    <Button size="sm" onClick={() => window.dispatchEvent(new Event("sayit-open-setup"))}>
                      {t("settings.setup.rerunGuide")}
                    </Button>
                  </Row>
                </Group>

                <SettingsUpdateSection />

                <Group title={t("settings.simple.appInfoGroup")}>
                  <Row label={`${t("common.brand")}${appVersion ? ` v${appVersion}` : ""}`}>
                    <Button size="sm" onClick={openAbout}>{t("settings.simple.aboutButton")}</Button>
                  </Row>
                </Group>
              </>
            )}
            </div>
          </ScrollFade>
        )}
      </CrossSlide>

      <Modal
        open={cueModalOpen}
        onClose={() => setCueModalOpen(false)}
        title={t("settings.simple.cueModalTitle")}
        className="max-w-2xl"
      >
        <SettingsMicCuePanel showMicControls={false} />
      </Modal>

      <Modal
        open={envOpen}
        onClose={() => {
          setEnvOpen(false);
          void refreshSetup();
        }}
        title={t("settings.setup.envStatus")}
        padded={false}
        className="max-w-xl"
        bodyClassName="py-1"
      >
        <EnvironmentStatus />
      </Modal>
    </div>
  );
}
