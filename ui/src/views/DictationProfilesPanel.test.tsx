// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useDictationStore } from "@/store/useDictationStore";
import { useDictPrefs } from "@/store/useDictPrefs";
import type { DictationProfile } from "@/features/dictation/hotkeys";

const updateDictationProfilesMock = vi.fn(async (next: DictationProfile[]) => {
  useDictationStore.setState({ profiles: next });
});

vi.mock("@/lib/tauri", () => ({
  CMD: new Proxy({}, { get: (_target, key) => String(key) }),
  cmd: vi.fn(async () => []),
  cmdSilent: vi.fn(),
}));

vi.mock("@/features/dictation/hotkeys", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/features/dictation/hotkeys")>();
  return {
    ...actual,
    updateDictationProfiles: (next: DictationProfile[]) => updateDictationProfilesMock(next),
  };
});

const { DictationProfilesPanel } = await import("./DictationProfilesPanel");

afterEach(() => {
  cleanup();
});

beforeEach(() => {
  updateDictationProfilesMock.mockClear();
  useDictationStore.setState({ profiles: [] });
  useDictPrefs.setState((state) => ({
    ...state,
    prefs: { ...state.prefs, smartProcessingEnabled: true, smartProcessingMinChars: 140 },
  }));
});

describe("DictationProfilesPanel", () => {
  it("空态明确提示未配置方案并提供可添加预设，点击私密聊天即可创建并展示关键覆盖摘要", () => {
    render(<DictationProfilesPanel />);

    expect(screen.getByText(/当前还没有听写方案/)).toBeTruthy();
    expect(screen.getAllByText("添加预设")).toHaveLength(3);
    expect(screen.getByText("原文直出")).toBeTruthy();
    expect(screen.getByText("私密聊天")).toBeTruthy();
    expect(screen.getByText("正式文档")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /私密聊天/ }));

    expect(updateDictationProfilesMock).toHaveBeenCalledTimes(1);
    const created = updateDictationProfilesMock.mock.calls[0][0][0];
    expect(created.name).toBe("私密聊天");
    expect(created.activeAppContextEnabled).toBe(false);
    expect(created.polishLevel).toBe("light");
    expect(created.autoIntentEnabled).toBe(false);
    expect(created.matchers.length).toBeGreaterThanOrEqual(2);

    expect(screen.getByText(/关读屏 · 智能\+本地 · 轻整理 · 仅听写/)).toBeTruthy();
  });

  it("从预设创建下拉菜单带开合动画状态，选择后收起", () => {
    render(<DictationProfilesPanel />);

    fireEvent.click(screen.getByRole("button", { name: "从预设创建" }));
    const menu = screen.getByRole("menu", { name: "推荐听写方案预设" });
    expect(menu.className).toContain("dropdown-menu-panel");
    expect(menu.getAttribute("data-state")).toBe("open");

    fireEvent.click(screen.getByRole("menuitem", { name: /原文直出/ }));
    expect(menu.getAttribute("data-state")).toBe("closed");
    expect(updateDictationProfilesMock).toHaveBeenCalledTimes(1);
  });

  it("支持展开分组并按需覆盖输出配置", () => {
    render(<DictationProfilesPanel />);
    fireEvent.click(screen.getByRole("button", { name: /原文直出/ }));

    expect(screen.getByText(/关读屏 · 原文直出/)).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: "逐字输入" }));

    const updated = useDictationStore.getState().profiles[0];
    expect(updated.injectMethod).toBe("type");
    expect(screen.getByText(/关读屏 · 原文直出 · 逐字输入/)).toBeTruthy();
  });

  it("保存失败时在页面显式展示错误提示", async () => {
    updateDictationProfilesMock.mockRejectedValueOnce(new Error("模板不存在"));
    render(<DictationProfilesPanel />);
    fireEvent.click(screen.getByRole("button", { name: /新建方案/ }));

    expect(await screen.findByRole("alert")).toHaveTextContent(/模板不存在/);
  });
});
