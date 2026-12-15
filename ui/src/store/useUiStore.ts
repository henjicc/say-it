import { create } from "zustand";

export type ViewKey = "dictation" | "assistant" | "subtitles" | "transcription" | "models" | "lexicon" | "history" | "settings" | "developer";
/** 窗口宽度决定的界面形态：窄窗口为简单模式，宽窗口为专业模式。 */
export type LayoutMode = "simple" | "pro";
export type DictationNodeKey = "basics" | "smart" | "rules" | "snippets" | "profiles" | "orb" | "gesture" | "ime";
export type SubtitleNodeKey = "basics" | "translation" | "filter" | "style" | "output" | "fromRecording" | "align";
export type SimpleSubtitleTabKey = "generate" | "live" | "edit";
export type AssistantActionKey = "translateSpeech" | "editSelection" | "ask" | "liveInterpret";
export type VoiceAssistantActionKey = Exclude<AssistantActionKey, "liveInterpret">;
/** 模型页中栏：用途、本地模型、某个供应商（`provider:<id>`）、插件、模型对比。 */
export type ModelsSectionKey = "usage" | "local" | "plugins" | "compare" | `provider:${string}`;
export type LexiconSectionKey = "hotwords" | "context";
export type SettingsSectionKey = "general" | "audio" | "keys" | "history" | "diagnostics";
export type SimpleSettingsSectionKey = "general" | "models" | "audio" | "about";

/** 设置搜索命中：跳到对应页面分区后，按 targetText 定位并短暂高亮。 */
export interface SearchHit {
  id: string;
  view: "models" | "settings" | "dictation";
  section: ModelsSectionKey | SettingsSectionKey | DictationNodeKey;
  targetText: string;
}

export interface SessionStatus {
  default_asr_provider?: string;
  defaultAsrProvider?: string;
  [key: string]: unknown;
}

const LAYOUT_PREF_KEY = "sayItLayoutMode";

function readPreferredLayoutMode(): LayoutMode {
  try {
    const raw = localStorage.getItem(LAYOUT_PREF_KEY);
    if (raw === "simple" || raw === "pro") return raw;
  } catch {
    /* noop */
  }
  return "simple";
}

function persistLayoutMode(mode: LayoutMode) {
  try {
    localStorage.setItem(LAYOUT_PREF_KEY, mode);
  } catch {
    /* noop */
  }
}

interface UiState {
  view: ViewKey;
  setView: (view: ViewKey) => void;
  layoutMode: LayoutMode;
  preferredLayoutMode: LayoutMode;
  setLayoutMode: (mode: LayoutMode) => void;
  switchLayoutMode: (mode: LayoutMode) => void;
  dictationNode: DictationNodeKey;
  setDictationNode: (node: DictationNodeKey) => void;
  subtitleNode: SubtitleNodeKey;
  setSubtitleNode: (node: SubtitleNodeKey) => void;
  simpleSubtitleTab: SimpleSubtitleTabKey;
  setSimpleSubtitleTab: (tab: SimpleSubtitleTabKey) => void;
  assistantAction: AssistantActionKey;
  setAssistantAction: (action: AssistantActionKey) => void;
  /** 简单模式「更多功能」当前点进的具体功能；`null` 表示停留在功能卡片总览页。 */
  simpleMoreFeature: AssistantActionKey | null;
  openSimpleMoreFeature: (feature: AssistantActionKey | null) => void;
  modelsSection: ModelsSectionKey;
  setModelsSection: (section: ModelsSectionKey) => void;
  lexiconSection: LexiconSectionKey;
  setLexiconSection: (section: LexiconSectionKey) => void;
  settingsSection: SettingsSectionKey;
  setSettingsSection: (section: SettingsSectionKey) => void;
  simpleSettingsSection: SimpleSettingsSectionKey;
  setSimpleSettingsSection: (section: SimpleSettingsSectionKey) => void;
  openModels: (section?: ModelsSectionKey) => void;
  searchHit: SearchHit | null;
  goToSearchHit: (hit: SearchHit) => void;
  clearSearchHit: (id: string) => void;
  openSettings: (section?: SettingsSectionKey) => void;
  aboutOpen: boolean;
  openAbout: () => void;
  closeAbout: () => void;
  proModeTipOpen: boolean;
  showProModeTip: () => void;
  dismissProModeTip: () => void;
  session: SessionStatus | null;
  setSession: (status: SessionStatus | null) => void;
}

export const useUiStore = create<UiState>((set) => {
  const initialMode = readPreferredLayoutMode();
  return {
  view: "dictation",
  setView: (view) => set((state) => ({ view, proModeTipOpen: view === "settings" ? false : state.proModeTipOpen })),
  layoutMode: initialMode,
  preferredLayoutMode: initialMode,
  setLayoutMode: (layoutMode) => set((state) => ({ layoutMode, proModeTipOpen: layoutMode === "pro" ? false : state.proModeTipOpen })),
  switchLayoutMode: (mode) => {
    persistLayoutMode(mode);
    set({ preferredLayoutMode: mode, layoutMode: mode, proModeTipOpen: false });
  },
  dictationNode: "basics",
  setDictationNode: (dictationNode) => set({ dictationNode }),
  subtitleNode: "basics",
  setSubtitleNode: (subtitleNode) => set({ subtitleNode }),
  simpleSubtitleTab: "generate",
  setSimpleSubtitleTab: (simpleSubtitleTab) => set({ simpleSubtitleTab }),
  assistantAction: "translateSpeech",
  setAssistantAction: (assistantAction) => set({ assistantAction }),
  simpleMoreFeature: null,
  openSimpleMoreFeature: (feature) => set((state) => ({
    simpleMoreFeature: feature,
    assistantAction: feature ?? state.assistantAction,
  })),
  modelsSection: "usage",
  setModelsSection: (modelsSection) => set({ modelsSection }),
  lexiconSection: "hotwords",
  setLexiconSection: (lexiconSection) => set({ lexiconSection }),
  settingsSection: "general",
  setSettingsSection: (settingsSection) => set({ settingsSection }),
  simpleSettingsSection: "general",
  setSimpleSettingsSection: (simpleSettingsSection) => set({ simpleSettingsSection }),
  openModels: (section) => set((state) => (
    state.layoutMode === "simple"
      ? { view: "settings", simpleSettingsSection: "models", modelsSection: section ?? state.modelsSection }
      : { view: "models", modelsSection: section ?? state.modelsSection }
  )),
  openSettings: (section) => set((state) => ({ view: "settings", settingsSection: section ?? state.settingsSection })),
  searchHit: null,
  goToSearchHit: (hit) => set(hit.view === "models"
    ? { view: "models", modelsSection: hit.section as ModelsSectionKey, searchHit: hit }
    : hit.view === "dictation"
      ? { view: "dictation", dictationNode: hit.section as DictationNodeKey, searchHit: hit }
      : { view: "settings", settingsSection: hit.section as SettingsSectionKey, searchHit: hit }),
  clearSearchHit: (id) => set((state) => (state.searchHit?.id === id ? { searchHit: null } : {})),
  aboutOpen: false,
  openAbout: () => set({ aboutOpen: true }),
  closeAbout: () => set({ aboutOpen: false }),
  proModeTipOpen: false,
  showProModeTip: () => set({ proModeTipOpen: true }),
  dismissProModeTip: () => set({ proModeTipOpen: false }),
  session: null,
  setSession: (session) => set({ session }),
  };
});
