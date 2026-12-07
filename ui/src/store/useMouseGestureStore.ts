import { create } from "zustand";
import { CMD, cmd, type MouseGestureMode, type MouseGestureSnapshot } from "@/lib/tauri";

export type MouseGestureErrorTarget = "shake" | "rapidClick";

interface MouseGestureState {
  settings: MouseGestureSnapshot;
  busy: boolean;
  error: string;
  errorTarget: MouseGestureErrorTarget;
  hydrate: (settings: MouseGestureSnapshot) => void;
  update: (
    patch: Partial<
      Pick<
        MouseGestureSnapshot,
        "enabled" | "mode" | "sensitivity" | "rapidClickEnabled" | "rapidClickCount" | "rapidClickInputOnly"
      >
    >,
  ) => Promise<void>;
}

let updateRevision = 0;

function targetForSnapshot(settings: MouseGestureSnapshot): MouseGestureErrorTarget {
  return !settings.enabled && settings.rapidClickEnabled ? "rapidClick" : "shake";
}

export const useMouseGestureStore = create<MouseGestureState>((set, get) => ({
  settings: {
    enabled: false,
    mode: "confirm" as MouseGestureMode,
    sensitivity: 50,
    rapidClickEnabled: false,
    rapidClickCount: 4,
    rapidClickInputOnly: true,
    available: false,
    error: null,
  },
  busy: false,
  error: "",
  errorTarget: "shake",
  hydrate: (settings) => set({ settings, error: settings.error || "", errorTarget: targetForSnapshot(settings) }),
  update: async (patch) => {
    const revision = ++updateRevision;
    const previous = get().settings;
    const isRapidClickPatch =
      patch.rapidClickEnabled !== undefined
      || patch.rapidClickCount !== undefined
      || patch.rapidClickInputOnly !== undefined;
    const target: MouseGestureErrorTarget = isRapidClickPatch && patch.enabled === undefined
      ? "rapidClick"
      : "shake";
    const next = {
      enabled: patch.enabled ?? previous.enabled,
      mode: patch.mode ?? previous.mode,
      sensitivity: Math.max(0, Math.min(100, Math.round(patch.sensitivity ?? previous.sensitivity))),
      rapidClickEnabled: patch.rapidClickEnabled ?? previous.rapidClickEnabled,
      rapidClickCount: Math.max(3, Math.min(10, Math.round(patch.rapidClickCount ?? previous.rapidClickCount))),
      rapidClickInputOnly: patch.rapidClickInputOnly ?? previous.rapidClickInputOnly,
    };
    set({ busy: true, error: "", errorTarget: target, settings: { ...previous, ...next } });
    try {
      const settings = await cmd<MouseGestureSnapshot>(CMD.setMouseGestureSettings, next);
      if (revision === updateRevision) set({ settings, error: settings.error || "", errorTarget: target });
    } catch (error) {
      if (revision === updateRevision) set({ settings: previous, error: String(error), errorTarget: target });
      throw error;
    } finally {
      if (revision === updateRevision) set({ busy: false });
    }
  },
}));
