import { useEffect, useState } from "react";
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
import { cn } from "@/lib/cn";
import { cueLabel, previewCue } from "@/lib/cues";
import { useCachedQuery } from "@/hooks/useCachedQuery";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useThemeStore, type TonePreference } from "@/store/useThemeStore";
import { useUiStore, type SimpleSettingsSectionKey } from "@/store/useUiStore";
import { MicInputLevelRow } from "@/features/audio/MicControls";
import { MicRow } from "@/views/dictation/DictationSections";
import { ModelsPage } from "@/views/models/ModelsPage";
import { SettingsMicCuePanel } from "@/views/SettingsMicCuePanel";
import { EnvironmentStatus, setupStatusQuery } from "@/views/SettingsSetupPanel";
import { DataRootSection, useStartupSettings } from "@/views/SettingsStartupPanel";
import { SettingsUpdateSection } from "@/views/SettingsUpdateSection";
import { McpIntegrationSection } from "@/views/McpIntegrationSection";

const SECTIONS: Array<{ key: SimpleSettingsSectionKey; label: string; icon: React.ReactNode }> = [
  { key: "general", label: "通用与外观", icon: <LayoutGrid className="h-4 w-4" strokeWidth={1.6} aria-hidden /> },
  { key: "models", label: "模型与服务", icon: <Box className="h-4 w-4" strokeWidth={1.6} aria-hidden /> },
  { key: "audio", label: "麦克风与提示音", icon: <Volume2 className="h-4 w-4" strokeWidth={1.6} aria-hidden /> },
  { key: "about", label: "引导与关于", icon: <Info className="h-4 w-4" strokeWidth={1.6} aria-hidden /> },
];

const ACCENT_PRESETS = [
  { value: "#2563EB", label: "品牌蓝" },
  { value: "#7C3AED", label: "紫罗兰" },
  { value: "#059669", label: "翡翠绿" },
  { value: "#EA580C", label: "暖橙" },
  { value: "#E11D48", label: "玫瑰红" },
] as const;

export function SimpleSettings() {
  const section = useUiStore((s) => s.simpleSettingsSection);
  const setSection = useUiStore((s) => s.setSimpleSettingsSection);
  const [prevSection, setPrevSection] = useState<SimpleSettingsSectionKey>(section);
  const [sectionDir, setSectionDir] = useState<SlideDirection>(0);
  if (section !== prevSection) {
    const prevIdx = SECTIONS.findIndex((item) => item.key === prevSection);
    const nextIdx = SECTIONS.findIndex((item) => item.key === section);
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
        aria-label="简单设置分类"
        className="flex w-[196px] flex-none flex-col gap-0.5 border-r border-[var(--color-line)] px-3 py-4"
      >
        {SECTIONS.map((item) => {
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
                <h1 className="text-[18px] font-semibold tracking-tight text-[var(--color-fg)]">通用与外观</h1>

                <Group title="界面" right={<Button size="sm" variant="text" onClick={resetTheme}>恢复默认</Button>}>
                  <Row
                    label="界面模式"
                    hint="专业模式提供词库、历史记录、应用规则、智能助手与高级调试。"
                  >
                    <Tabs<"simple" | "pro">
                      variant="view"
                      ariaLabel="界面模式"
                      tabs={[
                        { key: "simple", label: "简易模式" },
                        { key: "pro", label: "专业模式" },
                      ]}
                      active={layoutMode}
                      onChange={(mode) => switchLayoutMode(mode)}
                    />
                  </Row>
                  <Row label="外观色调">
                    <Tabs<TonePreference>
                      variant="view"
                      ariaLabel="外观色调"
                      tabs={[
                        { key: "system", label: "跟随系统" },
                        { key: "light", label: "浅色" },
                        { key: "dark", label: "深色" },
                      ]}
                      active={theme.tone}
                      onChange={(tone) => patchTheme({ tone })}
                    />
                  </Row>
                  <Row label="主题色">
                    <div className="flex items-center gap-2">
                      {ACCENT_PRESETS.map((preset) => {
                        const selected = theme.accent.toUpperCase() === preset.value;
                        return (
                          <button
                            key={preset.value}
                            type="button"
                            title={preset.label}
                            aria-label={preset.label}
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
                        label="自定义主题色"
                        className="ml-1 h-6 w-6 p-0.5"
                      />
                    </div>
                  </Row>
                </Group>

                <Group title="启动">
                  <Row label="开机自动启动">
                    <Switch
                      checked={Boolean(startup.autostart)}
                      label="开机自动启动"
                      onChange={(v) => void saveStartup({ autostart: v, silentStart: startup.silentStart })}
                    />
                  </Row>
                  <Reveal open={Boolean(startup.autostart)}>
                    <SubRows>
                      <Row label="静默启动到托盘" hint="开机自启后不弹出主窗口，直接驻留在系统托盘后台运行。">
                        <Switch
                          checked={Boolean(startup.silentStart)}
                          label="静默启动到托盘"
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
                <h1 className="text-[18px] font-semibold tracking-tight text-[var(--color-fg)]">麦克风与提示音</h1>

                <Group title="输入设备">
                  <MicRow />
                  <MicInputLevelRow />
                </Group>

                <Group title="提示音">
                  <Row label="开始与结束提示音" hint="开始和结束语音输入时播放简短提示音。">
                    <Switch
                      checked={dictPrefs.cueEnabled}
                      label="开始与结束提示音"
                      onChange={(cueEnabled) => void patchDict({ cueEnabled })}
                    />
                  </Row>
                  <Reveal open={dictPrefs.cueEnabled}>
                    <SubRows>
                      <Row label="当前音色">
                        <span className="text-[13px] text-[var(--color-fg-muted)]">
                          {cueLabel(dictPrefs.cueStart)} / {cueLabel(dictPrefs.cueEnd)}
                        </span>
                        <Button
                          size="sm"
                          onClick={() => previewCue(dictPrefs.cueStart, "start")}
                        >
                          <Play className="h-3 w-3" aria-hidden />
                          试听
                        </Button>
                        <Button size="sm" onClick={() => setCueModalOpen(true)}>
                          更换音色…
                        </Button>
                      </Row>
                    </SubRows>
                  </Reveal>
                </Group>
              </>
            )}

            {section === "about" && (
              <>
                <h1 className="text-[18px] font-semibold tracking-tight text-[var(--color-fg)]">引导与关于</h1>

                <Group title="环境与引导">
                  <Row
                    label="运行环境状态"
                    message={
                      setupError
                        ? <span className="text-[var(--color-err)]">环境检查失败</span>
                        : pendingChecks > 0
                          ? `${pendingChecks} 项需要处理`
                          : "麦克风、快捷键与运行环境均正常"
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
                      {!setupError && pendingChecks === 0 ? "全部可用" : "待处理"}
                    </span>
                    <Button size="sm" onClick={() => setEnvOpen(true)}>查看详情</Button>
                  </Row>
                  <Row label="新手引导">
                    <Button size="sm" onClick={() => window.dispatchEvent(new Event("sayit-open-setup"))}>
                      重新运行使用引导
                    </Button>
                  </Row>
                </Group>

                <SettingsUpdateSection />

                <Group title="软件信息">
                  <Row label={`说吧!${appVersion ? ` v${appVersion}` : ""}`}>
                    <Button size="sm" onClick={openAbout}>关于说吧!</Button>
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
        title="音频与提示音设置"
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
        title="环境状态"
        padded={false}
        className="max-w-xl"
        bodyClassName="py-1"
      >
        <EnvironmentStatus />
      </Modal>
    </div>
  );
}
