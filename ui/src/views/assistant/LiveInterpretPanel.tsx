import { useEffect, useMemo, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { BookOpen, Copy, Radio, Square, Trash2, Upload, Volume2, VolumeX } from "lucide-react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Group, Reveal, Row, ROW_CONTROL_W, SubRows } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Input, Select } from "@/components/ui/Input";
import { InputAffixButton } from "@/components/ui/InputAffixButton";
import { Modal } from "@/components/ui/Modal";
import { SecretInput } from "@/components/ui/SecretInput";
import { Switch } from "@/components/ui/Switch";
import { Tooltip } from "@/components/ui/Tooltip";
import { catalogModels } from "@/features/asr/modelRegistry";
import { ModelPicker } from "@/features/models/ModelPicker";
import { useInUsagePage, useOfferedLiveInterpretOptions, useUsageIssue } from "@/features/models/usage";
import { useT } from "@/i18n";
import { localizeModelLabel, localizeProviderName } from "@/i18n/catalog";
import { isWindows } from "@/lib/platform";
import { CMD, EVT, cmd, on } from "@/lib/tauri";
import { cn } from "@/lib/cn";
import { useExecutionModeStore } from "@/store/useExecutionModeStore";
import { useLiveInterpretStore,
  type LiveInterpretAudioOutputMode,
  type LiveInterpretStateSnapshot,
  type LiveInterpretVoiceMode,
} from "@/store/useLiveInterpretStore";
import { useLocaleStore } from "@/store/useLocaleStore";
import {
  useSubtitleStore,
  type SubtitleOutputMode,
  type SubtitleTranslationLayout,
} from "@/store/useSubtitleStore";
import { notify, notifyError } from "@/store/useToastStore";
import { useUiStore } from "@/store/useUiStore";
import { LiveInterpretGuideModal } from "./LiveInterpretGuideModal";

type LiveInterpretExportKind = "bundle" | "srt" | "audio" | "text";
type LiveInterpretTimelineMode = "compact" | "realtime";
type LiveInterpretTextMode = "bilingual" | "translationOnly";

interface LiveInterpretExportResult {
  files: string[];
  turnCount: number;
  durationMs: number;
}

function formatDurationMs(ms: number): string {
  const totalSec = Math.max(0, Math.round(ms / 1000));
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec % 60;
  return `${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
}

function buildDefaultExportStem(): string {
  const now = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `live-interpret-${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}`;
}

interface AudioDeviceList {
  inputs: Array<{ name: string; isDefault: boolean }>;
  outputs: Array<{ name: string; isDefault: boolean }>;
}

interface ObsInterpretAudioStatus {
  ready: boolean;
  connected: boolean;
  url: string;
  installed: boolean;
  sourceName?: string;
  error?: string;
}

interface ObsConnectionStatus {
  obsVersion: string;
  browserSourceAvailable: boolean;
  scenes: { name: string }[];
}

/** 百炼 qwen3.8-livetranslate-flash-realtime 支持语音输出的 29 种语种（高频置顶）。 */
const LIVE_INTERPRET_TARGET_LANGUAGES: Array<{ value: string; zh: string; en: string }> = [
  { value: "en", zh: "英语 (English)", en: "English" },
  { value: "zh", zh: "中文 (简体/普通话)", en: "Chinese (Mandarin)" },
  { value: "ja", zh: "日语 (日本語)", en: "Japanese" },
  { value: "ko", zh: "韩语 (한국어)", en: "Korean" },
  { value: "fr", zh: "法语 (Français)", en: "French" },
  { value: "de", zh: "德语 (Deutsch)", en: "German" },
  { value: "es", zh: "西班牙语 (Español)", en: "Spanish" },
  { value: "pt", zh: "葡萄牙语 (Português)", en: "Portuguese" },
  { value: "ru", zh: "俄语 (Русский)", en: "Russian" },
  { value: "it", zh: "意大利语 (Italiano)", en: "Italian" },
  { value: "ar", zh: "阿拉伯语 (العربية)", en: "Arabic" },
  { value: "th", zh: "泰语 (ไทย)", en: "Thai" },
  { value: "vi", zh: "越南语 (Tiếng Việt)", en: "Vietnamese" },
  { value: "id", zh: "印度尼西亚语", en: "Indonesian" },
  { value: "ms", zh: "马来语", en: "Malay" },
  { value: "hi", zh: "印地语", en: "Hindi" },
  { value: "tr", zh: "土耳其语", en: "Turkish" },
  { value: "nl", zh: "荷兰语", en: "Dutch" },
  { value: "pl", zh: "波兰语", en: "Polish" },
  { value: "sv", zh: "瑞典语", en: "Swedish" },
  { value: "nb", zh: "挪威语", en: "Norwegian" },
  { value: "da", zh: "丹麦语", en: "Danish" },
  { value: "fi", zh: "芬兰语", en: "Finnish" },
  { value: "cs", zh: "捷克语", en: "Czech" },
  { value: "he", zh: "希伯来语", en: "Hebrew" },
  { value: "fa", zh: "波斯语", en: "Persian" },
  { value: "ur", zh: "乌尔都语", en: "Urdu" },
  { value: "is", zh: "冰岛语", en: "Icelandic" },
  { value: "fil", zh: "菲律宾语", en: "Filipino" },
];

const PRESET_VOICES = [
  { value: "Tina", label: "Tina" },
  { value: "Cherry", label: "Cherry" },
  { value: "Nofish", label: "Nofish" },
  { value: "Jada", label: "Jada" },
  { value: "Dylan", label: "Dylan" },
  { value: "Sunny", label: "Sunny" },
];

/** 订阅后端实时同传状态、插件模型列表与 OBS 译音源状态。 */
export function useLiveInterpretSync() {
  const setRuntime = useLiveInterpretStore((s) => s.setRuntime);
  const refreshModels = useLiveInterpretStore((s) => s.refreshModels);
  const refreshRuntime = useLiveInterpretStore((s) => s.refreshRuntime);

  useEffect(() => {
    void refreshModels();
    void refreshRuntime();
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    void on<LiveInterpretStateSnapshot>(EVT.liveInterpretState, (snapshot) => {
      if (!disposed) setRuntime(snapshot);
    }).then((stop) => {
      if (disposed) stop();
      else unlisteners.push(stop);
    });
    void on(EVT.pluginRegistryChanged, () => {
      if (!disposed) void refreshModels();
    }).then((stop) => {
      if (disposed) stop();
      else unlisteners.push(stop);
    });
    return () => {
      disposed = true;
      unlisteners.forEach((stop) => stop());
    };
  }, [setRuntime, refreshModels, refreshRuntime]);
}

export function LiveInterpretRunButton({ size }: { size?: "sm" }) {
  const t = useT();
  const prefs = useLiveInterpretStore((s) => s.prefs);
  const runtime = useLiveInterpretStore((s) => s.runtime);
  const models = useLiveInterpretStore((s) => s.models);
  const [busy, setBusy] = useState(false);

  const running = runtime.phase === "running" || runtime.phase === "starting" || runtime.phase === "stopping";
  const disabled = busy || (!running && models.length === 0);

  const toggle = async () => {
    setBusy(true);
    try {
      const next = await cmd<LiveInterpretStateSnapshot>(CMD.toggleLiveInterpret, { prefs });
      useLiveInterpretStore.getState().setRuntime(next);
    } catch (reason) {
      notifyError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Button
      size={size}
      variant={running ? "danger" : "primary"}
      disabled={disabled}
      onClick={() => void toggle()}
    >
      {running ? <Square className="h-3.5 w-3.5" aria-hidden /> : <Radio className="h-3.5 w-3.5" aria-hidden />}
      {runtime.phase === "starting"
        ? t("assistant.liveInterpret.starting")
        : runtime.phase === "stopping"
          ? t("assistant.liveInterpret.stopping")
          : running
            ? t("assistant.liveInterpret.stop")
            : t("assistant.liveInterpret.start")}
    </Button>
  );
}

function ObsInterpretAudioModal({
  open,
  onClose,
  status,
  onStatusChange,
}: {
  open: boolean;
  onClose: () => void;
  status: ObsInterpretAudioStatus;
  onStatusChange: (next: ObsInterpretAudioStatus) => void;
}) {
  const t = useT();
  const [host, setHost] = useState("127.0.0.1");
  const [port, setPort] = useState("4455");
  const [password, setPassword] = useState("");
  const [hasSavedPassword, setHasSavedPassword] = useState(false);
  const [passwordDirty, setPasswordDirty] = useState(false);
  const [connection, setConnection] = useState<ObsConnectionStatus | null>(null);
  const [sceneName, setSceneName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    setPassword("");
    setPasswordDirty(false);
    setError("");
    if (!open) return;
    void cmd<{ host: string; port: number; hasPassword: boolean }>(CMD.getObsConnectionSettings)
      .then((saved) => {
        setHost(saved.host || "127.0.0.1");
        setPort(String(saved.port || 4455));
        setHasSavedPassword(saved.hasPassword);
      })
      .catch(() => undefined);
  }, [open]);

  const connectionArgs = () => ({
    host: host.trim() || "127.0.0.1",
    port: Math.max(1, Math.min(65535, Number(port) || 4455)),
    ...(passwordDirty ? { password } : {}),
  });

  const connect = async () => {
    setBusy(true);
    setError("");
    try {
      const next = await cmd<ObsConnectionStatus>(CMD.connectObs, { request: connectionArgs() });
      setConnection(next);
      setSceneName((curr) => curr || next.scenes[0]?.name || "");
      notify(t("subtitles.obs.connected", { version: next.obsVersion }));
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  const install = async () => {
    if (!sceneName) {
      setError(t("subtitles.obs.selectSceneFirst"));
      return;
    }
    setBusy(true);
    setError("");
    try {
      const next = await cmd<ObsInterpretAudioStatus>(CMD.installObsInterpretAudio, {
        request: { ...connectionArgs(), sceneName },
      });
      onStatusChange(next);
      notify(t("assistant.liveInterpret.obsInstalledNotice"));
      onClose();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  const uninstall = async () => {
    setBusy(true);
    setError("");
    try {
      const next = await cmd<ObsInterpretAudioStatus>(CMD.uninstallObsInterpretAudio, {
        request: connectionArgs(),
      });
      onStatusChange(next);
      notify(t("assistant.liveInterpret.obsUninstalledNotice"));
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={t("assistant.liveInterpret.obsModalTitle")}
      className="max-w-[480px]"
      footer={
        <>
          <Button size="sm" onClick={onClose}>{t("models.common.close")}</Button>
          {status.installed && (
            <Button size="sm" variant="danger" disabled={busy} onClick={() => void uninstall()}>
              {t("assistant.liveInterpret.obsUninstall")}
            </Button>
          )}
          <Button size="sm" variant="primary" disabled={busy || !connection} onClick={() => void install()}>
            {status.installed ? t("assistant.liveInterpret.obsReinstall") : t("assistant.liveInterpret.obsInstall")}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <p className="text-[12.5px] leading-relaxed text-[var(--color-fg-muted)]">
          {t("assistant.liveInterpret.obsModalDesc")}
        </p>
        <Group>
          <Row label={t("assistant.liveInterpret.obsHost")}>
            <Input className={ROW_CONTROL_W} value={host} onChange={(e) => setHost(e.target.value)} />
          </Row>
          <Row label={t("assistant.liveInterpret.obsPort")}>
            <Input className={ROW_CONTROL_W} value={port} onChange={(e) => setPort(e.target.value)} />
          </Row>
          <Row label={t("assistant.liveInterpret.obsPassword")}>
            <div className={ROW_CONTROL_W}>
              <SecretInput
                draftValue={password}
                hasStoredValue={hasSavedPassword && !passwordDirty}
                onDraftChange={(value) => {
                  setPassword(value);
                  setPasswordDirty(true);
                }}
              />
            </div>
          </Row>
          <Row label={t("assistant.liveInterpret.obsConnectRow")}>
            <Button size="sm" disabled={busy} onClick={() => void connect()}>
              {connection ? t("assistant.liveInterpret.obsReconnect") : t("assistant.liveInterpret.obsConnect")}
            </Button>
          </Row>
          {connection && (
            <Row label={t("assistant.liveInterpret.obsScene")}>
              <Select
                className={ROW_CONTROL_W}
                value={sceneName}
                onChange={(e) => setSceneName(e.target.value)}
              >
                {connection.scenes.map((scene) => (
                  <option key={scene.name} value={scene.name}>{scene.name}</option>
                ))}
              </Select>
            </Row>
          )}
        </Group>
        {error && <p role="alert" className="text-xs text-[var(--color-err)]">{error}</p>}
      </div>
    </Modal>
  );
}

/** 同声传译模型选择行：复用全站统一的 ModelPicker、价格与供应商显示开关，供「用途」页与同传页共用。 */
export function LiveInterpretModelRow({
  disabled = false,
  label,
  hint,
}: {
  disabled?: boolean;
  label?: string;
  hint?: string;
} = {}) {
  const t = useT();
  const inUsagePage = useInUsagePage();
  const prefs = useLiveInterpretStore((s) => s.prefs);
  const models = useLiveInterpretStore((s) => s.models);
  const patch = useLiveInterpretStore((s) => s.patch);
  const executionMode = useExecutionModeStore((s) => s.mode);
  const catalogEntries = catalogModels().filter((model) => model.category === "liveInterpret");
  const activeValue = prefs.model || catalogEntries[0]?.id || models[0]?.id || "";
  const offeredOptions = useOfferedLiveInterpretOptions(activeValue);
  const selectedCatalog = catalogEntries.find((model) => model.id === activeValue);
  const selectedPluginModel = models.find((model) => model.id === activeValue);
  const hostProviderId =
    selectedCatalog?.credentialProviderId
    || selectedCatalog?.providerId
    || selectedPluginModel?.credentialProviderId
    || selectedPluginModel?.providerId;
  const fallbackLabel = selectedCatalog
    ? localizeModelLabel(selectedCatalog.id, selectedCatalog.label)
    : selectedPluginModel?.label;
  const issue = useUsageIssue(hostProviderId, Boolean(selectedCatalog || selectedPluginModel));
  const controlId = inUsagePage ? "usage-live-interpret-model" : "live-interpret-model";
  const resolvedHint = hint ?? (
    hostProviderId && (selectedCatalog?.credentialProviderId || selectedPluginModel?.credentialProviderId)
      ? t("assistant.liveInterpret.sharedKeyHint", {
          provider: localizeProviderName(hostProviderId, hostProviderId),
        })
      : undefined
  );

  return (
    <Row
      label={label ?? t("assistant.liveInterpret.modelLabel")}
      controlId={controlId}
      hint={resolvedHint}
      message={issue}
    >
      <div className={ROW_CONTROL_W}>
        <ModelPicker
          id={controlId}
          value={activeValue}
          options={offeredOptions}
          fallbackLabel={fallbackLabel}
          panelLabel={t("assistant.liveInterpret.selectModelPanel")}
          disabled={disabled || executionMode === "local"}
          onChange={(next) => void patch({ model: next })}
        />
      </div>
    </Row>
  );
}

export function LiveInterpretControls({ simple = false }: { simple?: boolean } = {}) {
  const t = useT();
  useLiveInterpretSync();
  const prefs = useLiveInterpretStore((s) => s.prefs);
  const runtime = useLiveInterpretStore((s) => s.runtime);
  const models = useLiveInterpretStore((s) => s.models);
  const modelsLoaded = useLiveInterpretStore((s) => s.modelsLoaded);
  const patch = useLiveInterpretStore((s) => s.patch);
  const guideOpen = useLiveInterpretStore((s) => s.guideOpen);
  const setGuideOpen = useLiveInterpretStore((s) => s.setGuideOpen);
  const locale = useLocaleStore((s) => s.locale);
  const openModels = useUiStore((s) => s.openModels);
  const setView = useUiStore((s) => s.setView);
  const setSubtitleNode = useUiStore((s) => s.setSubtitleNode);
  const setSimpleSubtitleTab = useUiStore((s) => s.setSimpleSubtitleTab);
  const subtitlePrefs = useSubtitleStore((s) => s.prefs);
  const patchSubtitle = useSubtitleStore((s) => s.patch);

  const [devices, setDevices] = useState<AudioDeviceList>({ inputs: [], outputs: [] });
  const [obsAudio, setObsAudio] = useState<ObsInterpretAudioStatus>({
    ready: false,
    connected: false,
    url: "",
    installed: false,
  });
  const [obsModalOpen, setObsModalOpen] = useState(false);

  const running = runtime.phase === "running" || runtime.phase === "starting" || runtime.phase === "stopping";
  const audioOutputEnabled = prefs.audioOutputMode !== "none";
  const needsObsAudio = prefs.audioOutputMode === "obsAudio" || prefs.audioOutputMode === "both";
  const needsDeviceAudio = prefs.audioOutputMode === "device" || prefs.audioOutputMode === "both";

  useEffect(() => {
    void cmd<AudioDeviceList>(CMD.listAudioDevices).then(setDevices).catch(() => undefined);
  }, []);

  useEffect(() => {
    if (!needsObsAudio) return;
    const loadObsAudio = () => {
      void cmd<ObsInterpretAudioStatus>(CMD.getObsInterpretAudioStatus).then(setObsAudio).catch(() => undefined);
    };
    loadObsAudio();
    const timer = window.setInterval(loadObsAudio, 2500);
    return () => window.clearInterval(timer);
  }, [needsObsAudio]);

  const languageOptions = useMemo(() => {
    const isEn = locale === "en";
    return LIVE_INTERPRET_TARGET_LANGUAGES.map((item) => ({
      value: item.value,
      label: isEn ? item.en : item.zh,
    }));
  }, [locale]);

  const inputSourceOptions = useMemo(() => [
    { value: "mic:default", label: t("assistant.liveInterpret.source.defaultMic") },
    ...devices.inputs.map((dev) => ({ value: `mic:${dev.name}`, label: dev.name })),
    { value: "system:default", label: t("assistant.liveInterpret.source.systemAudio") },
  ], [devices.inputs, t]);

  const outputDeviceOptions = useMemo(() => [
    { value: "default", label: t("assistant.liveInterpret.output.defaultDevice") },
    ...devices.outputs.map((dev) => ({ value: dev.name, label: dev.name })),
  ], [devices.outputs, t]);

  const voiceModeOptions: Array<{ value: LiveInterpretVoiceMode; label: string }> = [
    { value: "once", label: t("assistant.liveInterpret.voiceMode.once") },
    { value: "always", label: t("assistant.liveInterpret.voiceMode.always") },
    { value: "preset", label: t("assistant.liveInterpret.voiceMode.preset") },
  ];

  const outputModeOptions: Array<{ value: LiveInterpretAudioOutputMode; label: string }> = [
    { value: "obsAudio", label: t("assistant.liveInterpret.audioOutput.obsAudio") },
    { value: "device", label: t("assistant.liveInterpret.audioOutput.device") },
    { value: "both", label: t("assistant.liveInterpret.audioOutput.both") },
    { value: "none", label: t("assistant.liveInterpret.audioOutput.none") },
  ];

  const copyObsAudioUrl = async () => {
    if (!obsAudio.url) return;
    try {
      await navigator.clipboard.writeText(obsAudio.url);
      notify(t("assistant.liveInterpret.obsUrlCopied"));
    } catch {
      notifyError(t("assistant.liveInterpret.obsUrlCopyFailed"));
    }
  };

  const openSubtitleOutput = () => {
    if (simple) {
      setSimpleSubtitleTab("live");
    } else {
      setSubtitleNode("output");
    }
    setView("subtitles");
  };

  const subtitleOutputOptions: Array<{ value: SubtitleOutputMode; label: string }> = [
    { value: "desktop", label: t("assistant.liveInterpret.subtitleModeDesktop") },
    { value: "obs", label: t("assistant.liveInterpret.subtitleModeObs") },
    ...(isWindows
      ? [{ value: "spout2" as const, label: t("assistant.liveInterpret.subtitleModeSpout2") }]
      : []),
  ];

  const subtitleLayoutOptions: Array<{ value: SubtitleTranslationLayout; label: string }> = [
    { value: "bilingual", label: t("assistant.liveInterpret.subtitleLayoutBilingual") },
    { value: "translationOnly", label: t("assistant.liveInterpret.subtitleLayoutTranslationOnly") },
  ];

  const subtitleModeLabel = subtitlePrefs.outputMode === "spout2"
    ? t("assistant.liveInterpret.subtitleModeSpout2")
    : subtitlePrefs.outputMode === "obs"
      ? t("assistant.liveInterpret.subtitleModeObs")
      : t("assistant.liveInterpret.subtitleModeDesktop");

  return (
    <>
      {modelsLoaded && models.length === 0 ? (
        <div className="space-y-4 py-1">
          <div className="rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-surface)] p-4">
            <p className="text-[13.5px] font-medium text-[var(--color-fg)]">
              {t("assistant.liveInterpret.pluginRequiredTitle")}
            </p>
            <p className="mt-1.5 text-[12.5px] leading-relaxed text-[var(--color-fg-muted)]">
              {t("assistant.liveInterpret.pluginRequiredDesc")}
            </p>
            <div className="mt-3.5 flex flex-wrap items-center gap-2">
              <Button size="sm" variant="primary" onClick={() => openModels("plugins")}>
                {t("assistant.liveInterpret.openPluginManager")}
              </Button>
              <Button size="sm" onClick={() => setGuideOpen(true)}>
                <BookOpen className="h-3.5 w-3.5" aria-hidden />
                {t("assistant.liveInterpret.openGuide")}
              </Button>
            </div>
          </div>
        </div>
      ) : (
        <div className={cn("flex flex-col", simple ? "gap-5" : "gap-7")}>
          {simple && (
            <div className="flex items-center justify-between gap-2">
              <LiveInterpretRunButton size="sm" />
              <Button size="sm" variant="text" onClick={() => setGuideOpen(true)}>
                <BookOpen className="h-3.5 w-3.5" aria-hidden />
                {t("assistant.liveInterpret.openGuide")}
              </Button>
            </div>
          )}

          {runtime.error && (
            <p role="alert" className="rounded-[var(--radius-md)] bg-[color-mix(in_srgb,var(--color-err)_10%,transparent)] px-3 py-2 text-xs text-[var(--color-err)]">
              {runtime.error}
            </p>
          )}

          <Group title={t("assistant.liveInterpret.groupBasic")}>
            <LiveInterpretModelRow disabled={running} />
            <Row label={t("assistant.liveInterpret.inputSourceLabel")}>
              <Select
                className={ROW_CONTROL_W}
                disabled={running}
                value={prefs.source}
                onChange={(e) => void patch({ source: e.target.value })}
              >
                {inputSourceOptions.map((item) => (
                  <option key={item.value} value={item.value}>{item.label}</option>
                ))}
              </Select>
            </Row>
            <Row label={t("assistant.liveInterpret.targetLanguageLabel")}>
              <Select
                className={ROW_CONTROL_W}
                searchable
                disabled={running}
                value={prefs.targetLanguage}
                onChange={(e) => void patch({ targetLanguage: e.target.value })}
              >
                {languageOptions.map((item) => (
                  <option key={item.value} value={item.value}>{item.label}</option>
                ))}
              </Select>
            </Row>
            <Reveal open={audioOutputEnabled}>
              <SubRows>
                <Row
                  label={t("assistant.liveInterpret.voiceModeLabel")}
                  hint={t("assistant.liveInterpret.voiceModeHint")}
                >
                  <Select
                    className={ROW_CONTROL_W}
                    disabled={running}
                    value={prefs.voiceMode}
                    onChange={(e) => void patch({ voiceMode: e.target.value as LiveInterpretVoiceMode })}
                  >
                    {voiceModeOptions.map((item) => (
                      <option key={item.value} value={item.value}>{item.label}</option>
                    ))}
                  </Select>
                </Row>
                <Reveal open={prefs.voiceMode === "preset"}>
                  <Row label={t("assistant.liveInterpret.presetVoiceLabel")}>
                    <Select
                      className={ROW_CONTROL_W}
                      disabled={running}
                      value={prefs.presetVoice}
                      onChange={(e) => void patch({ presetVoice: e.target.value })}
                    >
                      {PRESET_VOICES.map((item) => (
                        <option key={item.value} value={item.value}>{item.label}</option>
                      ))}
                    </Select>
                  </Row>
                </Reveal>
              </SubRows>
            </Reveal>
          </Group>

          <Group title={t("assistant.liveInterpret.groupAudioOutput")}>
            <Row
              label={t("assistant.liveInterpret.audioOutputModeLabel")}
              hint={t("assistant.liveInterpret.audioOutputModeHint")}
            >
              <Select
                className={ROW_CONTROL_W}
                disabled={running}
                value={prefs.audioOutputMode}
                onChange={(e) => void patch({ audioOutputMode: e.target.value as LiveInterpretAudioOutputMode })}
              >
                {outputModeOptions.map((item) => (
                  <option key={item.value} value={item.value}>{item.label}</option>
                ))}
              </Select>
            </Row>

            <Reveal open={needsObsAudio}>
              <Row
                label={t("assistant.liveInterpret.obsSourceLabel")}
                hint={t("assistant.liveInterpret.obsSourceHint")}
              >
                <div className="flex items-center gap-2">
                  <span
                    className={cn(
                      "text-xs",
                      obsAudio.connected ? "text-[var(--color-ok)]" : "text-[var(--color-fg-subtle)]",
                    )}
                  >
                    {obsAudio.connected
                      ? t("assistant.liveInterpret.obsConnected")
                      : obsAudio.installed
                        ? t("assistant.liveInterpret.obsWaiting")
                        : t("assistant.liveInterpret.obsNotInstalled")}
                  </span>
                  <Button size="sm" variant="text" onClick={() => setObsModalOpen(true)}>
                    {obsAudio.installed ? t("assistant.liveInterpret.obsManage") : t("assistant.liveInterpret.obsInstallShort")}
                  </Button>
                </div>
              </Row>
              {obsAudio.url && (
                <Row label={t("assistant.liveInterpret.obsUrlLabel")}>
                  <div className={cn("relative", ROW_CONTROL_W)}>
                    <Input className="pr-10" readOnly value={obsAudio.url} />
                    <InputAffixButton label={t("assistant.liveInterpret.copyObsUrl")} onClick={() => void copyObsAudioUrl()}>
                      <Copy className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                    </InputAffixButton>
                  </div>
                </Row>
              )}
            </Reveal>

            <Reveal open={needsDeviceAudio}>
              <Row
                label={t("assistant.liveInterpret.outputDeviceLabel")}
                hint={t("assistant.liveInterpret.outputDeviceHint")}
              >
                <Select
                  className={ROW_CONTROL_W}
                  disabled={running}
                  value={prefs.outputDevice}
                  onChange={(e) => void patch({ outputDevice: e.target.value })}
                >
                  {outputDeviceOptions.map((item) => (
                    <option key={item.value} value={item.value}>{item.label}</option>
                  ))}
                </Select>
              </Row>
            </Reveal>

            <Reveal open={audioOutputEnabled}>
              <SubRows>
                <Row
                  label={t("assistant.liveInterpret.monitorLabel")}
                  hint={t("assistant.liveInterpret.monitorHint")}
                >
                  <Switch
                    disabled={running}
                    checked={prefs.monitorEnabled}
                    onChange={(checked) => void patch({ monitorEnabled: checked })}
                  />
                </Row>
                <Reveal open={prefs.monitorEnabled}>
                  <Row label={t("assistant.liveInterpret.monitorDeviceLabel")}>
                    <Select
                      className={ROW_CONTROL_W}
                      disabled={running}
                      value={prefs.monitorDevice}
                      onChange={(e) => void patch({ monitorDevice: e.target.value })}
                    >
                      {outputDeviceOptions.map((item) => (
                        <option key={item.value} value={item.value}>{item.label}</option>
                      ))}
                    </Select>
                  </Row>
                </Reveal>
              </SubRows>
            </Reveal>
          </Group>

          <Group title={t("assistant.liveInterpret.groupCaptions")}>
            <Row
              label={t("assistant.liveInterpret.subtitleSyncLabel")}
              hint={t("assistant.liveInterpret.subtitleSyncHint", { mode: subtitleModeLabel })}
            >
              <Switch
                disabled={running}
                checked={prefs.subtitleSyncEnabled}
                onChange={(checked) => void patch({ subtitleSyncEnabled: checked })}
              />
            </Row>
            <Reveal open={prefs.subtitleSyncEnabled}>
              <Row
                label={t("assistant.liveInterpret.subtitleOutputModeLabel")}
                hint={t("assistant.liveInterpret.subtitleOutputModeHint")}
              >
                <Select
                  className={ROW_CONTROL_W}
                  value={subtitlePrefs.outputMode}
                  onChange={(e) => patchSubtitle({ outputMode: e.target.value as SubtitleOutputMode })}
                >
                  {subtitleOutputOptions.map((item) => (
                    <option key={item.value} value={item.value}>{item.label}</option>
                  ))}
                </Select>
              </Row>
              <Row label={t("assistant.liveInterpret.subtitleLayoutLabel")}>
                <Select
                  className={ROW_CONTROL_W}
                  value={subtitlePrefs.translationLayout}
                  onChange={(e) =>
                    patchSubtitle({ translationLayout: e.target.value as SubtitleTranslationLayout })
                  }
                >
                  {subtitleLayoutOptions.map((item) => (
                    <option key={item.value} value={item.value}>{item.label}</option>
                  ))}
                </Select>
              </Row>
              <Row
                label={t("assistant.liveInterpret.subtitleStyleRowLabel")}
                hint={t("assistant.liveInterpret.subtitleStyleRowHint")}
              >
                <Button size="sm" variant="text" onClick={openSubtitleOutput}>
                  {t("assistant.liveInterpret.openSubtitleSettings")}
                </Button>
              </Row>
            </Reveal>
          </Group>
        </div>
      )}

      <LiveInterpretGuideModal open={guideOpen} onClose={() => setGuideOpen(false)} />
      <ObsInterpretAudioModal
        open={obsModalOpen}
        onClose={() => setObsModalOpen(false)}
        status={obsAudio}
        onStatusChange={setObsAudio}
      />
    </>
  );
}

function LiveInterpretExportModal({
  open,
  onClose,
  turnCount,
  hasAudio,
  audioMs,
}: {
  open: boolean;
  onClose: () => void;
  turnCount: number;
  hasAudio: boolean;
  audioMs: number;
}) {
  const t = useT();
  const [kind, setKind] = useState<LiveInterpretExportKind>("bundle");
  const [timelineMode, setTimelineMode] = useState<LiveInterpretTimelineMode>("compact");
  const [textMode, setTextMode] = useState<LiveInterpretTextMode>("bilingual");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (open && !hasAudio && kind === "audio") {
      setKind("bundle");
    }
  }, [open, hasAudio, kind]);

  const handleExport = async () => {
    setBusy(true);
    try {
      const stem = buildDefaultExportStem();
      const dialogConfig =
        kind === "srt" || (kind === "bundle" && !hasAudio)
          ? {
              defaultPath: `${stem}.srt`,
              filters: [{ name: "SRT", extensions: ["srt"] }],
            }
          : kind === "text"
            ? {
                defaultPath: `${stem}.txt`,
                filters: [{ name: "Text", extensions: ["txt"] }],
              }
            : {
                defaultPath: `${stem}.wav`,
                filters: [{ name: "WAV", extensions: ["wav"] }],
              };

      const targetPath = await save({
        title: t("assistant.liveInterpret.exportModalTitle"),
        defaultPath: dialogConfig.defaultPath,
        filters: dialogConfig.filters,
      });
      if (!targetPath) return;

      const result = await cmd<LiveInterpretExportResult>(CMD.exportLiveInterpretRecording, {
        request: {
          kind,
          timelineMode,
          textMode,
          targetPath,
        },
      });
      notify(t("assistant.liveInterpret.exportSuccess", { count: result.files.length }));
      onClose();
    } catch (reason) {
      notifyError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={t("assistant.liveInterpret.exportModalTitle")}
      className="max-w-[460px]"
      footer={
        <>
          <Button size="sm" onClick={onClose} disabled={busy}>
            {t("models.common.close")}
          </Button>
          <Button size="sm" variant="primary" disabled={busy || turnCount === 0} onClick={() => void handleExport()}>
            {busy ? t("assistant.liveInterpret.exporting") : t("assistant.liveInterpret.exportConfirm")}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <p className="text-[12.5px] leading-relaxed text-[var(--color-fg-muted)]">
          {hasAudio
            ? t("assistant.liveInterpret.exportSummaryWithAudio", {
                count: turnCount,
                duration: formatDurationMs(audioMs),
              })
            : t("assistant.liveInterpret.exportSummaryTextOnly", { count: turnCount })}
        </p>
        <Group>
          <Row
            label={t("assistant.liveInterpret.exportKindLabel")}
            hint={kind === "bundle" ? t("assistant.liveInterpret.exportKindBundleHint") : undefined}
          >
            <Select
              className={ROW_CONTROL_W}
              value={kind}
              onChange={(e) => setKind(e.target.value as LiveInterpretExportKind)}
            >
              <option value="bundle">{t("assistant.liveInterpret.exportKind.bundle")}</option>
              <option value="srt">{t("assistant.liveInterpret.exportKind.srt")}</option>
              <option value="audio" disabled={!hasAudio}>
                {t("assistant.liveInterpret.exportKind.audio")}
              </option>
              <option value="text">{t("assistant.liveInterpret.exportKind.text")}</option>
            </Select>
          </Row>
          <Reveal open={kind !== "text"}>
            <Row
              label={t("assistant.liveInterpret.exportTimelineLabel")}
              hint={
                timelineMode === "compact"
                  ? t("assistant.liveInterpret.exportTimelineCompactHint")
                  : t("assistant.liveInterpret.exportTimelineRealtimeHint")
              }
            >
              <Select
                className={ROW_CONTROL_W}
                value={timelineMode}
                onChange={(e) => setTimelineMode(e.target.value as LiveInterpretTimelineMode)}
              >
                <option value="compact">{t("assistant.liveInterpret.exportTimeline.compact")}</option>
                <option value="realtime">{t("assistant.liveInterpret.exportTimeline.realtime")}</option>
              </Select>
            </Row>
          </Reveal>
          <Reveal open={kind !== "audio"}>
            <Row label={t("assistant.liveInterpret.exportTextModeLabel")}>
              <Select
                className={ROW_CONTROL_W}
                value={textMode}
                onChange={(e) => setTextMode(e.target.value as LiveInterpretTextMode)}
              >
                <option value="bilingual">{t("assistant.liveInterpret.subtitleLayoutBilingual")}</option>
                <option value="translationOnly">{t("assistant.liveInterpret.subtitleLayoutTranslationOnly")}</option>
              </Select>
            </Row>
          </Reveal>
        </Group>
      </div>
    </Modal>
  );
}

export function LiveInterpretStage({ compact = false }: { compact?: boolean } = {}) {
  const t = useT();
  const runtime = useLiveInterpretStore((s) => s.runtime);
  const prefs = useLiveInterpretStore((s) => s.prefs);
  const setRuntime = useLiveInterpretStore((s) => s.setRuntime);
  const [exportOpen, setExportOpen] = useState(false);

  const running = runtime.phase === "running" || runtime.phase === "starting" || runtime.phase === "stopping";
  const hasContent = Boolean(runtime.originalText || runtime.translationText || runtime.history.length > 0);
  const recordedCount = runtime.recordedTurnCount || runtime.history.length;
  const canExport = !running && recordedCount > 0;
  const canClear = !running && hasContent;

  const handleCopyAll = async () => {
    const blocks: string[] = [];
    for (const item of runtime.history) {
      const lines = [item.original.trim(), item.translation.trim()].filter(Boolean);
      if (lines.length > 0) blocks.push(lines.join("\n"));
    }
    const liveLines = [runtime.originalText.trim(), runtime.translationText.trim()].filter(Boolean);
    if (liveLines.length > 0) blocks.push(liveLines.join("\n"));
    if (blocks.length === 0) return;
    try {
      await navigator.clipboard.writeText(blocks.join("\n\n"));
      notify(t("assistant.liveInterpret.copiedTranscript"));
    } catch {
      notifyError(t("assistant.liveInterpret.copyTranscriptFailed"));
    }
  };

  const handleClear = async () => {
    try {
      const next = await cmd<LiveInterpretStateSnapshot>(CMD.clearLiveInterpretHistory);
      setRuntime(next);
      notify(t("assistant.liveInterpret.clearedHistory"));
    } catch (reason) {
      notifyError(String(reason));
    }
  };

  return (
    <>
      <div
        className={cn(
          "flex w-full flex-col rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-surface)]",
          compact ? "p-4" : "max-w-[620px] p-5",
        )}
      >
        <div className="flex items-center justify-between gap-2 pb-3 border-b border-[var(--color-line)]">
          <div className="flex min-w-0 items-center gap-2 text-[13px] font-medium text-[var(--color-fg)]">
            <span
              className={cn(
                "h-2 w-2 shrink-0 rounded-full",
                running ? "bg-[var(--color-ok)]" : runtime.phase === "failed" ? "bg-[var(--color-err)]" : "bg-[var(--color-fg-faint)]",
              )}
              aria-hidden
            />
            <span className="truncate">
              {running
                ? t("assistant.liveInterpret.stageRunning")
                : t("assistant.liveInterpret.stageIdle")}
            </span>
            {recordedCount > 0 && (
              <span className="shrink-0 text-xs font-normal text-[var(--color-fg-subtle)]">
                · {t("assistant.liveInterpret.stageMetaCount", { count: recordedCount })}
                {runtime.hasAudio ? ` · ${formatDurationMs(runtime.recordedAudioMs)}` : ""}
              </span>
            )}
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            <div className="mr-1 flex items-center gap-1.5 text-xs text-[var(--color-fg-subtle)]">
              {prefs.audioOutputMode === "none" ? (
                <VolumeX className="h-3.5 w-3.5" aria-hidden />
              ) : (
                <Volume2 className="h-3.5 w-3.5" aria-hidden />
              )}
              <span>
                {prefs.audioOutputMode === "none"
                  ? t("assistant.liveInterpret.audioOutput.noneShort")
                  : prefs.audioOutputMode === "obsAudio"
                    ? t("assistant.liveInterpret.audioOutput.obsAudioShort")
                    : prefs.audioOutputMode === "both"
                      ? t("assistant.liveInterpret.audioOutput.bothShort")
                      : t("assistant.liveInterpret.audioOutput.deviceShort")}
              </span>
            </div>
            <Tooltip content={t("assistant.liveInterpret.copyTranscriptTooltip")}>
              <IconButton
                size="sm"
                label={t("assistant.liveInterpret.copyTranscriptTooltip")}
                disabled={!hasContent}
                onClick={() => void handleCopyAll()}
              >
                <Copy className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              </IconButton>
            </Tooltip>
            <Tooltip
              content={
                running
                  ? t("assistant.liveInterpret.exportStopFirstTooltip")
                  : t("assistant.liveInterpret.exportTooltip")
              }
            >
              <IconButton
                size="sm"
                label={t("assistant.liveInterpret.exportTooltip")}
                disabled={!canExport}
                onClick={() => setExportOpen(true)}
              >
                <Upload className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              </IconButton>
            </Tooltip>
            <Tooltip content={t("assistant.liveInterpret.clearHistoryTooltip")}>
              <IconButton
                size="sm"
                label={t("assistant.liveInterpret.clearHistoryTooltip")}
                disabled={!canClear}
                onClick={() => void handleClear()}
              >
                <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              </IconButton>
            </Tooltip>
          </div>
        </div>

        <div className={cn("mt-3.5 select-text space-y-3 overflow-y-auto", compact ? "max-h-[220px]" : "min-h-[220px] max-h-[340px]")}>
          {hasContent ? (
            <>
              {runtime.history.map((item) => (
                <div key={item.id} className="space-y-0.5 text-[13px]">
                  {item.original && <p className="text-[var(--color-fg-subtle)]">{item.original}</p>}
                  {item.translation && <p className="font-medium text-[var(--color-fg)]">{item.translation}</p>}
                </div>
              ))}
              {(runtime.originalText || runtime.translationText) && (
                <div className="space-y-1 rounded-[var(--radius-md)] bg-[var(--accent-soft)] px-3 py-2.5 text-[13.5px]">
                  {runtime.originalText && <p className="text-[var(--color-fg-muted)]">{runtime.originalText}</p>}
                  {runtime.translationText && (
                    <p className="font-semibold text-[var(--color-accent-text)]">{runtime.translationText}</p>
                  )}
                </div>
              )}
            </>
          ) : (
            <div className="flex flex-col items-center justify-center py-8 text-center select-none">
              <p className="text-[13px] text-[var(--color-fg-muted)]">
                {t("assistant.liveInterpret.stageEmptyTitle")}
              </p>
              <p className="mt-1 max-w-[360px] text-xs leading-relaxed text-[var(--color-fg-subtle)]">
                {prefs.audioOutputMode === "none"
                  ? t("assistant.liveInterpret.stageEmptyDescTextOnly")
                  : t("assistant.liveInterpret.stageEmptyDesc")}
              </p>
            </div>
          )}
        </div>
      </div>

      <LiveInterpretExportModal
        open={exportOpen}
        onClose={() => setExportOpen(false)}
        turnCount={recordedCount}
        hasAudio={runtime.hasAudio}
        audioMs={runtime.recordedAudioMs}
      />
    </>
  );
}

export function LiveInterpretProPanel() {
  return (
    <InspectorBody>
      <LiveInterpretControls />
      <div className="mt-6">
        <LiveInterpretStage compact />
      </div>
    </InspectorBody>
  );
}
