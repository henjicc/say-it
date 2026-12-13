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
import { UpdateFloatingCard } from "@/components/UpdateFloatingCard";
import { useLocalModels } from "@/features/models/localModels";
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
      dismissedSignature: null,
      busyAction: null,
      actionError: null,
      catalogCheckError: null,
    });
    useLocalModels.setState({
      snapshot: undefined,
      packs: undefined,
      packsFresh: false,
      officialPlugins: undefined,
      officialPluginsFresh: false,
      installingPlugins: [],
      officialPluginsError: "",
      pluginInstallErrors: {},
      downloaded: {},
      installing: [],
      updatingIds: [],
      activeInstallingIds: [],
      cancellingIds: [],
      installErrors: {},
      loadError: "",
      packsError: "",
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

  it("自动发现软件与本地模型更新时只展示单张非模态轻浮卡，点查看更新再打开统一弹窗", async () => {
    const withApp = baseSnapshot({
      phase: "available",
      source: "cnb",
      available: {
        version: "2.1.0",
        tag: "v2.1.0",
        pubDate: "2026-12-10T00:00:00.000Z",
        prerelease: false,
        notes: "- 修复分段润色",
        releaseUrl: "https://github.com/henjicc/say-it/releases/tag/v2.1.0",
        filename: "SayIt_2.1.0_x64-setup.exe",
        sizeBytes: 68 * 1024 * 1024,
        sha256: "a".repeat(64),
        urls: ["https://cnb.cool/henjicc/say-it/-/releases/download/v2.1.0/SayIt_2.1.0_x64-setup.exe"],
      },
    });
    useUpdaterStore.getState().applySnapshot(withApp);
    useLocalModels.setState({
      snapshot: {
        apiVersion: 5,
        errors: [],
        plugins: [
          {
            id: "official.llama-polish-4b",
            name: "本地语音润色 4B",
            version: "2.2.0",
            providerId: "local-polish-4b",
            permissions: [],
            models: [],
            trust: "trusted",
            actions: [],
            hasBrowserSession: false,
            enabled: true,
            runtimeKind: "model-pack",
            modelPack: {
              engine: "llama-cpp",
              state: "ready",
              totalBytes: 2_500_000_000,
              readyBytes: 2_500_000_000,
              downloadable: true,
              keepLoaded: false,
            },
          },
        ],
      },
      packs: [
        {
          id: "official.llama-polish-4b",
          name: "本地语音润色 4B",
          description: "本地润色",
          version: "2.3.0",
          sizeBytes: 2_500_000_000,
          notes: "强化输入框上下文纠错",
        },
      ],
      packsFresh: true,
    });

    cmdMock.mockImplementation((command: string) => {
      if (command === "update_app_settings") return Promise.resolve({});
      if (command === "get_updater_status") {
        return Promise.resolve({
          ...withApp,
          ignoredModelVersions: { "official.llama-polish-4b": "2.3.0" },
        });
      }
      return Promise.resolve({});
    });

    render(
      <>
        <UpdateFloatingCard />
        <AppUpdateDialog />
      </>,
    );

    // 不自动弹出模态弹窗，而是展示右下角非模态浮卡
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText("发现软件 v2.1.0 及 1 个模型更新")).toBeInTheDocument();

    // 点击查看更新打开统一弹窗，同时展示软件与本地模型两块
    fireEvent.click(screen.getByRole("button", { name: "查看更新" }));
    expect(await screen.findByText("软件本体")).toBeInTheDocument();
    expect(screen.getByText("本地模型")).toBeInTheDocument();
    expect(screen.getByText("强化输入框上下文纠错")).toBeInTheDocument();

    // 忽略本地模型此版本会持久化到 updater 领域设置
    fireEvent.click(screen.getByRole("button", { name: "忽略本地语音润色 4B此版本" }));
    await waitFor(() =>
      expect(cmdMock).toHaveBeenCalledWith("update_app_settings", {
        domain: "updater",
        value: { ignoredModelVersions: { "official.llama-polish-4b": "2.3.0" } },
      }),
    );
  });

  it("轻浮卡点稍后再说后收起，不再对同一版本组合重复出现", () => {
    useUpdaterStore.setState({
      snapshot: baseSnapshot({ phase: "upToDate" }),
    });
    useLocalModels.setState({
      snapshot: {
        apiVersion: 5,
        errors: [],
        plugins: [
          {
            id: "official.llama-polish-4b",
            name: "本地语音润色 4B",
            version: "2.2.0",
            providerId: "local-polish-4b",
            permissions: [],
            models: [],
            trust: "trusted",
            actions: [],
            hasBrowserSession: false,
            enabled: true,
            runtimeKind: "model-pack",
            modelPack: {
              engine: "llama-cpp",
              state: "ready",
              totalBytes: 2_500_000_000,
              readyBytes: 2_500_000_000,
              downloadable: true,
              keepLoaded: false,
            },
          },
        ],
      },
      packs: [
        {
          id: "official.llama-polish-4b",
          name: "本地语音润色 4B",
          description: "本地润色",
          version: "2.3.0",
          sizeBytes: 2_500_000_000,
        },
      ],
      packsFresh: true,
    });

    render(<UpdateFloatingCard />);
    expect(screen.getByText("本地语音润色 4B 可更新至 v2.3.0")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "稍后再说" }));
    expect(screen.queryByText("本地语音润色 4B 可更新至 v2.3.0")).toBeNull();
    expect(cmdMock).toHaveBeenCalledWith("dismiss_app_update_prompt", {
      version: "models:official.llama-polish-4b@2.3.0",
    });
  });

  it("关闭自动检查更新时不弹出轻浮卡，忽略软件版本后设置页恢复检查更新按钮", () => {
    const ignoredSnap = baseSnapshot({
      autoCheck: false,
      phase: "available",
      ignoredVersion: "2.1.0",
      available: {
        version: "2.1.0",
        tag: "v2.1.0",
        pubDate: "2026-12-10T00:00:00.000Z",
        prerelease: false,
        notes: "- 修复",
        releaseUrl: "https://github.com/henjicc/say-it/releases/tag/v2.1.0",
        filename: "SayIt_2.1.0_x64-setup.exe",
        sizeBytes: 68 * 1024 * 1024,
        sha256: "a".repeat(64),
        urls: ["https://cnb.cool/henjicc/say-it/-/releases/download/v2.1.0/SayIt_2.1.0_x64-setup.exe"],
      },
    });
    useUpdaterStore.setState({ snapshot: ignoredSnap });

    render(
      <>
        <SettingsUpdateSection />
        <UpdateFloatingCard />
      </>,
    );

    expect(screen.queryByRole("status", { name: "发现可用更新" })).toBeNull();
    expect(screen.getByRole("button", { name: "检查更新" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "查看 v2.1.0" })).toBeNull();
  });

  it("已安装的官方插件存在新版本时在浮卡与统一更新弹窗中展示并支持一键更新", async () => {
    useUpdaterStore.setState({ snapshot: baseSnapshot({ phase: "upToDate" }) });
    useLocalModels.setState({
      snapshot: {
        apiVersion: 5,
        errors: [],
        plugins: [
          {
            id: "teleai-xingchen-asr",
            name: "天翼 AI 星辰语音识别",
            version: "1.0.0",
            providerId: "teleai-xingchen-asr",
            permissions: ["network"],
            models: ["standard-asr-realtime-160"],
            trust: "trusted",
            actions: [],
            hasBrowserSession: false,
            enabled: true,
            runtimeKind: "javascript",
          },
        ],
      },
      officialPlugins: [
        {
          id: "teleai-xingchen-asr",
          name: "天翼 AI 星辰语音识别",
          description: "普通话实时语音识别",
          version: "1.1.0",
          sizeBytes: 4500,
          capabilities: ["asr"],
          allowedHosts: ["api-maas.teleai.com.cn"],
          notes: "优化重连与标点",
        },
      ],
      officialPluginsFresh: true,
    });
    cmdMock.mockResolvedValue({
      apiVersion: 5,
      errors: [],
      plugins: [
        {
          id: "teleai-xingchen-asr",
          name: "天翼 AI 星辰语音识别",
          version: "1.1.0",
          providerId: "teleai-xingchen-asr",
          permissions: ["network"],
          models: ["standard-asr-realtime-160"],
          trust: "trusted",
          actions: [],
          hasBrowserSession: false,
          enabled: true,
          runtimeKind: "javascript",
        },
      ],
    });

    render(
      <>
        <SettingsUpdateSection />
        <UpdateFloatingCard />
        <AppUpdateDialog />
      </>,
    );

    expect(screen.getByText("天翼 AI 星辰语音识别 可更新至 v1.1.0")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "查看 1 个插件更新" }));
    expect(await screen.findByText("官方插件更新")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "更新天翼 AI 星辰语音识别" }));
    await waitFor(() =>
      expect(cmdMock).toHaveBeenCalledWith("install_official_provider_plugin", {
        pluginId: "teleai-xingchen-asr",
      }),
    );
  });
});
