import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EMPTY_SHORTCUT, loadDictationSettings, setMainShortcut, setShortPressSettings } from "@/features/dictation/hotkeys";
import { TriggerStep } from "@/components/onboarding/TriggerStep";
import { CMD, cmd } from "@/lib/tauri";
import { useDictationStore } from "@/store/useDictationStore";
import { ShortPressRows, supportsShortPress } from "./ShortPressRows";

const platform = vi.hoisted(() => ({ mac: false }));
vi.mock("@/lib/platform", async (original) => ({
  ...await original<typeof import("@/lib/platform")>(),
  get isWindows() { return !platform.mac; },
  get isMacOS() { return platform.mac; },
}));
vi.mock("@/lib/tauri", () => ({
  CMD: { getDictationSettings: "get_dictation_settings", setDictationSettings: "set_dictation_settings" },
  cmd: vi.fn(),
  cmdSilent: vi.fn(),
}));

afterEach(cleanup);

const x1 = { ...EMPTY_SHORTCUT, keyCode: "MouseX1", triggerMode: "pressHold" as const };
const x2 = { ...x1, keyCode: "MouseX2" };

describe.each(["Windows", "macOS"])("%s 侧键短按取消听写", (os) => {
  beforeEach(() => { platform.mac = os === "macOS"; });

  it("逐项显示按住侧键的设置，同组合已有单击动作时保留单击优先", () => {
    const toggle = { ...x1, triggerMode: "toggle" as const };
    const bindings = [x1, x2, toggle];
    expect(supportsShortPress({ ...x1, keyCode: "KeyA" }, [])).toBe(false);
    expect(supportsShortPress({ ...x2, enabled: false }, [])).toBe(false);
    expect(supportsShortPress(toggle, bindings)).toBe(false);
    expect(supportsShortPress(x1, [x1, x2])).toBe(true);
    expect(supportsShortPress({ ...x1, keyCode: "MouseX3" }, [])).toBe(false);
    expect(supportsShortPress(x1, bindings)).toBe(false);
    expect(supportsShortPress(x2, bindings)).toBe(true);
    expect(supportsShortPress({ ...x1, shift: true }, bindings)).toBe(true);
  });

  it.each(["MouseX1", "MouseX2"])("引导页仅在 %s 按住时显示主键设置，保留备用键", async (keyCode) => {
    const extra = { ...x2, id: "other", ctrl: true, shortPressPassthrough: true, shortPressMs: 350 };
    vi.mocked(cmd).mockResolvedValueOnce({
      key_code: keyCode, extra_shortcuts: [extra],
      profiles: [{ id: "profile", keyCode, enabled: false, triggerMode: "toggle" }],
    });
    await loadDictationSettings();
    render(<TriggerStep error="" permissions={{
      needed: platform.mac, loaded: true, textInputReady: true, inputMonitoringReady: true,
      screenRecordingReady: true, microphoneDenied: false, check: vi.fn(), errors: {},
      requesting: false, refresh: vi.fn(), requestTextInput: vi.fn(), openSettings: vi.fn(),
    }} />);
    expect(screen.queryByRole("switch")).toBeNull();
    fireEvent.click(screen.getByRole("radio", { name: "按住说话" }));
    fireEvent.click(await screen.findByRole("switch", { name: "短按取消听写" }));
    const slider = screen.getByRole("slider", { name: "短按判定时长" });
    expect(slider).toHaveValue("500");
    fireEvent.change(slider, { target: { value: "700" } });
    await waitFor(() => expect(cmd).toHaveBeenLastCalledWith(CMD.setDictationSettings, {
      settings: expect.objectContaining({
        short_press_passthrough: true, short_press_ms: 700,
        extra_shortcuts: [expect.objectContaining(extra)],
      }),
    }));
    const profiles = useDictationStore.getState().profiles;
    act(() => useDictationStore.setState({ profiles: profiles.map((item) => ({ ...item, enabled: true })) }));
    expect(screen.queryByRole("switch")).toBeNull();
    act(() => useDictationStore.setState({ profiles }));
    expect(screen.getByRole("switch")).toBeChecked();
    act(() => useDictationStore.setState({
      extraShortcuts: [{ ...extra, keyCode, ctrl: false, triggerMode: "toggle" }],
    }));
    expect(screen.queryByRole("switch")).toBeNull();
  });

  it("主键和多条备用键按 ID 分别保存开关与时长", async () => {
    vi.mocked(cmd).mockResolvedValueOnce({
      key_code: "MouseX1", press_hold_mode: true, short_press_passthrough: true, short_press_ms: 800,
      extra_shortcuts: [
        { ...x2, id: "a", shift: true, shortPressPassthrough: true, shortPressMs: 350 },
        { ...x2, id: "b" },
      ],
    });
    await loadDictationSettings();
    render(<><ShortPressRows /><ShortPressRows extraId="a" /><ShortPressRows extraId="b" /></>);
    const switches = screen.getAllByRole("switch");
    expect(switches[2]).not.toBeChecked();
    fireEvent.click(switches[2]);
    const sliders = screen.getAllByRole("slider");
    expect(sliders[2]).toHaveValue("500");
    fireEvent.change(sliders[2], { target: { value: "950" } });
    fireEvent.click(switches[1]);
    await waitFor(() => expect(cmd).toHaveBeenLastCalledWith(CMD.setDictationSettings, {
      settings: expect.objectContaining({
        short_press_passthrough: true, short_press_ms: 800,
        extra_shortcuts: [
          expect.objectContaining({ id: "a", shortPressPassthrough: false, shortPressMs: 350 }),
          expect.objectContaining({ id: "b", shortPressPassthrough: true, shortPressMs: 950 }),
        ],
      }),
    }));
  });

  it("旧配置默认关闭，开启后编辑时长，换到 X2 保留数值", async () => {
    vi.mocked(cmd).mockResolvedValueOnce({ key_code: "MouseX1", press_hold_mode: true });
    await loadDictationSettings();
    render(<ShortPressRows />);
    expect(screen.queryByRole("slider")).toBeNull();
    fireEvent.click(screen.getByRole("switch", { name: "短按取消听写" }));
    const slider = screen.getByRole("slider", { name: "短按判定时长" });
    expect(slider).toHaveValue("500");
    fireEvent.change(slider, { target: { value: "650" } });
    await waitFor(() => expect(cmd).toHaveBeenLastCalledWith(CMD.setDictationSettings, {
      settings: expect.objectContaining({ short_press_passthrough: true, short_press_ms: 650 }),
    }));
    await act(async () => { await setMainShortcut(x2); });
    expect(cmd).toHaveBeenLastCalledWith(CMD.setDictationSettings, {
      settings: expect.objectContaining({ key_code: "MouseX2", short_press_passthrough: true, short_press_ms: 650 }),
    });
  });

  it("重载后沿用保存值，写入失败恢复该值", async () => {
    vi.mocked(cmd).mockResolvedValueOnce({ short_press_passthrough: true, short_press_ms: 900 });
    await loadDictationSettings();
    vi.mocked(cmd).mockRejectedValueOnce(new Error("write failed"));
    await expect(setShortPressSettings({ ms: 400 })).rejects.toThrow("write failed");
    expect(useDictationStore.getState()).toMatchObject({ shortPressPassthrough: true, shortPressMs: 900 });
  });
});
