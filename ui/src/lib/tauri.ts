import { invoke } from "@tauri-apps/api/core";
import { emit, listen, type Event, type UnlistenFn } from "@tauri-apps/api/event";

export type ModelPackState = "pending" | "partial" | "corrupt" | "downloading" | "ready" | "superseded";

export const CMD = {
  getAppSnapshot: "get_app_snapshot",
  mainWindowReady: "main_window_ready",
  getModelCatalog: "get_model_catalog",
  listProviderPlugins: "list_provider_plugins",
  reloadProviderPlugins: "reload_provider_plugins",
  previewProviderPlugin: "preview_provider_plugin",
  installProviderPlugin: "install_provider_plugin",
  takePendingProviderPluginImports: "take_pending_provider_plugin_imports",
  downloadProviderModelPack: "download_provider_model_pack",
  cancelProviderModelDownload: "cancel_provider_model_download",
  listOfficialModelPacks: "list_official_model_packs",
  cachedOfficialModelPacks: "cached_official_model_packs",
  installOfficialModelPack: "install_official_model_pack",
  listOfficialProviderPlugins: "list_official_provider_plugins",
  cachedOfficialProviderPlugins: "cached_official_provider_plugins",
  installOfficialProviderPlugin: "install_official_provider_plugin",
  setProviderModelKeepLoaded: "set_provider_model_keep_loaded",
  setProviderPluginEnabled: "set_provider_plugin_enabled",
  uninstallProviderPlugin: "uninstall_provider_plugin",
  runProviderPluginAction: "run_provider_plugin_action",
  importLegacySettings: "import_legacy_settings",
  updateAppSettings: "update_app_settings",
  testQuickSnippetMatch: "test_quick_snippet_match",
  setExecutionMode: "set_execution_mode",
  updateCustomCue: "update_custom_cue",
  getSessionStatus: "get_session_status",
  getDictationSettings: "get_dictation_settings",
  setDictationSettings: "set_dictation_settings",
  getShortcutBindings: "get_shortcut_bindings",
  updateShortcutBinding: "update_shortcut_binding",
  clearShortcutBinding: "clear_shortcut_binding",
  getDictationRuntime: "get_dictation_runtime",
  setDictationInlineDemo: "set_dictation_inline_demo",
  getTranscriptionRuntime: "get_transcription_runtime",
  getMeetingStatus: "get_meeting_status",
  meetingStart: "meeting_start",
  meetingStop: "meeting_stop",
  summarizeTranscript: "summarize_transcript",
  getTranscriptSummary: "get_transcript_summary",
  openMeetingRecordings: "open_meeting_recordings",
  audioLabStart: "audio_lab_start",
  audioLabStop: "audio_lab_stop",
  audioLabReprocess: "audio_lab_reprocess",
  getAudioLabRuntime: "get_audio_lab_runtime",
  audioLabAudioPath: "audio_lab_audio_path",
  compareStart: "compare_start",
  compareStop: "compare_stop",
  compareCancel: "compare_cancel",
  getCompareRuntime: "get_compare_runtime",
  dictationToggle: "dictation_toggle",
  dictationStart: "dictation_start",
  dictationStop: "dictation_stop",
  dictationCancel: "dictation_cancel",
  dictationUseRawText: "dictation_use_raw_text",
  previewDictationCue: "preview_dictation_cue",
  getSubtitleShortcut: "get_subtitle_shortcut",
  setSubtitleShortcut: "set_subtitle_shortcut",
  getSubtitleRuntime: "get_subtitle_runtime",
  getSubtitleTranscript: "get_subtitle_transcript",
  clearSubtitleTranscript: "clear_subtitle_transcript",
  subtitleToggle: "subtitle_toggle",
  subtitleStop: "subtitle_stop",
  syncSubtitlePresentation: "sync_subtitle_presentation",
  showSubtitlePreview: "show_subtitle_preview",
  hideSubtitlePreview: "hide_subtitle_preview",
  applySubtitleObsRouting: "apply_subtitle_obs_routing",
  getSpoutSubtitleStatus: "get_spout_subtitle_status",
  getSubtitleFilterConfig: "get_subtitle_filter_config",
  saveSubtitleFilterConfig: "save_subtitle_filter_config",
  listProviders: "list_providers",
  setDefaultProvider: "set_default_provider",
  updateProviderConfig: "update_provider_config",
  renameProvider: "rename_provider",
  addLlmProvider: "add_llm_provider",
  detectAcpPresets: "detect_acp_presets",
  addAcpProvider: "add_acp_provider",
  probeAcpProvider: "probe_acp_provider",
  launchAcpLogin: "launch_acp_login",
  setProviderKeepLoaded: "set_provider_keep_loaded",
  refreshLlmModels: "refresh_llm_models",
  removeLlmProvider: "remove_llm_provider",
  previewSmartText: "preview_smart_text",
  customizationSyncProviders: "customization_sync_providers",
  customizationPullFromProvider: "customization_pull_from_provider",
  customizationClearProviders: "customization_clear_providers",
  getBackendMicLevel: "get_backend_mic_level",
  startBackendMic: "start_backend_mic",
  releaseBackendMic: "release_backend_mic",
  getBackendSystemAudioLevel: "get_backend_system_audio_level",
  startBackendSystemAudio: "start_backend_system_audio",
  releaseBackendSystemAudio: "release_backend_system_audio",
  setIndicatorState: "set_indicator_state",
  setIndicatorText: "set_indicator_text",
  setIndicatorTranslation: "set_indicator_translation",
  setIndicatorLayout: "set_indicator_layout",
  getIndicatorMonitorMetrics: "get_indicator_monitor_metrics",
  setFloatingOrbEnabled: "set_floating_orb_enabled",
  setFloatingOrbAutoEnter: "set_floating_orb_auto_enter",
  getFloatingOrbSettings: "get_floating_orb_settings",
  showFloatingOrbMenu: "show_floating_orb_menu",
  hideFloatingOrbMenu: "hide_floating_orb_menu",
  floatingOrbOpenMainWindow: "floating_orb_open_main_window",
  setFloatingOrbAppearance: "set_floating_orb_appearance",
  floatingOrbStartDragging: "floating_orb_start_dragging",
  floatingOrbActivate: "floating_orb_activate",
  floatingOrbStop: "floating_orb_stop",
  floatingOrbCancel: "floating_orb_cancel",
  floatingOrbSubmitEnter: "floating_orb_submit_enter",
  floatingOrbDismissSubmitEnter: "floating_orb_dismiss_submit_enter",
  floatingOrbDismissError: "floating_orb_dismiss_error",
  setMouseGestureSettings: "set_mouse_gesture_settings",
  listRunningApps: "list_running_apps",
  getDefaultSceneApps: "get_default_scene_apps",
  resolveApplicationIdentity: "resolve_application_identity",
  openActiveAppContextDebug: "open_active_app_context_debug",
  closeActiveAppContextDebug: "close_active_app_context_debug",
  setActiveAppContextDebugOverrides: "set_active_app_context_debug_overrides",
  getLocalFileInfo: "get_local_file_info",
  readTextFile: "read_text_file",
  saveTextFile: "save_text_file",
  saveSubtitleSrt: "save_subtitle_srt",
  extractAudioWaveform: "extract_audio_waveform",
  transcriptionStart: "transcription_start",
  transcriptionCancel: "transcription_cancel",
  alignTranscript: "align_transcript",
  optimizeSubtitles: "optimize_subtitles",
  cancelSubtitleOptimize: "cancel_subtitle_optimize",
  openExternalLink: "open_external_link",
  microphonePermissionDenied: "microphone_permission_denied",
  openPrivacySettings: "open_privacy_settings",
  getStartupSettings: "get_startup_settings",
  setStartupSettings: "set_startup_settings",
  getDataRootStatus: "get_data_root_status",
  migrateDataRoot: "migrate_data_root",
  restartApp: "restart_app",
  requestDataReset: "request_data_reset",
  setDebugLog: "set_debug_log",
  setHotkeyCapturing: "set_hotkey_capturing",
  debugModelCallState: "debug_model_call_state",
  listSystemFonts: "list_system_fonts",
  listAudioDevices: "list_audio_devices",
  getObsOverlayStatus: "get_obs_overlay_status",
  getObsInterpretAudioStatus: "get_obs_interpret_audio_status",
  getObsConnectionSettings: "get_obs_connection_settings",
  connectObs: "connect_obs",
  installObsOverlay: "install_obs_overlay",
  uninstallObsOverlay: "uninstall_obs_overlay",
  installObsInterpretAudio: "install_obs_interpret_audio",
  uninstallObsInterpretAudio: "uninstall_obs_interpret_audio",
  getLiveInterpretState: "get_live_interpret_state",
  listLiveInterpretModels: "list_live_interpret_models",
  startLiveInterpret: "start_live_interpret",
  stopLiveInterpret: "stop_live_interpret",
  toggleLiveInterpret: "toggle_live_interpret",
  exportLiveInterpretRecording: "export_live_interpret_recording",
  clearLiveInterpretHistory: "clear_live_interpret_history",
  getImeStatus: "get_ime_status",
  enableIme: "enable_ime",
  disableIme: "disable_ime",
  updateImeSettings: "update_ime_settings",
  setImeGrammarModel: "set_ime_grammar_model",
  queryHistory: "query_history",
  updateHistoryText: "update_history_text",
  confirmHistoryFinalText: "confirm_history_final_text",
  discardHistoryFinalText: "discard_history_final_text",
  retryHistoryInjection: "retry_history_injection",
  deleteHistoryEntry: "delete_history_entry",
  clearHistory: "clear_history",
  getHistoryAudioPath: "get_history_audio_path",
  openHistoryWindow: "open_history_window",
  takePendingMainView: "take_pending_main_view",
  getLearningOverview: "get_learning_overview",
  queryLearningRules: "query_learning_rules",
  confirmHistoryLearning: "confirm_history_learning",
  rejectHistoryLearning: "reject_history_learning",
  setLearningRuleScope: "set_learning_rule_scope",
  setLearningRuleEnabled: "set_learning_rule_enabled",
  deleteLearningRule: "delete_learning_rule",
  generatePreferenceSummary: "generate_preference_summary",
  confirmPreferenceSummary: "confirm_preference_summary",
  clearLearningMemory: "clear_learning_memory",
  getSetupStatus: "get_setup_status",
  runSetupCheck: "run_setup_check",
  requestSetupPermissions: "request_setup_permissions",
  completeOnboarding: "complete_onboarding",
  detectHardware: "detect_hardware",
  captureCurrentSelection: "capture_current_selection",
  assistantStart: "assistant_start",
  assistantStop: "assistant_stop",
  assistantCancel: "assistant_cancel",
  previewAssistant: "preview_assistant",
  getAssistantCapabilities: "get_assistant_capabilities",
  openAssistantHistory: "open_assistant_history",
  getDefaultAssistantPreferences: "get_default_assistant_preferences",
  getAssistantAnswer: "get_assistant_answer",
  insertAssistantAnswer: "insert_assistant_answer",
  regenerateAssistantAnswer: "regenerate_assistant_answer",
  continueAssistantAnswer: "continue_assistant_answer",
  startAssistantFollowUpVoice: "start_assistant_follow_up_voice",
  stopAssistantFollowUpVoice: "stop_assistant_follow_up_voice",
  setAssistantAnswerPinned: "set_assistant_answer_pinned",
  closeAssistantAnswer: "close_assistant_answer",
  respondAssistantPermission: "respond_assistant_permission",
  getPerformanceMetrics: "get_performance_metrics",
  getUpdaterStatus: "get_updater_status",
  checkForUpdates: "check_for_updates",
  downloadAppUpdate: "download_app_update",
  cancelAppUpdateDownload: "cancel_app_update_download",
  dismissAppUpdatePrompt: "dismiss_app_update_prompt",
  installAppUpdate: "install_app_update",
  revealAppUpdateFile: "reveal_app_update_file",
  getUsageSummary: "get_usage_summary",
  clearUsageSummary: "clear_usage_summary",
  getDiagnosticStatus: "get_diagnostic_status",
  getDiagnosticSummary: "get_diagnostic_summary",
  setContentDiagnostics: "set_content_diagnostics",
  clearDiagnosticLogs: "clear_diagnostic_logs",
  openDiagnosticDirectory: "open_diagnostic_directory",
  exportDiagnosticBundle: "export_diagnostic_bundle",
  getMcpStatus: "get_mcp_status",
  setMcpEnabled: "set_mcp_enabled",
  getPersonaProposal: "get_persona_proposal",
  dismissPersonaProposal: "dismiss_persona_proposal",
  // 以下命令只在开发构建注册，由开发者页面调用
  devNativeWindowTest: "dev_native_window_test",
  devNativeWindowTestStop: "dev_native_window_test_stop",
  devTraceStatus: "dev_trace_status",
  devAudioRecording: "dev_audio_recording",
  devTrainingSamples: "dev_training_samples",
  devTraceRuns: "dev_trace_runs",
  devTraceRun: "dev_trace_run",
  devTraceStats: "dev_trace_stats",
  devTraceSmartTest: "dev_trace_smart_test",
  devBenchModels: "dev_bench_models",
  devBenchState: "dev_bench_state",
  devBenchRun: "dev_bench_run",
  devPointerProbeStart: "dev_pointer_probe_start",
  devPointerProbeState: "dev_pointer_probe_state",
  devPointerProbeCancel: "dev_pointer_probe_cancel",
  devLocalCompare: "dev_local_compare",
  devLocalPreload: "dev_local_preload",
  devLocalStatus: "dev_local_status",
} as const;

export interface ProposedReplaceRule {
  find: string;
  replacement: string;
}

export interface PersonaProposal {
  id: string;
  createdAt: number;
  source: string;
  summary: string;
  addHotwords: string[];
  contextTemplate?: string | null;
  addReplaceRules: ProposedReplaceRule[];
}

export interface McpStatus {
  enabled: boolean;
  binaryPath: string;
  binaryReady: boolean;
  dataDir: string;
  configJson: string;
  pendingProposal?: PersonaProposal | null;
}

export type DomainRunState = "frontendOwned" | "idle" | "running" | "stopping" | "failed";

export interface DomainSnapshot {
  state: DomainRunState;
  sessionId?: string;
}

export interface AppSnapshot {
  revision: number;
  systemLocale?: "zh-Hans" | "zh-Hant" | "en";
  configuration: {
    defaultProviderId: string;
    dictationShortcut: string;
    subtitleShortcut: string;
    startupSilent: boolean;
  };
  settings: AppSettings;
  dictation: DomainSnapshot;
  subtitles: DomainSnapshot;
  transcription: DomainSnapshot;
  comparison: DomainSnapshot;
  audioLab: DomainSnapshot;
  floatingOrb: FloatingOrbSettings;
  mouseGesture: MouseGestureSnapshot;
}

export type MouseGestureMode = "confirm" | "direct";

export interface MouseGestureSnapshot {
  enabled: boolean;
  mode: MouseGestureMode;
  sensitivity: number;
  rapidClickEnabled: boolean;
  rapidClickCount: number;
  rapidClickInputOnly: boolean;
  available: boolean;
  error?: string | null;
}

export interface FloatingOrbSettings {
  enabled: boolean;
  position?: { x: number; y: number } | null;
  /** 悬浮球相对大小刻度（15..=100 整数百分比），详见 floating-orb/interaction.ts */
  sizePercent: number;
  opacity: number;
  glassEnabled: boolean;
  glassMaterial: "underWindow" | "content" | "sidebar";
  glassTint: number;
  glassBorder: number;
  autoEnter: boolean;
}

export type ExecutionMode = "custom" | "local" | "cloud";

export interface ExecutionModeWarnings {
  missingLocalAsr: boolean;
  missingLocalLlm: boolean;
  missingCloudAsr: boolean;
  missingCloudLlm: boolean;
}

export interface ExecutionModeSwitchResponse {
  switchId?: number;
  mode: ExecutionMode;
  settings: AppSettings;
  providers: unknown;
  warnings: ExecutionModeWarnings;
}

export interface AppSettings {
  schemaVersion: number;
  legacyImported: boolean;
  dictationPrefs: Record<string, unknown>;
  subtitlePrefs: Record<string, unknown>;
  comparePrefs: Record<string, unknown>;
  customizationPrefs: Record<string, unknown>;
  assistantPrefs: Record<string, unknown>;
  translationPrefs: Record<string, unknown>;
  liveInterpretPrefs?: Record<string, unknown>;
  transcriptionPrefs?: Record<string, unknown>;
  historyPrefs: Record<string, unknown>;
  diagnosticsPrefs: Record<string, unknown>;
  updaterPrefs?: Record<string, unknown>;
  executionModePrefs?: Record<string, unknown>;
  onboardingVersion: number;
  setupResults: Record<string, unknown>;
  theme: Record<string, unknown>;
  uiPrefs?: { locale?: "system" | "zh" | "zh-Hans" | "zh-Hant" | "en" } & Record<string, unknown>;
  customCueStart?: { relativePath: string; mimeType: string };
  customCueEnd?: { relativePath: string; mimeType: string };
}

export interface DomainEventEnvelope<T = unknown> {
  revision: number;
  domain: string;
  eventType: string;
  sessionId?: string;
  payload: T;
}

export const EVT = {
  domainEvent: "domain-event",
  transcriptionEvent: "transcription-event",
  transcriptSummaryChanged: "transcript-summary-changed",
  dictationShortcutError: "dictation-shortcut-error",
  subtitleCloseRequested: "subtitle-close-requested",
  subtitleShortcutError: "subtitle-shortcut-error",
  hotkeyCaptureLockKey: "hotkey-capture-lock-key",
  dictationPlayCue: "dictation-play-cue",
  indicatorPlayCue: "dictation-indicator-play-cue",
  indicatorState: "dictation-indicator-state",
  indicatorText: "dictation-indicator-text",
  indicatorTranslation: "dictation-indicator-translation",
  indicatorWaveform: "dictation-indicator-waveform",
  indicatorError: "dictation-indicator-error",
  indicatorConfig: "dictation-indicator-config",
  indicatorKeydown: "dictation-indicator-keydown",
  indicatorKeyup: "dictation-indicator-keyup",
  contextDebugState: "active-app-context-debug-state",
  contextDebugResult: "active-app-context-debug-result",
  dataRootMigration: "data-root-migration",
  modelPackProgress: "model-pack-progress",
  pluginInstallProgress: "plugin-install-progress",
  providerPluginImportRequested: "provider-plugin-import-requested",
  pluginRegistryChanged: "plugin-registry-changed",
  historyChanged: "history-changed",
  openMainView: "open-main-view",
  dictationPrefsChangedExternally: "dictation-prefs-changed-externally",
  subtitlePrefsChangedExternally: "subtitle-prefs-changed-externally",
  executionModeChanged: "execution-mode-changed",
  themeChanged: "app-theme-changed",
  localeChanged: "app-locale-changed",
  floatingOrbConfig: "floating-orb-config",
  updaterStateChanged: "updater-state-changed",
  macosPermissionsChanged: "macos-permissions-changed",
  officialModelCatalogUpdated: "official-model-catalog-updated",
  officialPluginCatalogUpdated: "official-plugin-catalog-updated",
  liveInterpretState: "live-interpret-state",
} as const;

export interface HistoryEntry {
  id: string;
  createdAt: number;
  taskKind: "dictation" | "translateSpeech" | "editSelection" | "ask";
  sourceText: string;
  outputText: string;
  finalText?: string | null;
  finalTextConfidence?: "high" | "medium" | "confirmed" | null;
  finalTextSource?: "keyboard" | "click" | "autoEnter" | "manual" | null;
  finalTextObservedAt?: number | null;
  smartProcessingApplied: boolean;
  learningStatus: "none" | "pending" | "candidate" | "active" | "rejected";
  correctionKind?: "lexical" | "punctuation" | "format" | "style" | "rewrite" | "sensitive" | "unknown" | null;
  learningScope?: "app" | "global" | null;
  appliedRuleIds: string[];
  diffSegments: Array<{ kind: "equal" | "delete" | "insert"; text: string }>;
  instruction: string;
  appName: string;
  processName: string;
  providerId: string;
  modelId: string;
  status: "recognized" | "processed" | "succeeded" | "failed" | "cancelled";
  error?: string | null;
  durationMs: number;
  audioPath?: string | null;
}

export interface DiagnosticStatus {
  directory: string;
  verboseLogging: boolean;
  contentLoggingEnabled: boolean;
  contentLoggingRemainingSeconds: number;
}

export interface HistoryPage {
  items: HistoryEntry[];
  total: number;
  recoveryNotice?: string | null;
}

export interface LearningRule {
  id: string;
  pairKey: string;
  beforeText: string;
  afterText: string;
  appName: string;
  scope: "app" | "global";
  origin: "manual" | "observed";
  status: "candidate" | "active" | "disabled";
  evidenceCount: number;
  confirmedCount: number;
  negativeCount: number;
  lastUsedAt?: number | null;
  hotwordSuggested: boolean;
}

export interface PreferenceProfile {
  id: string;
  scope: "app" | "global";
  appName: string;
  summaryText: string;
  profile: Record<string, unknown>;
  status: "draft" | "active" | "superseded";
  sampleCount: number;
  generationMethod: "llm";
  createdAt: number;
  confirmedAt?: number | null;
}

export interface LearningOverview {
  observationEnabled: boolean;
  learningEnabled: boolean;
  cloudContextEnabled: boolean;
  pendingCount: number;
  activeRuleCount: number;
  eligibleSampleCount: number;
  eligibleEntryCount: number;
  summaryAvailable: boolean;
  structuredStatistics: Record<string, unknown>;
  activeProfile?: PreferenceProfile | null;
  draftProfile?: PreferenceProfile | null;
}

export interface SetupCheckResult {
  id: "microphone" | "permissions" | "screenRecording" | "inputMonitoring" | "provider" | "shortcut";
  status: "ready" | "warning" | "blocked";
  title: string;
  message: string;
  action?: string | null;
}

export interface SetupStatus {
  onboardingVersion: number;
  requiredVersion: number;
  complete: boolean;
  checks: SetupCheckResult[];
}

export interface UsageSummary {
  successfulActions: number;
  outputChars: number;
  spokenDurationMs: number;
  estimatedTimeSavedMs: number;
}

export interface DataRootStatus {
  activeRoot: string;
  configuredRoot: string;
  defaultRoot: string;
  isCustom: boolean;
  restartRequired: boolean;
}

export interface DataRootMigrationEvent {
  phase: "copying" | "done" | "failed";
  copiedBytes: number;
  totalBytes: number;
  copiedFiles: number;
  totalFiles: number;
  message?: string | null;
}

export function cmd<T = unknown>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  return invoke<T>(command, args);
}

export function cmdSilent(command: string, args?: Record<string, unknown>): Promise<void> {
  return invoke(command, args).then(
    () => undefined,
    () => undefined,
  );
}

export function on<T = unknown>(
  event: string,
  handler: (payload: T, raw: Event<T>) => void,
  target?: string,
): Promise<UnlistenFn> {
  return listen<T>(event, (e) => handler(e.payload, e), target ? { target } : undefined);
}

export function emitEvent(event: string, payload?: unknown): Promise<void> {
  return emit(event, payload);
}

export interface ModelResidencyStatus {
  state: "unloaded" | "loading" | "loaded" | "yielded" | "failed";
  error?: string;
}

/** 会议录制状态；`startedAtMs` 只在录制中有值。 */
export interface MeetingStatus {
  recording: boolean;
  startedAtMs: number | null;
  /** 某一路中途断开的原因；之后只剩另一路的声音。 */
  warning: string | null;
  /** 已收到停止、正在保存录音。 */
  stopping: boolean;
  /** 最近一次停止保存下来的录音；下次开始录制时清空。 */
  lastFile: MeetingRecordingFile | null;
  /** 最近一次停止没能保存录音的原因。 */
  lastError: string | null;
}

/** 停止录制后保存的录音；某一路中途断开时带 `warning`。 */
export interface MeetingRecordingFile {
  path: string;
  warning: string | null;
  /** 后端已开始的识别任务；已有识别在进行或开始失败时为空。 */
  jobId: string | null;
}

/** 后端保存的最近一次纪要，属于识别任务 `jobId`。 */
export interface TranscriptSummary {
  /** 每次变化递增；晚到的旧状态按它丢弃。 */
  revision: number;
  jobId: string;
  running: boolean;
  text: string;
  error: string | null;
}

export type UpdaterChannel = "stable" | "beta";
export type UpdaterPhase =
  | "idle"
  | "checking"
  | "upToDate"
  | "available"
  | "downloading"
  | "verifying"
  | "ready"
  | "error";

export interface AvailableUpdate {
  version: string;
  tag: string;
  pubDate: string;
  prerelease: boolean;
  notes: string;
  releaseUrl: string;
  filename: string;
  sizeBytes: number;
  sha256: string;
  urls: string[];
}

export interface UpdaterSnapshot {
  currentVersion: string;
  effectiveChannel: UpdaterChannel;
  channelPreference?: UpdaterChannel | null;
  autoCheck: boolean;
  ignoredVersion?: string | null;
  ignoredModelVersions?: Record<string, string>;
  promptedVersion?: string | null;
  phase: UpdaterPhase;
  lastCheckedAtMs?: number | null;
  source?: "cnb" | "github" | null;
  available?: AvailableUpdate | null;
  downloadedBytes: number;
  totalBytes: number;
  downloadedPath?: string | null;
  error?: string | null;
}

export const IME_STATUS_CHANGED_EVENT = "ime-status-changed";

export type ImePhase =
  | "disabled"
  | "downloading"
  | "registering"
  | "deploying"
  | "unregistering"
  | "unregistered"
  | "ready"
  | "error"
  | "unsupported";

export interface ImeSettings {
  enabled: boolean;
  schemaId: string;
  shuangpinScheme: string | null;
  learningEnabled: boolean;
  autocorrectEnabled: boolean;
  fuzzyPinyin: boolean;
  shiftToggleEn: boolean;
  pageSize: number;
  screenHotwordsEnabled: boolean;
  rankingMode: "basic" | "msime" | "sayit" | "hybrid";
  aiCompletionEnabled: boolean;
  aiCorrectionEnabled: boolean;
  grammarModelEnabled: boolean;
}

export interface ImeDownloadProgress {
  filename: string;
  downloadedBytes: number;
  totalBytes: number;
}

export interface ImeStatus {
  supported: boolean;
  enabled: boolean;
  registered: boolean;
  ipcRunning: boolean;
  pipeName: string | null;
  phase: ImePhase;
  activeSessions: number;
  focusedApp: string | null;
  asciiMode: boolean;
  protectedField: boolean;
  downloadProgress: ImeDownloadProgress | null;
  lastError: string | null;
  dedicatedModel?: string | null;
  neuralModel?: string | null;
  neuralError?: string | null;
  settings: ImeSettings;
}
