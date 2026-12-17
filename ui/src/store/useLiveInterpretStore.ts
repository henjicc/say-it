import { create } from "zustand";
import { CMD, cmd } from "@/lib/tauri";

export type LiveInterpretVoiceMode = "once" | "always" | "preset";
export type LiveInterpretAudioOutputMode = "none" | "obsAudio" | "device" | "both";
export type LiveInterpretPhase = "idle" | "starting" | "running" | "stopping" | "failed";

export interface LiveInterpretPrefs {
  model: string;
  source: string;
  targetLanguage: string;
  voiceMode: LiveInterpretVoiceMode;
  presetVoice: string;
  audioOutputMode: LiveInterpretAudioOutputMode;
  outputDevice: string;
  monitorEnabled: boolean;
  monitorDevice: string;
  subtitleSyncEnabled: boolean;
}

export interface LiveInterpretEntry {
  id: number;
  original: string;
  translation: string;
}

export interface LiveInterpretStateSnapshot {
  phase: LiveInterpretPhase;
  originalText: string;
  translationText: string;
  history: LiveInterpretEntry[];
  error?: string | null;
  model: string;
  targetLanguage: string;
  voiceMode: string;
  audioOutputMode: string;
  obsAudioConnected: boolean;
  subtitleSyncEnabled: boolean;
  recordedTurnCount: number;
  hasAudio: boolean;
  recordedAudioMs: number;
}

export interface LiveInterpretModelInfo {
  id: string;
  label: string;
  providerId: string;
  credentialProviderId?: string | null;
  hasCredentials: boolean;
}

export const DEFAULT_LIVE_INTERPRET_PREFS: LiveInterpretPrefs = {
  model: "",
  source: "mic:default",
  targetLanguage: "en",
  voiceMode: "once",
  presetVoice: "Tina",
  audioOutputMode: "obsAudio",
  outputDevice: "default",
  monitorEnabled: false,
  monitorDevice: "default",
  subtitleSyncEnabled: true,
};

export const DEFAULT_LIVE_INTERPRET_RUNTIME: LiveInterpretStateSnapshot = {
  phase: "idle",
  originalText: "",
  translationText: "",
  history: [],
  error: null,
  model: "",
  targetLanguage: "en",
  voiceMode: "once",
  audioOutputMode: "obsAudio",
  obsAudioConnected: false,
  subtitleSyncEnabled: true,
  recordedTurnCount: 0,
  hasAudio: false,
  recordedAudioMs: 0,
};

function sanitizePrefs(raw?: Record<string, unknown>): LiveInterpretPrefs {
  if (!raw || typeof raw !== "object") return { ...DEFAULT_LIVE_INTERPRET_PREFS };
  const voiceMode = raw.voiceMode === "always" || raw.voiceMode === "preset" ? raw.voiceMode : "once";
  const audioOutputMode =
    raw.audioOutputMode === "none" || raw.audioOutputMode === "device" || raw.audioOutputMode === "both"
      ? raw.audioOutputMode
      : "obsAudio";
  return {
    model: typeof raw.model === "string" ? raw.model : DEFAULT_LIVE_INTERPRET_PREFS.model,
    source: typeof raw.source === "string" && raw.source ? raw.source : DEFAULT_LIVE_INTERPRET_PREFS.source,
    targetLanguage:
      typeof raw.targetLanguage === "string" && raw.targetLanguage
        ? raw.targetLanguage
        : DEFAULT_LIVE_INTERPRET_PREFS.targetLanguage,
    voiceMode,
    presetVoice:
      typeof raw.presetVoice === "string" && raw.presetVoice
        ? raw.presetVoice
        : DEFAULT_LIVE_INTERPRET_PREFS.presetVoice,
    audioOutputMode,
    outputDevice:
      typeof raw.outputDevice === "string" && raw.outputDevice
        ? raw.outputDevice
        : DEFAULT_LIVE_INTERPRET_PREFS.outputDevice,
    monitorEnabled: Boolean(raw.monitorEnabled),
    monitorDevice:
      typeof raw.monitorDevice === "string" && raw.monitorDevice
        ? raw.monitorDevice
        : DEFAULT_LIVE_INTERPRET_PREFS.monitorDevice,
    subtitleSyncEnabled:
      typeof raw.subtitleSyncEnabled === "boolean"
        ? raw.subtitleSyncEnabled
        : DEFAULT_LIVE_INTERPRET_PREFS.subtitleSyncEnabled,
  };
}

interface LiveInterpretStore {
  prefs: LiveInterpretPrefs;
  runtime: LiveInterpretStateSnapshot;
  models: LiveInterpretModelInfo[];
  modelsLoaded: boolean;
  guideOpen: boolean;
  setGuideOpen: (open: boolean) => void;
  hydratePrefs: (raw?: Record<string, unknown>) => void;
  patch: (partial: Partial<LiveInterpretPrefs>) => Promise<void>;
  setRuntime: (snapshot: LiveInterpretStateSnapshot) => void;
  refreshModels: () => Promise<LiveInterpretModelInfo[]>;
  refreshRuntime: () => Promise<LiveInterpretStateSnapshot>;
}

export const useLiveInterpretStore = create<LiveInterpretStore>((set, get) => ({
  prefs: { ...DEFAULT_LIVE_INTERPRET_PREFS },
  runtime: { ...DEFAULT_LIVE_INTERPRET_RUNTIME },
  models: [],
  modelsLoaded: false,
  guideOpen: false,
  setGuideOpen: (guideOpen) => set({ guideOpen }),
  hydratePrefs: (raw) => set({ prefs: sanitizePrefs(raw) }),
  patch: async (partial) => {
    const next = { ...get().prefs, ...partial };
    set({ prefs: next });
    await cmd(CMD.updateAppSettings, { domain: "liveInterpret", value: next });
  },
  setRuntime: (runtime) => set({ runtime }),
  refreshModels: async () => {
    try {
      const models = await cmd<LiveInterpretModelInfo[]>(CMD.listLiveInterpretModels);
      const currentModel = get().prefs.model;
      set({ models, modelsLoaded: true });
      if (models.length > 0 && (!currentModel || !models.some((m) => m.id === currentModel))) {
        set((state) => ({ prefs: { ...state.prefs, model: models[0].id } }));
      }
      return models;
    } catch {
      set({ modelsLoaded: true });
      return get().models;
    }
  },
  refreshRuntime: async () => {
    try {
      const snapshot = await cmd<LiveInterpretStateSnapshot>(CMD.getLiveInterpretState);
      set({ runtime: snapshot });
      return snapshot;
    } catch {
      return get().runtime;
    }
  },
}));

export function hydrateLiveInterpretPrefs(raw?: Record<string, unknown>) {
  useLiveInterpretStore.getState().hydratePrefs(raw);
}
