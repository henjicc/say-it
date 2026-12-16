import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FeatureDemo } from "./FeatureDemo";

const cmdMock = vi.fn().mockResolvedValue(undefined);
const platform = vi.hoisted(() => ({ isMacOS: false }));

vi.mock("@/lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/tauri")>();
  return {
    ...actual,
    cmd: (...args: unknown[]) => cmdMock(...args),
    on: vi.fn().mockResolvedValue(() => {}),
  };
});

vi.mock("@/lib/platform", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/platform")>();
  return {
    ...actual,
    get isMacOS() {
      return platform.isMacOS;
    },
  };
});

describe("FeatureDemo interactive try mode", () => {
  afterEach(() => {
    cleanup();
    platform.isMacOS = false;
    cmdMock.mockReset().mockResolvedValue(undefined);
  });

  it("advances steps with real dictation phases, toggles inline demo flag, and resumes demo on blur", async () => {
    cmdMock.mockResolvedValue(false);
    const { container, rerender } = render(
      <FeatureDemo kind="dictate" keyLabel="Caps Lock" interactive phase="idle" />,
    );

    fireEvent.click(screen.getByRole("button", { name: "点这里试说一句" }));
    const input = await screen.findByLabelText("现场试说");
    await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("set_dictation_inline_demo", { active: true }));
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

  it("blocks interactive try on macOS until Accessibility is granted and auto-enters on focus", async () => {
    platform.isMacOS = true;
    let accessibilityStatus: "blocked" | "ready" = "blocked";
    cmdMock.mockImplementation(async (name: string) => {
      if (name === "get_setup_status") {
        return {
          checks: [
            { id: "permissions", title: "辅助功能", message: "", status: accessibilityStatus, action: "permissions" },
            { id: "microphone", title: "麦克风", message: "", status: "ready" },
          ],
        };
      }
      return undefined;
    });

    render(<FeatureDemo kind="dictate" keyLabel="Fn" interactive phase="idle" />);
    fireEvent.click(screen.getByRole("button", { name: "点这里试说一句" }));

    expect(await screen.findByText("开始试说前需要授予系统权限")).toBeTruthy();
    expect(screen.queryByLabelText("现场试说")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "授予权限" }));
    await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("request_setup_permissions"));

    accessibilityStatus = "ready";
    fireEvent.focus(window);
    expect(await screen.findByLabelText("现场试说")).toBeTruthy();
    await waitFor(() => expect(screen.queryByText("开始试说前需要授予系统权限")).toBeNull());
  });
});
