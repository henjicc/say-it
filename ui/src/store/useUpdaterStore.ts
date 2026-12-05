import { create } from "zustand";
import { CMD, EVT, cmd, cmdSilent, on, type UpdaterChannel, type UpdaterSnapshot } from "@/lib/tauri";

interface UpdaterStoreState {
  snapshot: UpdaterSnapshot | null;
  modalOpen: boolean;
  busyAction: string | null;
  actionError: string | null;
  applySnapshot: (snapshot: UpdaterSnapshot, options?: { autoPrompt?: boolean }) => void;
  refresh: () => Promise<UpdaterSnapshot | null>;
  checkForUpdates: (manual?: boolean) => Promise<UpdaterSnapshot | null>;
  downloadUpdate: () => Promise<void>;
  cancelDownload: () => Promise<void>;
  installUpdate: () => Promise<void>;
  revealFile: () => Promise<void>;
  setAutoCheck: (autoCheck: boolean) => Promise<void>;
  setChannel: (channel: UpdaterChannel) => Promise<void>;
  ignoreVersion: (version: string) => Promise<void>;
  openModal: () => void;
  closeModal: () => void;
}

export const useUpdaterStore = create<UpdaterStoreState>((set, get) => ({
  snapshot: null,
  modalOpen: false,
  busyAction: null,
  actionError: null,

  applySnapshot: (snapshot, options) => {
    let newlyPromptedVersion: string | null = null;
    set((prev) => {
      let modalOpen = prev.modalOpen;
      const available = snapshot.available;
      if (
        options?.autoPrompt
        && available
        && (snapshot.phase === "available" || snapshot.phase === "ready")
        && snapshot.ignoredVersion !== available.version
        && snapshot.promptedVersion !== available.version
        && !prev.modalOpen
      ) {
        modalOpen = true;
        newlyPromptedVersion = available.version;
      }
      if (!available && modalOpen && (snapshot.phase === "upToDate" || snapshot.phase === "idle")) {
        modalOpen = false;
      }
      return {
        snapshot,
        modalOpen,
        actionError: snapshot.phase === "error" ? prev.actionError : null,
      };
    });
    if (newlyPromptedVersion) {
      void cmdSilent(CMD.dismissAppUpdatePrompt, { version: newlyPromptedVersion });
    }
  },

  refresh: async () => {
    try {
      const snapshot = await cmd<UpdaterSnapshot>(CMD.getUpdaterStatus);
      get().applySnapshot(snapshot, { autoPrompt: true });
      return snapshot;
    } catch {
      return null;
    }
  },

  checkForUpdates: async (manual = true) => {
    set({ actionError: null });
    try {
      const snapshot = await cmd<UpdaterSnapshot>(CMD.checkForUpdates, { manual });
      get().applySnapshot(snapshot, { autoPrompt: !manual });
      if (manual && snapshot.available && (snapshot.phase === "available" || snapshot.phase === "ready")) {
        set({ modalOpen: true });
        void cmdSilent(CMD.dismissAppUpdatePrompt, { version: snapshot.available.version });
      }
      return snapshot;
    } catch (error) {
      set({ actionError: String(error) });
      return null;
    }
  },

  downloadUpdate: async () => {
    set({ actionError: null });
    try {
      const snapshot = await cmd<UpdaterSnapshot>(CMD.downloadAppUpdate);
      get().applySnapshot(snapshot);
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  cancelDownload: async () => {
    set({ actionError: null });
    try {
      const snapshot = await cmd<UpdaterSnapshot>(CMD.cancelAppUpdateDownload);
      get().applySnapshot(snapshot);
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  installUpdate: async () => {
    set({ busyAction: "installing", actionError: null });
    try {
      await cmd(CMD.installAppUpdate);
    } catch (error) {
      set({ actionError: String(error) });
    } finally {
      set({ busyAction: null });
    }
  },

  revealFile: async () => {
    set({ actionError: null });
    try {
      await cmd(CMD.revealAppUpdateFile);
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  setAutoCheck: async (autoCheck) => {
    set({ actionError: null });
    try {
      await cmd(CMD.updateAppSettings, { domain: "updater", value: { autoCheck } });
      await get().refresh();
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  setChannel: async (channel) => {
    const current = get().snapshot;
    if (current) {
      if (current.phase === "downloading" || current.phase === "verifying" || current.phase === "checking") {
        return;
      }
      if (current.effectiveChannel === channel && current.channelPreference === channel) {
        return;
      }
    }
    set({ actionError: null });
    try {
      await cmd(CMD.updateAppSettings, {
        domain: "updater",
        value: { channel, ignoredVersion: null },
      });
      await get().checkForUpdates(false);
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  ignoreVersion: async (version) => {
    set({ actionError: null, modalOpen: false });
    void cmdSilent(CMD.dismissAppUpdatePrompt, { version });
    try {
      await cmd(CMD.updateAppSettings, {
        domain: "updater",
        value: { ignoredVersion: version },
      });
      await get().refresh();
    } catch (error) {
      set({ actionError: String(error) });
    }
  },

  openModal: () => {
    const version = get().snapshot?.available?.version;
    set({ modalOpen: true, actionError: null });
    if (version) {
      void cmdSilent(CMD.dismissAppUpdatePrompt, { version });
    }
  },

  closeModal: () => {
    const version = get().snapshot?.available?.version;
    set({ modalOpen: false });
    if (version) {
      void cmdSilent(CMD.dismissAppUpdatePrompt, { version });
    }
  },
}));

export function subscribeUpdaterEvents(): Promise<() => void> {
  return on<UpdaterSnapshot>(EVT.updaterStateChanged, (snapshot) => {
    useUpdaterStore.getState().applySnapshot(snapshot, { autoPrompt: true });
  });
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function formatUpdateSource(source?: "cnb" | "github" | null): string {
  if (source === "cnb") return "CNB 国内镜像";
  if (source === "github") return "GitHub";
  return "";
}
