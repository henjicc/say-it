import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QuickSnippetsPanel } from "./QuickSnippetsPanel";
import { useDictPrefs } from "@/store/useDictPrefs";

const cmdMock = vi.fn();

vi.mock("@/lib/tauri", () => ({
  CMD: {
    updateAppSettings: "update_app_settings",
    testQuickSnippetMatch: "test_quick_snippet_match",
  },
  cmd: (...args: unknown[]) => cmdMock(...args),
}));

describe("QuickSnippetsPanel", () => {
  beforeEach(() => {
    cmdMock.mockReset();
    cmdMock.mockResolvedValue(undefined);
    const current = useDictPrefs.getState().prefs;
    useDictPrefs.setState({
      prefs: {
        ...current,
        snippetsEnabled: true,
        snippetsHomophoneMatch: true,
        snippets: [],
      },
    });
  });

  afterEach(() => {
    cleanup();
  });

  it("supports creating a snippet with dynamic variable insertion and deleting it", async () => {
    render(<QuickSnippetsPanel />);

    fireEvent.click(screen.getByRole("button", { name: /新建短语/ }));

    fireEvent.change(screen.getByPlaceholderText(/我的邮箱/), {
      target: { value: "日报开头" },
    });
    fireEvent.change(screen.getByPlaceholderText(/常用邮箱/), {
      target: { value: "写日报、今日汇报" },
    });
    fireEvent.change(screen.getByPlaceholderText(/yx/), {
      target: { value: "RB-1!" },
    });
    fireEvent.change(screen.getByPlaceholderText(/填写要展开的完整内容/), {
      target: { value: "汇报时间：" },
    });
    fireEvent.click(screen.getByRole("button", { name: "+日期" }));

    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => {
      const saved = useDictPrefs.getState().prefs.snippets;
      expect(saved).toHaveLength(1);
      expect(saved[0].trigger).toBe("日报开头");
      expect(saved[0].aliases).toEqual(["写日报", "今日汇报"]);
      expect(saved[0].shortcutCode).toBe("rb");
      expect(saved[0].content).toBe("汇报时间：{{date}}");
    });

    expect(screen.getByText("日报开头")).toBeTruthy();
    expect(screen.getByText("rb")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "删除 日报开头" }));
    await waitFor(() => {
      expect(useDictPrefs.getState().prefs.snippets).toHaveLength(0);
    });
  });

  it("preserves raw shortcut code input during IME composition and normalizes on compositionEnd", () => {
    render(<QuickSnippetsPanel />);
    fireEvent.click(screen.getByRole("button", { name: /新建短语/ }));

    const codeInput = screen.getByPlaceholderText(/yx/) as HTMLInputElement;
    fireEvent.compositionStart(codeInput);
    fireEvent.change(codeInput, { target: { value: "ni'hao" } });
    expect(codeInput.value).toBe("ni'hao");

    fireEvent.compositionEnd(codeInput, { currentTarget: { value: "ni'hao" } });
    expect(codeInput.value).toBe("nihao");
  });
});
