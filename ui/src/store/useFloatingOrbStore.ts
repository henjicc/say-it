import { create } from "zustand";
import { CMD, cmd, type FloatingOrbSettings } from "@/lib/tauri";
import { normalizeFloatingOrbAppearance, type FloatingOrbAppearance } from "@/floating-orb/interaction";

interface FloatingOrbState {
  settings: FloatingOrbSettings;
  busy: boolean;
  error: string;
  hydrate: (settings: FloatingOrbSettings) => void;
  setEnabled: (enabled: boolean) => Promise<void>;
  setAutoEnter: (enabled: boolean) => Promise<void>;
  updateAppearance: (patch: Partial<FloatingOrbAppearance>) => Promise<void>;
}

let appearanceRevision = 0;
let settingsRevision = 0;
let toggleRevision = 0;

/** 开关类设置：先乐观更新界面消除禁用态闪烁，再落盘后端；期间有更新请求或外部快照时以最新为准。 */
async function toggle(field: "enabled" | "autoEnter", command: string, enabled: boolean) {
  const { getState, setState } = useFloatingOrbStore;
  const revision = ++toggleRevision;
  const snapshotRevision = settingsRevision;
  const previous = getState().settings;
  setState({
    settings: { ...previous, [field]: enabled },
    busy: true,
    error: "",
  });
  try {
    const settings = await cmd<FloatingOrbSettings>(command, { enabled });
    if (revision === toggleRevision && snapshotRevision === settingsRevision) {
      setState({ settings, error: "" });
    }
  } catch (error) {
    if (revision === toggleRevision) {
      setState({
        ...(snapshotRevision === settingsRevision ? { settings: previous } : {}),
        error: String(error),
      });
    }
    throw error;
  } finally {
    if (revision === toggleRevision) setState({ busy: false });
  }
}

export const useFloatingOrbStore = create<FloatingOrbState>((set, get) => ({
  settings: {
    enabled: false,
    position: null,
    sizePercent: 30,
    opacity: 100,
    glassEnabled: false,
    glassMaterial: "sidebar",
    glassTint: 8,
    glassBorder: 0,
    autoEnter: false,
  },
  busy: false,
  error: "",
  hydrate: (settings) => {
    settingsRevision += 1;
    set({ settings, error: "" });
  },
  setEnabled: (enabled) => toggle("enabled", CMD.setFloatingOrbEnabled, enabled),
  setAutoEnter: (enabled) => toggle("autoEnter", CMD.setFloatingOrbAutoEnter, enabled),
  updateAppearance: async (patch) => {
    const revision = ++appearanceRevision;
    const snapshotRevision = settingsRevision;
    const current = get().settings;
    const appearance = normalizeFloatingOrbAppearance({ ...current, ...patch });
    set({ settings: { ...current, ...appearance }, error: "" });
    try {
      const settings = await cmd<FloatingOrbSettings>(CMD.setFloatingOrbAppearance, { ...appearance });
      if (revision === appearanceRevision && snapshotRevision === settingsRevision) {
        set({ settings, error: "" });
      }
    } catch (error) {
      if (revision === appearanceRevision) {
        set({ ...(snapshotRevision === settingsRevision ? { settings: current } : {}), error: String(error) });
      }
      throw error;
    }
  },
}));
