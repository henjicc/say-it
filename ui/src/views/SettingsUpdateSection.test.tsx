import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UpdaterSnapshot } from "@/lib/tauri";

const cmdMock = vi.fn();

vi.mock("@/lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/tauri")>();
  return {
    ...actual,
    cmd: (...args: unknown[]) => cmdMock(...args),
    cmdSilent: (...args: unknown[]) => Promise.resolve(cmdMock(...args)).then(() => undefined, () => undefined),
    on: vi.fn(() => Promise.resolve(() => {})),
  };
});

import { AppUpdateDialog } from "@/components/AppUpdateDialog";
import { useUpdaterStore } from "@/store/useUpdaterStore";
import { SettingsUpdateSection } from "./SettingsUpdateSection";

function baseSnapshot(overrides: Partial<UpdaterSnapshot> = {}): UpdaterSnapshot {
  return {
    currentVersion: "2.0.0",
    effectiveChannel: "stable",
    channelPreference: null,
    autoCheck: true,
    ignoredVersion: null,
    promptedVersion: null,
    phase: "idle",
    lastCheckedAtMs: null,
    source: null,
    available: null,
    downloadedBytes: 0,
    totalBytes: 0,
    downloadedPath: null,
    error: null,
    ...overrides,
  };
}

describe("SettingsUpdateSection & AppUpdateDialog", () => {
  beforeEach(() => {
    cmdMock.mockReset();
    useUpdaterStore.setState({
      snapshot: null,
      modalOpen: false,
      busyAction: null,
      actionError: null,
    });
  });

  afterEach(cleanup);

  it("支持手动检查更新并展示新版本弹窗与更新日志", async () => {
    const initial = baseSnapshot();
    const withUpdate = baseSnapshot({
      phase: "available",
      source: "cnb",
      available: {
        version: "2.1.0",
        tag: "v2.1.0",
        pubDate: "2026-12-10T00:00:00.000Z",
        prerelease: false,
        notes: "### 新功能\n\n- 支持应用内自动更新与国内镜像下载，详见 [发布页](https://github.com/henjicc/say-it/releases)。",
        releaseUrl: "https://github.com/henjicc/say-it/releases/tag/v2.1.0",
        filename: "SayIt_2.1.0_x64-setup.exe",
        sizeBytes: 120 * 1024 * 1024,
        sha256: "a".repeat(64),
        urls: ["https://cnb.cool/henjicc/say-it/-/releases/download/v2.1.0/SayIt_2.1.0_x64-setup.exe"],
      },
    });
    cmdMock.mockImplementation((command: string) => {
      if (command === "get_updater_status") return Promise.resolve(initial);
      if (command === "check_for_updates") return Promise.resolve(withUpdate);
      return Promise.resolve(withUpdate);
    });

    render(
      <>
        <SettingsUpdateSection />
        <AppUpdateDialog />
      </>,
    );

    await waitFor(() => expect(screen.getByText("v2.0.0")).toBeInTheDocument());
    fireEvent.click(screen.getByRole("button", { name: "检查更新" }));

    await waitFor(() => expect(screen.getByText("发现新版本 v2.1.0")).toBeInTheDocument());
    expect(screen.getByText(/支持应用内自动更新与国内镜像下载/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "下载安装包" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("link", { name: "发布页" }));
    expect(cmdMock).toHaveBeenCalledWith("open_external_link", {
      url: "https://github.com/henjicc/say-it/releases",
    });
  });

  it("切换正式版/测试版通道会保存 updater 领域设置并静默重查", async () => {
    const initial = baseSnapshot();
    const betaSnap = baseSnapshot({
      effectiveChannel: "beta",
      channelPreference: "beta",
      phase: "upToDate",
      source: "cnb",
    });
    cmdMock.mockImplementation((command: string) => {
      if (command === "get_updater_status") return Promise.resolve(initial);
      if (command === "update_app_settings") return Promise.resolve({});
      if (command === "check_for_updates") return Promise.resolve(betaSnap);
      return Promise.resolve(betaSnap);
    });

    render(<SettingsUpdateSection />);
    await waitFor(() => expect(screen.getByText("v2.0.0")).toBeInTheDocument());

    fireEvent.click(screen.getByRole("radio", { name: "测试版" }));

    await waitFor(() =>
      expect(cmdMock).toHaveBeenCalledWith("update_app_settings", {
        domain: "updater",
        value: { channel: "beta", ignoredVersion: null },
      }),
    );
    await waitFor(() => expect(cmdMock).toHaveBeenCalledWith("check_for_updates", { manual: false }));
  });
});
