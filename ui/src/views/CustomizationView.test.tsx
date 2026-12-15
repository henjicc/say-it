import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const cmdMock = vi.fn();
vi.mock("@/lib/tauri", () => ({
  CMD: {
    updateAppSettings: "update_app_settings",
    customizationSyncProviders: "customization_sync_providers",
    customizationPullFromProvider: "customization_pull_from_provider",
    customizationClearProviders: "customization_clear_providers",
  },
  cmd: (...args: unknown[]) => cmdMock(...args),
}));

vi.mock("@/views/McpIntegrationSection", () => ({
  PersonaProposalBanner: () => null,
}));

const { hydrateCustomizationPrefs, useCustomizationStore } = await import("@/store/useCustomizationStore");
const { HotwordsTab, PersonaModal } = await import("./CustomizationView");

describe("CustomizationView IME 组合态兼容", () => {
  beforeEach(() => {
    cmdMock.mockReset();
    cmdMock.mockResolvedValue(undefined);
    hydrateCustomizationPrefs({ hotwords: [{ text: "旧词", weight: 4 }], contextTemplate: "" });
  });

  afterEach(cleanup);

  it("个性设定个人背景在中文输入法组合态期间不触发异步写盘，选词上屏后再提交", async () => {
    render(<PersonaModal open onClose={() => undefined} initialTab="background" />);

    const textarea = screen.getByRole("textbox", { name: "个人背景" }) as HTMLTextAreaElement;
    fireEvent.compositionStart(textarea);
    fireEvent.change(textarea, { target: { value: "ni'ha" } });
    fireEvent.change(textarea, { target: { value: "ni'hao" } });

    expect(textarea.value).toBe("ni'hao");
    expect(screen.getByText("6 / 400")).toBeTruthy();
    expect(cmdMock).not.toHaveBeenCalled();

    fireEvent.change(textarea, { target: { value: "你好" } });
    fireEvent.compositionEnd(textarea);

    expect(textarea.value).toBe("你好");
    expect(useCustomizationStore.getState().prefs.contextTemplate).toBe("你好");
    await waitFor(() => {
      expect(cmdMock).toHaveBeenCalledTimes(1);
    });
    expect(cmdMock).toHaveBeenCalledWith("update_app_settings", {
      domain: "customization",
      value: expect.objectContaining({ contextTemplate: "你好" }),
    });
  });

  it("热词行内输入框在中文输入法组合态期间不把拼音写入 store", async () => {
    render(<HotwordsTab />);

    const input = screen.getByRole("textbox", { name: "第 1 个热词" }) as HTMLInputElement;
    fireEvent.compositionStart(input);
    fireEvent.change(input, { target: { value: "ni'hao" } });

    expect(input.value).toBe("ni'hao");
    expect(useCustomizationStore.getState().prefs.hotwords[0].text).toBe("旧词");
    expect(cmdMock).not.toHaveBeenCalled();

    fireEvent.change(input, { target: { value: "你好" } });
    fireEvent.compositionEnd(input);

    expect(useCustomizationStore.getState().prefs.hotwords[0].text).toBe("你好");
    await waitFor(() => {
      expect(cmdMock).toHaveBeenCalledTimes(1);
    });
  });
});
