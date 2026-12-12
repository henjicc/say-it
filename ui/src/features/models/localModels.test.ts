import { beforeEach, describe, expect, it, vi } from "vitest";
import { installLocalPack, MAX_PARALLEL_DOWNLOADS, useLocalModels } from "./localModels";

const invoke = vi.fn();
const refreshPluginConsumers = vi.fn();

vi.mock("@/lib/tauri", () => ({
  CMD: {
    listProviderPlugins: "list_provider_plugins",
    downloadProviderModelPack: "download_provider_model_pack",
    installOfficialModelPack: "install_official_model_pack",
    cancelProviderModelDownload: "cancel_provider_model_download",
  },
  EVT: {},
  cmd: (...args: unknown[]) => invoke(...args),
  on: vi.fn(async () => () => undefined),
}));
vi.mock("@/features/plugins/pluginInstaller", () => ({ refreshPluginConsumers: () => refreshPluginConsumers() }));

const pack = (id: string, state: string) => ({ id, modelPack: { state } });

describe("installLocalPack", () => {
  beforeEach(() => {
    invoke.mockReset();
    refreshPluginConsumers.mockReset();
  });

  it("没装过的从官方目录安装，清单已装但没下完的续传，已就绪的跳过", async () => {
    invoke
      .mockResolvedValueOnce({ plugins: [] })
      .mockResolvedValueOnce({ plugins: [] })
      .mockResolvedValueOnce({ plugins: [pack("b", "partial")] })
      .mockResolvedValueOnce({ plugins: [] })
      .mockResolvedValueOnce({ plugins: [pack("c", "ready")] });

    await installLocalPack("a");
    await installLocalPack("b");
    await installLocalPack("c");

    expect(invoke.mock.calls.map(([name, args]) => [name, args])).toEqual([
      ["list_provider_plugins", undefined],
      ["install_official_model_pack", { packId: "a" }],
      ["list_provider_plugins", undefined],
      ["download_provider_model_pack", { pluginId: "b" }],
      ["list_provider_plugins", undefined],
    ]);
  });
});

describe("并行下载", () => {
  beforeEach(() => {
    invoke.mockReset();
    useLocalModels.setState({ snapshot: undefined, downloaded: {}, installing: [], updatingIds: [], activeInstallingIds: [], cancellingIds: [], installErrors: {} });
  });

  it("同时最多下载上限个，其余排队，有空位后按顺序开始，排队中的可取消", async () => {
    const finishers = new Map<string, () => void>();
    invoke.mockImplementation((name: string, args?: { packId?: string }) => {
      if (name === "install_official_model_pack") return new Promise((resolve) => finishers.set(args!.packId!, () => resolve({ plugins: [] })));
      return Promise.resolve({ plugins: [] });
    });
    const ids = ["a", "b", "c", "d", "e"];
    ids.forEach((id) => void useLocalModels.getState().install([id]));
    await vi.waitFor(() => expect(finishers.size).toBe(MAX_PARALLEL_DOWNLOADS));
    expect([...finishers.keys()]).toEqual(["a", "b", "c"]);
    expect(useLocalModels.getState().installing).toEqual(ids);

    await useLocalModels.getState().cancel("e");
    expect(useLocalModels.getState().installing).toEqual(["a", "b", "c", "d"]);

    finishers.get("a")!();
    await vi.waitFor(() => expect(finishers.has("d")).toBe(true));
    expect(finishers.has("e")).toBe(false);
    expect(useLocalModels.getState().activeInstallingIds).toEqual(["b", "c", "d"]);
  });

  it("一个失败只在自己那一行报错，不影响其他下载", async () => {
    invoke.mockImplementation((name: string, args?: { packId?: string }) =>
      name === "install_official_model_pack" && args?.packId === "bad" ? Promise.reject("网络不通") : Promise.resolve({ plugins: [] }));
    await Promise.all([useLocalModels.getState().install(["bad"]), useLocalModels.getState().install(["good"])]);
    expect(useLocalModels.getState().installErrors).toEqual({ bad: "下载失败：网络不通" });
    expect(useLocalModels.getState().installing).toEqual([]);
  });
});
