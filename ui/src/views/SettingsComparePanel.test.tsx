import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useCompareStore } from "@/store/useCompareStore";

const hardAbortCompare = vi.fn(() => Promise.resolve());
vi.mock("@/features/compare/controller", () => ({
  hardAbortCompare: () => hardAbortCompare(),
  startCompare: vi.fn(),
  stopCompare: vi.fn(),
}));
vi.mock("@/components/compare/SourcePicker", () => ({
  SourcePicker: () => <div />,
}));
vi.mock("@/components/compare/ModelGrid", () => ({
  ModelGrid: () => <div />,
}));

const { SettingsComparePanel } = await import("./SettingsComparePanel");

beforeEach(() => {
  hardAbortCompare.mockClear();
  useCompareStore.setState({ phase: "idle", globalError: "", playbackProgress: null });
});

afterEach(cleanup);

describe("SettingsComparePanel 卸载清理", () => {
  it("空闲状态下离开模型对比页不会触发取消", () => {
    const { unmount } = render(<SettingsComparePanel />);
    unmount();
    expect(hardAbortCompare).not.toHaveBeenCalled();
  });

  it("录音或对比进行中离开页面会触发取消", () => {
    useCompareStore.setState({ phase: "recording" });
    const { unmount } = render(<SettingsComparePanel />);
    unmount();
    expect(hardAbortCompare).toHaveBeenCalledTimes(1);
  });
});
