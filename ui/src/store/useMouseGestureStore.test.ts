import { beforeEach, describe, expect, it, vi } from "vitest";

const { cmd } = vi.hoisted(() => ({ cmd: vi.fn() }));

vi.mock("@/lib/tauri", () => ({
  CMD: { setMouseGestureSettings: "set_mouse_gesture_settings" },
  cmd,
}));

import { useMouseGestureStore } from "./useMouseGestureStore";

const defaults = {
  enabled: false,
  mode: "confirm" as const,
  sensitivity: 50,
  rapidClickEnabled: false,
  rapidClickCount: 4,
  rapidClickInputOnly: true,
  available: false,
  error: null,
};

describe("mouse gesture store", () => {
  beforeEach(() => {
    cmd.mockReset();
    useMouseGestureStore.setState({ settings: defaults, busy: false, error: "", errorTarget: "shake" });
  });

  it("hydrates the persisted snapshot", () => {
    useMouseGestureStore.getState().hydrate({
      enabled: true,
      mode: "direct",
      sensitivity: 75,
      rapidClickEnabled: true,
      rapidClickCount: 4,
      rapidClickInputOnly: false,
      available: true,
      error: null,
    });
    expect(useMouseGestureStore.getState().settings).toMatchObject({
      enabled: true,
      mode: "direct",
      sensitivity: 75,
      rapidClickEnabled: true,
      rapidClickCount: 4,
      rapidClickInputOnly: false,
    });
  });

  it("clamps sensitivity and atomically saves the full setting", async () => {
    cmd.mockResolvedValue({
      enabled: true,
      mode: "confirm",
      sensitivity: 100,
      rapidClickEnabled: true,
      rapidClickCount: 10,
      rapidClickInputOnly: false,
      available: true,
      error: null,
    });
    await useMouseGestureStore.getState().update({
      enabled: true,
      sensitivity: 140,
      rapidClickEnabled: true,
      rapidClickCount: 99,
      rapidClickInputOnly: false,
    });
    expect(cmd).toHaveBeenCalledWith("set_mouse_gesture_settings", {
      enabled: true,
      mode: "confirm",
      sensitivity: 100,
      rapidClickEnabled: true,
      rapidClickCount: 10,
      rapidClickInputOnly: false,
    });
  });

  it("attributes failure to rapidClick when enabling rapid click fails from both-off state", async () => {
    cmd.mockRejectedValueOnce("permission denied");
    await expect(useMouseGestureStore.getState().update({ rapidClickEnabled: true })).rejects.toBe("permission denied");
    expect(useMouseGestureStore.getState()).toMatchObject({
      settings: defaults,
      error: "permission denied",
      errorTarget: "rapidClick",
    });
  });
});
