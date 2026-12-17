import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ShortcutRecorder } from "./ShortcutRecorder";
import { handleCaptureLockKey, isCapturing, shortcutLabel, type ShortcutCombo } from "./hotkeys";

vi.mock("@/lib/tauri", () => ({
  CMD: { setHotkeyCapturing: "set_hotkey_capturing" },
  cmd: vi.fn(),
  cmdSilent: vi.fn(),
}));

afterEach(cleanup);

const empty: ShortcutCombo = { keyCode: "", ctrl: false, shift: false, alt: false, meta: false, capsLock: false };
const saved: ShortcutCombo = { ...empty, keyCode: "CapsLock" };

describe("快捷键设置组件", () => {
  it("空值可开始录制，按住修饰键显示实时预览，完整按下后保存", () => {
    const onChange = vi.fn();
    render(<ShortcutRecorder value={empty} onChange={onChange} />);
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    fireEvent.keyDown(window, { code: "ControlLeft", ctrlKey: true });
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByText("Ctrl + …")).toBeVisible();
    fireEvent.keyDown(window, { code: "KeyK", ctrlKey: true });
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "KeyK", ctrl: true });
    expect(isCapturing()).toBe(false);
  });

  it("支持 Caps Lock 作为修饰键录制组合，以及单独轻按录为 Caps Lock", () => {
    const onChange = vi.fn();
    render(<ShortcutRecorder value={empty} onChange={onChange} />);
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    act(() => handleCaptureLockKey(0x14, true));
    expect(screen.getByText("Caps Lock + …")).toBeVisible();
    fireEvent.keyDown(window, { code: "KeyT" });
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "KeyT", capsLock: true });

    onChange.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    act(() => handleCaptureLockKey(0x14, true));
    act(() => handleCaptureLockKey(0x90, true));
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "NumLock", capsLock: true });

    onChange.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    act(() => handleCaptureLockKey(0x14, true));
    act(() => handleCaptureLockKey(0x14, false));
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "CapsLock", capsLock: false });
  });

  it("支持单独录制右 Alt，也支持右 Alt 与其他键组合，按住左 Alt 再按右 Alt 不误录为单键", () => {
    const onChange = vi.fn();
    render(<ShortcutRecorder value={empty} onChange={onChange} />);
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    fireEvent.keyDown(window, { code: "AltRight", altKey: true });
    expect(screen.getByText("右 Alt + …")).toBeVisible();
    fireEvent.keyUp(window, { code: "AltRight", altKey: false });
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "AltRight" });

    onChange.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    fireEvent.keyDown(window, { code: "AltLeft", altKey: true });
    fireEvent.keyDown(window, { code: "AltRight", altKey: true });
    fireEvent.keyUp(window, { code: "AltRight", altKey: true });
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { code: "KeyD", altKey: true });
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "KeyD", alt: true });
  });

  it("格式化 Caps Lock 组合、标点键和小键盘键名", () => {
    expect(shortcutLabel({ ...empty, keyCode: "KeyT", capsLock: true })).toBe("Caps Lock + T");
    expect(shortcutLabel({ ...empty, keyCode: "Minus", ctrl: true })).toBe("Ctrl + -");
    expect(shortcutLabel({ ...empty, keyCode: "Numpad5", capsLock: true })).toBe("Caps Lock + Num 5");
    expect(shortcutLabel({ ...empty, keyCode: "NumpadAdd" })).toBe("Num +");
    expect(shortcutLabel({ ...empty, keyCode: "MouseMiddle" })).toBe("鼠标中键");
    expect(shortcutLabel({ ...empty, keyCode: "MouseX1" })).toBe("鼠标侧键 1 (X1)");
    expect(shortcutLabel({ ...empty, keyCode: "MouseX2", ctrl: true })).toBe("Ctrl + 鼠标侧键 2 (X2)");
    expect(shortcutLabel({ ...empty, keyCode: "NumpadEnter" })).toBe("Num Enter");
    expect(shortcutLabel({ ...empty, keyCode: "ContextMenu" })).toBe("菜单键");
    expect(shortcutLabel({ ...empty, keyCode: "MetaRight" })).toBe("右 Win");
    expect(shortcutLabel({ ...empty, keyCode: "LaunchApp2" })).toBe("计算器键");
    expect(shortcutLabel({ ...empty, keyCode: "MediaPlayPause" })).toBe("播放/暂停");
    expect(shortcutLabel({ ...empty, keyCode: "MediaTrackNext", ctrl: true })).toBe("Ctrl + 下一曲");
  });

  it("支持通过原生钩子回传录制媒体键、鼠标中键、外设 F13 组合键与独立右 Win", () => {
    const onChange = vi.fn();
    render(<ShortcutRecorder value={empty} onChange={onChange} />);
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    act(() => handleCaptureLockKey(0xb3, true));
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "MediaPlayPause" });
    expect(isCapturing()).toBe(false);

    // 模拟 Logi Options+ 原子发送 Ctrl+Shift+F13：原生钩子携带修饰键位图直接合并，无需依赖 WebView 先收到修饰键 keydown。
    onChange.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    act(() => handleCaptureLockKey(0x7c, true, 1 | 2));
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "F13", ctrl: true, shift: true });
    expect(isCapturing()).toBe(false);

    // 鼠标中键录制（DOM 与原生钩子均支持）。
    onChange.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    fireEvent.mouseDown(window, { button: 1 });
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "MouseMiddle" });
    expect(isCapturing()).toBe(false);

    // 右 Win 单独轻按录为 MetaRight，按住右 Win 再按 K 录为 Win + K；
    // 按住右 Win 再按右 Alt/Ctrl 时不丢失 Win 也不误录为独立修饰键。
    onChange.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    act(() => handleCaptureLockKey(0x5c, true, 0));
    expect(screen.getByText("右 Win + …")).toBeVisible();
    act(() => handleCaptureLockKey(0x5c, false, 0));
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "MetaRight" });

    onChange.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    act(() => handleCaptureLockKey(0x5c, true, 0));
    fireEvent.keyDown(window, { code: "KeyK" });
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "KeyK", meta: true });

    onChange.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    act(() => handleCaptureLockKey(0x5c, true, 0));
    fireEvent.keyDown(window, { code: "AltRight", altKey: true });
    fireEvent.keyUp(window, { code: "AltRight", altKey: false });
    expect(onChange).not.toHaveBeenCalled();
    act(() => handleCaptureLockKey(0x5c, false, 0));
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { code: "Escape" });

    onChange.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    fireEvent.keyDown(window, { code: "ControlLeft", ctrlKey: true });
    act(() => handleCaptureLockKey(0xb2, true));
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "MediaStop", ctrl: true });
    expect(isCapturing()).toBe(false);
  });

  it("支持录制鼠标侧键 X1 与 X2（含原生钩子回传和修饰键组合）", () => {
    const onChange = vi.fn();
    render(<ShortcutRecorder value={empty} onChange={onChange} />);
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    fireEvent.mouseDown(window, { button: 3 });
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "MouseX1" });
    expect(isCapturing()).toBe(false);

    onChange.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "快捷键：点击设置" }));
    fireEvent.keyDown(window, { code: "ControlLeft", ctrlKey: true });
    act(() => handleCaptureLockKey(0x06, true));
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "MouseX2", ctrl: true });
    expect(isCapturing()).toBe(false);
  });

  it("点击右侧清除按钮可清空快捷键，录制中点击可取消并保留原值", () => {
    const onChange = vi.fn();
    const onClear = vi.fn();
    render(<ShortcutRecorder value={saved} onChange={onChange} onClear={onClear} />);
    fireEvent.click(screen.getByRole("button", { name: "清除快捷键" }));
    expect(onClear).toHaveBeenCalledTimes(1);
    expect(isCapturing()).toBe(false);

    fireEvent.click(screen.getByRole("button", { name: "快捷键：Caps Lock" }));
    expect(isCapturing()).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "取消录制快捷键" }));
    expect(screen.getByRole("button", { name: "快捷键：Caps Lock" })).toBeVisible();
    expect(onChange).not.toHaveBeenCalled();
    expect(isCapturing()).toBe(false);
  });

  it("Delete 在未录制时清除，录制时仍可作为快捷键", () => {
    const onChange = vi.fn();
    const onClear = vi.fn();
    render(<ShortcutRecorder value={saved} onChange={onChange} onClear={onClear} />);
    const field = screen.getByRole("button", { name: "快捷键：Caps Lock" });
    fireEvent.keyDown(field, { key: "Delete", code: "Delete" });
    expect(onClear).toHaveBeenCalledTimes(1);
    fireEvent.click(field);
    fireEvent.keyDown(field, { key: "Delete", code: "Delete" });
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...empty, keyCode: "Delete" });
    expect(onClear).toHaveBeenCalledTimes(1);
  });

  it("录制中切换到禁用或卸载时释放热键捕获", () => {
    const onChange = vi.fn();
    const onClear = vi.fn();
    const { rerender, unmount } = render(<ShortcutRecorder value={saved} onChange={onChange} onClear={onClear} />);
    fireEvent.click(screen.getByRole("button", { name: "快捷键：Caps Lock" }));
    rerender(<ShortcutRecorder value={saved} onChange={onChange} onClear={onClear} disabled />);
    expect(isCapturing()).toBe(false);
    expect(screen.getByRole("button", { name: "清除快捷键" })).toBeDisabled();
    rerender(<ShortcutRecorder value={saved} onChange={onChange} onClear={onClear} />);
    fireEvent.click(screen.getByRole("button", { name: "快捷键：Caps Lock" }));
    unmount();
    expect(isCapturing()).toBe(false);
    fireEvent.keyDown(window, { code: "KeyK" });
    expect(onChange).not.toHaveBeenCalled();
  });

  it("离开组件或窗口时取消，不把后续输入录入快捷键", () => {
    const onChange = vi.fn();
    render(<ShortcutRecorder value={saved} onChange={onChange} />);
    const field = screen.getByRole("button", { name: "快捷键：Caps Lock" });
    fireEvent.click(field);
    fireEvent.blur(field, { relatedTarget: document.body });
    expect(isCapturing()).toBe(false);
    fireEvent.click(field);
    fireEvent.blur(window);
    expect(isCapturing()).toBe(false);
    fireEvent.keyDown(window, { code: "KeyK" });
    expect(onChange).not.toHaveBeenCalled();
  });
});
