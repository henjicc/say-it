import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useMicLevel } from "./useMicLevel";

const cmdMock = vi.fn();

vi.mock("@/lib/tauri", () => ({
  CMD: {
    startBackendMic: "start_backend_mic",
    releaseBackendMic: "release_backend_mic",
    getBackendMicLevel: "get_backend_mic_level",
  },
  cmd: (...args: unknown[]) => cmdMock(...args),
}));

function Probe({ deviceName, processed }: { deviceName: string; processed?: boolean }) {
  const { level } = useMicLevel(deviceName, { processed });
  return <span data-testid="level">{level}</span>;
}

describe("useMicLevel", () => {
  beforeEach(() => {
    cmdMock.mockReset().mockImplementation(async (name: string) => {
      if (name === "get_backend_mic_level") return 0.12;
      return undefined;
    });
  });

  afterEach(async () => {
    cleanup();
    // 等待卸载触发的微任务与串行释放链收尾，避免影响下一用例状态。
    await Promise.resolve();
    await Promise.resolve();
  });

  it("shares one backend mic lease across concurrent subscribers and releases only when all unmount", async () => {
    const first = render(<Probe deviceName="" processed />);
    const second = render(<Probe deviceName="" />);

    await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("start_backend_mic", { deviceName: undefined }));
    expect(cmdMock.mock.calls.filter(([name]) => name === "start_backend_mic")).toHaveLength(1);

    first.unmount();
    await Promise.resolve();
    await Promise.resolve();
    expect(cmdMock).not.toHaveBeenCalledWith("release_backend_mic");

    second.unmount();
    await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("release_backend_mic"));
  });

  it("switches device directly without issuing an intermediate releaseBackendMic", async () => {
    const { rerender, unmount } = render(<Probe deviceName="Mic A" processed />);
    await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("start_backend_mic", { deviceName: "Mic A" }));

    rerender(<Probe deviceName="Mic B" processed />);
    await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("start_backend_mic", { deviceName: "Mic B" }));
    expect(cmdMock).not.toHaveBeenCalledWith("release_backend_mic");

    unmount();
    await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("release_backend_mic"));
  });

  it("releases the mic when the window becomes hidden and re-acquires when visible again", async () => {
    let hidden = false;
    const hiddenSpy = vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
    try {
      const { unmount } = render(<Probe deviceName="Mic A" processed />);
      await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("start_backend_mic", { deviceName: "Mic A" }));

      hidden = true;
      document.dispatchEvent(new Event("visibilitychange"));
      await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("release_backend_mic"));

      cmdMock.mockClear();
      hidden = false;
      document.dispatchEvent(new Event("visibilitychange"));
      await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("start_backend_mic", { deviceName: "Mic A" }));

      unmount();
      await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("release_backend_mic"));
    } finally {
      hiddenSpy.mockRestore();
    }
  });
});
