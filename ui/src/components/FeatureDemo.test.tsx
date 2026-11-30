import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { FeatureDemo } from "./FeatureDemo";

const cmdMock = vi.fn().mockResolvedValue(undefined);
vi.mock("@/lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/tauri")>();
  return {
    ...actual,
    cmd: (...args: unknown[]) => cmdMock(...args),
    on: vi.fn().mockResolvedValue(() => {}),
  };
});

describe("FeatureDemo interactive try mode", () => {
  it("advances steps with real dictation phases, toggles inline demo flag, and resumes demo on blur", () => {
    cmdMock.mockClear();
    const { container, rerender } = render(
      <FeatureDemo kind="dictate" keyLabel="Caps Lock" interactive phase="idle" />,
    );

    fireEvent.click(screen.getByRole("button", { name: "点这里试说一句" }));
    expect(cmdMock).toHaveBeenCalledWith("set_dictation_inline_demo", { active: true });
    const input = screen.getByLabelText("现场试说");
    expect(container.querySelector(".fd-s1")?.className).toContain("is-active");
    expect(container.querySelector(".fd-key.is-live")?.textContent).toBe("Caps Lock");

    rerender(<FeatureDemo kind="dictate" keyLabel="Caps Lock" interactive phase="recording" liveText="你好世界" />);
    expect(container.querySelector(".fd-s1")?.className).toContain("is-done");
    expect(container.querySelector(".fd-s2")?.className).toContain("is-active");
    expect(container.querySelector(".fd-key.is-live")?.className).toContain("is-pressed");
    expect(container.querySelector(".fd-cap.is-live")?.className).toContain("is-recording");
    expect(container.querySelectorAll(".fd-wave.is-live i")).toHaveLength(15);
    expect(container.querySelector(".fd-bub.is-live")?.textContent).toBe("你好世界");

    // 录音/识别中短暂失焦不应退出试说态
    fireEvent.blur(input);
    expect(screen.getByLabelText("现场试说")).toBeTruthy();

    rerender(<FeatureDemo kind="dictate" keyLabel="Caps Lock" interactive phase="finishing" />);
    expect(container.querySelector(".fd-s2")?.className).toContain("is-active");
    expect(container.querySelector(".fd-cap.is-live")?.className).toContain("is-processing");

    fireEvent.change(input, { target: { value: "你好世界" } });
    rerender(<FeatureDemo kind="dictate" keyLabel="Caps Lock" interactive phase="idle" />);
    expect(container.querySelector(".fd-s1")?.className).toContain("is-done");
    expect(container.querySelector(".fd-s2")?.className).toContain("is-done");
    expect(container.querySelector(".fd-s3")?.className).toContain("is-active");

    fireEvent.blur(input);
    expect(screen.getByRole("button", { name: "点这里试说一句" })).toBeTruthy();
    expect(cmdMock).toHaveBeenLastCalledWith("set_dictation_inline_demo", { active: false });
  });
});
