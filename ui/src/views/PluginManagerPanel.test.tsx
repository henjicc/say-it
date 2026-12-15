import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocalModelsPanel, PluginsPanel } from "./PluginManagerPanel";
import type { PluginSnapshot, PluginSummary } from "@/features/plugins/pluginInstaller";
import { useLocalModels } from "@/features/models/localModels";

const { cmd, listeners, officialPacks, officialPlugins, catalog } = vi.hoisted(() => ({
  cmd: vi.fn(),
  listeners: new Map<string, (value: unknown) => void>(),
  officialPacks: [] as unknown[],
  officialPlugins: [] as unknown[],
  /** 本次运行早先读到的目录，和联网刷新失败时的原因。 */
  catalog: { cached: null as unknown[] | null, error: "", pluginsCached: null as unknown[] | null, pluginsError: "" },
}));
vi.mock("@/lib/tauri", async (original) => ({
  ...await original<typeof import("@/lib/tauri")>(),
  // 官方目录和硬件信息单独应答，不占用各用例为插件列表排好的返回顺序。
  cmd: (name: string, args?: unknown) => name === "list_official_model_packs"
    ? (catalog.error ? Promise.reject(catalog.error) : Promise.resolve(officialPacks))
    : name === "cached_official_model_packs" ? Promise.resolve(catalog.cached)
      : name === "list_official_provider_plugins"
        ? (catalog.pluginsError ? Promise.reject(catalog.pluginsError) : Promise.resolve(officialPlugins))
        : name === "cached_official_provider_plugins" ? Promise.resolve(catalog.pluginsCached)
          : name === "detect_hardware" ? Promise.resolve(undefined) : cmd(name, args),
  on: vi.fn(async (event: string, listener: (value: unknown) => void) => {
    listeners.set(event, listener);
    return () => listeners.delete(event);
  }),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("@/features/plugins/pluginInstaller", () => ({ refreshPluginConsumers: vi.fn() }));

function plugin(overrides: Partial<PluginSummary> = {}): PluginSummary {
  return {
    id: "official.test", name: "本地测试", version: "1", providerId: "local-test", permissions: [],
    models: [], trust: "trusted", actions: [], hasBrowserSession: false, enabled: true, runtimeKind: "model-pack",
    modelPack: { engine: "sherpa-onnx-offline", state: "ready", totalBytes: 100, readyBytes: 100,
      downloadable: true, keepLoaded: false, residency: { state: "unloaded" } },
    ...overrides,
  };
}

// 下载状态放在组件之外，各用例之间要清掉。
function resetDownloads() {
  officialPlugins.length = 0;
  catalog.pluginsCached = null;
  catalog.pluginsError = "";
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
}

function snapshot(item = plugin()): PluginSnapshot {
  return { apiVersion: 5, plugins: [item], errors: [] };
}

describe("插件常驻内存", () => {
  beforeEach(() => { cmd.mockReset(); listeners.clear(); resetDownloads(); });
  afterEach(cleanup);

  it("立即保存，等待期间禁用分段按钮，完成后无成功提示", async () => {
    cmd.mockResolvedValueOnce(snapshot());
    let finish: (value: PluginSnapshot) => void = () => {};
    cmd.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    render(<LocalModelsPanel />);
    const pinned = await screen.findByRole("radio", { name: "常驻" });
    expect(pinned).not.toBeChecked();
    expect(screen.getByRole("radio", { name: "按需" })).toBeChecked();
    fireEvent.click(pinned);
    await waitFor(() => expect(cmd).toHaveBeenLastCalledWith("set_provider_model_keep_loaded", { pluginId: "official.test", keepLoaded: true, releaseNow: false }));
    expect(pinned).toBeDisabled();
    const loaded = plugin();
    loaded.modelPack!.keepLoaded = true;
    loaded.modelPack!.residency = { state: "loaded" };
    finish(snapshot(loaded));
    await waitFor(() => expect(pinned).toBeChecked());
    expect(screen.queryByText(/成功|已保存/)).not.toBeInTheDocument();
  });

  it("停用状态可直接一键切到常驻，先启用再开启常驻", async () => {
    const disabled = plugin({ enabled: false });
    const enabled = plugin({ enabled: true });
    const pinned = plugin({ enabled: true });
    pinned.modelPack!.keepLoaded = true;
    pinned.modelPack!.residency = { state: "loaded" };
    cmd
      .mockResolvedValueOnce(snapshot(disabled))
      .mockResolvedValueOnce(snapshot(enabled))
      .mockResolvedValueOnce(snapshot(pinned));
    render(<LocalModelsPanel />);
    expect(await screen.findByRole("radio", { name: "停用" })).toBeChecked();
    fireEvent.click(screen.getByRole("radio", { name: "常驻" }));
    await waitFor(() => expect(cmd).toHaveBeenNthCalledWith(2, "set_provider_plugin_enabled", { pluginId: "official.test", enabled: true }));
    await waitFor(() => expect(cmd).toHaveBeenNthCalledWith(3, "set_provider_model_keep_loaded", { pluginId: "official.test", keepLoaded: true, releaseNow: false }));
    await waitFor(() => expect(screen.getByRole("radio", { name: "常驻" })).toBeChecked());
  });

  it("未就绪模型禁止切到常驻", async () => {
    const item = plugin();
    item.modelPack!.state = "pending";
    cmd.mockResolvedValue(snapshot(item));
    render(<LocalModelsPanel />);
    expect(await screen.findByRole("radio", { name: "常驻" })).toBeDisabled();
  });

  it("未就绪模型已开启常驻时仍可切回按需关闭，之后常驻禁用", async () => {
    const item = plugin();
    item.modelPack!.keepLoaded = true;
    item.modelPack!.state = "pending";
    const closed = structuredClone(item);
    closed.modelPack!.keepLoaded = false;
    cmd.mockResolvedValueOnce(snapshot(item)).mockResolvedValueOnce(snapshot(closed));
    render(<LocalModelsPanel />);
    const pinned = await screen.findByRole("radio", { name: "常驻" });
    expect(pinned).toBeChecked();
    fireEvent.click(screen.getByRole("radio", { name: "按需" }));
    fireEvent.click(await screen.findByRole("button", { name: "仅取消常驻" }));
    await waitFor(() => expect(cmd).toHaveBeenLastCalledWith("set_provider_model_keep_loaded", { pluginId: "official.test", keepLoaded: false, releaseNow: false }));
    await waitFor(() => expect(screen.getByRole("radio", { name: "按需" })).toBeChecked());
    expect(pinned).toBeDisabled();
  });

  it("OCR 模型没有三态常驻分段，仅显示启用开关", async () => {
    const ocr = plugin({ modelPack: { engine: "ppocr-mnn", state: "ready", totalBytes: 1, readyBytes: 1, downloadable: false, keepLoaded: false } });
    cmd.mockResolvedValue(snapshot(ocr));
    render(<LocalModelsPanel />);
    expect(await screen.findByRole("switch", { name: "启用本地测试" })).toBeInTheDocument();
    expect(screen.queryByRole("radio", { name: "常驻" })).not.toBeInTheDocument();
  });

  it("从常驻切回按需先确认，取消弹窗保留常驻且不发请求", async () => {
    const item = plugin();
    item.modelPack!.keepLoaded = true;
    cmd.mockResolvedValue(snapshot(item));
    render(<LocalModelsPanel />);
    const pinned = await screen.findByRole("radio", { name: "常驻" });
    expect(pinned).toBeChecked();
    fireEvent.click(screen.getByRole("radio", { name: "按需" }));
    expect(await screen.findByRole("dialog", { name: "取消常驻" })).toHaveTextContent("模型文件会保留");
    expect(cmd).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    expect(pinned).toBeChecked();
    expect(cmd).toHaveBeenCalledTimes(1);
  });

  it("从常驻切到停用先确认，确认后取消常驻并停用模型", async () => {
    const item = plugin();
    item.modelPack!.keepLoaded = true;
    const unpinned = plugin();
    const disabled = plugin({ enabled: false });
    cmd
      .mockResolvedValueOnce(snapshot(item))
      .mockResolvedValueOnce(snapshot(unpinned))
      .mockResolvedValueOnce(snapshot(disabled));
    render(<LocalModelsPanel />);
    await screen.findByRole("radio", { name: "常驻" });
    fireEvent.click(screen.getByRole("radio", { name: "停用" }));
    expect(await screen.findByRole("dialog", { name: "停用并取消常驻" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "停用并释放" }));
    await waitFor(() => expect(cmd).toHaveBeenNthCalledWith(2, "set_provider_model_keep_loaded", { pluginId: "official.test", keepLoaded: false, releaseNow: true }));
    await waitFor(() => expect(cmd).toHaveBeenNthCalledWith(3, "set_provider_plugin_enabled", { pluginId: "official.test", enabled: false }));
    await waitFor(() => expect(screen.getByRole("radio", { name: "停用" })).toBeChecked());
  });

  it("立即释放在同一次请求里取消常驻，等待期间禁用操作", async () => {
    const item = plugin();
    item.modelPack!.keepLoaded = true;
    cmd.mockResolvedValueOnce(snapshot(item));
    let finish!: (value: PluginSnapshot) => void;
    cmd.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    render(<LocalModelsPanel />);
    await screen.findByRole("radio", { name: "常驻" });
    fireEvent.click(screen.getByRole("radio", { name: "按需" }));
    fireEvent.click(await screen.findByRole("button", { name: "立即释放" }));
    expect(cmd).toHaveBeenLastCalledWith("set_provider_model_keep_loaded", { pluginId: "official.test", keepLoaded: false, releaseNow: true });
    expect(screen.getByRole("button", { name: "正在处理…" })).toBeDisabled();
    finish(snapshot());
    await waitFor(() => expect(screen.getByRole("radio", { name: "按需" })).toBeChecked());
  });

  it("释放失败时弹窗保留并显示错误，允许重试", async () => {
    const item = plugin();
    item.modelPack!.keepLoaded = true;
    cmd.mockResolvedValueOnce(snapshot(item)).mockRejectedValueOnce(new Error("缓存锁失败"));
    render(<LocalModelsPanel />);
    await screen.findByRole("radio", { name: "常驻" });
    fireEvent.click(screen.getByRole("radio", { name: "按需" }));
    fireEvent.click(await screen.findByRole("button", { name: "立即释放" }));
    await waitFor(() => expect(screen.getByRole("dialog")).toHaveTextContent("缓存锁失败"));
    expect(screen.getByRole("button", { name: "立即释放" })).toBeEnabled();
  });

  it("保存失败保留原状态，错误可见", async () => {
    cmd.mockResolvedValueOnce(snapshot()).mockRejectedValueOnce(new Error("磁盘只读"));
    render(<LocalModelsPanel />);
    const pinned = await screen.findByRole("radio", { name: "常驻" });
    fireEvent.click(pinned);
    expect(await screen.findByText(/更新常驻内存失败：.*磁盘只读/)).toBeInTheDocument();
    expect(pinned).not.toBeChecked();
    expect(screen.getByRole("radio", { name: "按需" })).toBeChecked();
    expect(pinned).toBeEnabled();
  });

  it("加载失败原因持续可见", async () => {
    const item = plugin();
    item.modelPack!.keepLoaded = true;
    item.modelPack!.residency = { state: "failed", error: "文件 SHA256 不匹配" };
    cmd.mockResolvedValue(snapshot(item));
    render(<LocalModelsPanel />);
    expect(await screen.findByRole("alert")).toHaveTextContent("常驻加载失败：文件 SHA256 不匹配");
  });
});

describe("被内置取代的模型包", () => {
  beforeEach(() => { cmd.mockReset(); listeners.clear(); resetDownloads(); });
  afterEach(cleanup);

  it("只提供卸载，不显示启用开关或下载操作", async () => {
    cmd.mockResolvedValue(snapshot(plugin({
      id: "official.ppocr-v6-tiny", name: "PP-OCRv6 Tiny 本地模型", version: "1.0.0", providerId: "local-ppocr",
      models: ["local-ppocr-v6-tiny"], trust: "unsigned", enabled: false,
      modelPack: { engine: "ppocr-mnn", state: "superseded", totalBytes: 3180668, readyBytes: 0, downloadable: false, keepLoaded: false },
    })));
    render(<LocalModelsPanel />);
    expect(await screen.findByText("已内置，可卸载")).toBeInTheDocument();
    expect(screen.queryByRole("switch")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "下载模型" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "卸载PP-OCRv6 Tiny 本地模型" })).toBeInTheDocument();
  });
});

describe("官方模型", () => {
  beforeEach(() => { cmd.mockReset(); listeners.clear(); resetDownloads(); });
  afterEach(() => { cleanup(); officialPacks.length = 0; catalog.cached = null; catalog.error = ""; });

  it("已装的留在目录原位且不再给下载，未装的点下载会安装对应模型包", async () => {
    officialPacks.push(
      { id: "official.test", name: "本地测试", description: "测试", version: "1", sizeBytes: 100 },
      { id: "official.punct", name: "标点", description: "加标点", version: "1.0.0", sizeBytes: 100 },
    );
    cmd.mockResolvedValue(snapshot());
    render(<LocalModelsPanel />);
    fireEvent.click(await screen.findByRole("button", { name: "下载标点" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("install_official_model_pack", { packId: "official.punct" }));
    expect(screen.queryByRole("button", { name: /^(下载|更新|继续下载)本地测试$/ })).toBeNull();
    expect(screen.getByRole("radiogroup", { name: "本地测试运行模式" })).toBeInTheDocument();
  });

  it("目录版本更高才显示更新", async () => {
    officialPacks.push(
      { id: "official.test", name: "本地测试", description: "测试", version: "1.0.10", sizeBytes: 100 },
      { id: "official.old", name: "旧目录", description: "测试", version: "1.0.0", sizeBytes: 100 },
    );
    cmd.mockResolvedValue({ apiVersion: 5, errors: [], plugins: [plugin({ version: "1.0.9" }), plugin({ id: "official.old", name: "旧目录", version: "1.0.1" })] });
    render(<LocalModelsPanel />);
    expect(await screen.findByRole("button", { name: "更新本地测试" })).toBeInTheDocument();
    expect(screen.getByText("v1.0.9 → v1.0.10")).toBeInTheDocument();
    expect(screen.getByText("v1.0.1")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^(下载|更新|继续下载)旧目录$/ })).toBeNull();
  });

  it("已下载和可下载的本地模型都显示版本号", async () => {
    officialPacks.push(
      { id: "official.test", name: "本地测试", description: "测试", version: "2.3.0", sizeBytes: 100 },
      { id: "official.punct", name: "标点", description: "加标点", version: "1.2.0", sizeBytes: 100 },
    );
    cmd.mockResolvedValue(snapshot(plugin({ version: "2.3.0" })));
    render(<LocalModelsPanel />);
    expect(await screen.findByText("v2.3.0")).toBeInTheDocument();
    expect(screen.getByText("v1.2.0")).toBeInTheDocument();
  });

  it("已下载的排在可下载之前", async () => {
    officialPacks.push(
      { id: "official.punct", name: "标点", description: "加标点", version: "1", sizeBytes: 100 },
      { id: "official.off", name: "停用模型", description: "测试", version: "1", sizeBytes: 100 },
      { id: "official.test", name: "本地测试", description: "测试", version: "1", sizeBytes: 100 },
    );
    cmd.mockResolvedValue({ apiVersion: 5, errors: [], plugins: [plugin({ id: "official.off", name: "停用模型", enabled: false }), plugin()] });
    render(<LocalModelsPanel />);
    await screen.findByText("已下载");
    const names = ["停用模型", "本地测试", "标点"].map((name) => screen.getByText(name));
    expect(names[0].compareDocumentPosition(names[1]) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(names[1].compareDocumentPosition(names[2]) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("按推荐顺序排列，每个模型显示一句说明；不认识的归「其他」页签", async () => {
    officialPacks.push(
      { id: "official.sherpa-sensevoice-small", name: "SenseVoice", description: "目录说明", version: "1", sizeBytes: 100 },
      { id: "official.unknown", name: "第三方", description: "第三方模型的说明", version: "1", sizeBytes: 100 },
      { id: "official.transcribe-qwen3-asr-1.7b", name: "Qwen3-ASR-1.7B", description: "目录说明", version: "1", sizeBytes: 100 },
    );
    cmd.mockResolvedValue({ apiVersion: 5, errors: [], plugins: [] });
    render(<LocalModelsPanel />);
    await screen.findByText("可下载");
    const names = ["Qwen3-ASR-1.7B", "SenseVoice"].map((name) => screen.getByText(name));
    expect(names[0].compareDocumentPosition(names[1]) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByText("最准的本地识别，自带标点，支持热词和上下文；没有逐字时间，不能生成字幕。")).toBeInTheDocument();
    expect(screen.queryByText("第三方")).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: "其他" }));
    expect(screen.getByText("第三方模型的说明")).toBeInTheDocument();
    expect(screen.queryByText("SenseVoice")).toBeNull();
  });

  it("识别页签可按特性筛选", async () => {
    officialPacks.push(
      { id: "official.sherpa-sensevoice-small", name: "SenseVoice", description: "目录说明", version: "1", sizeBytes: 100 },
      { id: "official.transcribe-qwen3-asr-1.7b", name: "Qwen3-ASR-1.7B", description: "目录说明", version: "1", sizeBytes: 100 },
    );
    cmd.mockResolvedValue({ apiVersion: 5, errors: [], plugins: [] });
    render(<LocalModelsPanel />);
    fireEvent.click(await screen.findByRole("radio", { name: "能生成字幕" }));
    expect(screen.getByText("SenseVoice")).toBeInTheDocument();
    expect(screen.queryByText("Qwen3-ASR-1.7B")).toBeNull();
  });

  it("简易模式没读到硬件信息时不推荐，全部模型按类展开", async () => {
    officialPacks.push(
      { id: "official.transcribe-qwen3-asr-1.7b", name: "Qwen3-ASR-1.7B", description: "目录说明", version: "1", sizeBytes: 100 },
      { id: "official.llama-polish-4b", name: "Polish 4B", description: "目录说明", version: "1", sizeBytes: 100 },
    );
    cmd.mockResolvedValue({ apiVersion: 5, errors: [], plugins: [] });
    render(<LocalModelsPanel simple />);
    expect(await screen.findByText("Polish 4B")).toBeInTheDocument();
    expect(screen.queryByText("为这台电脑推荐")).toBeNull();
    expect(screen.getByText("Qwen3-ASR-1.7B")).toBeInTheDocument();
  });

  it("先显示本次运行读到过的目录，联网刷新失败时提示并可重试", async () => {
    catalog.cached = [{ id: "official.punct", name: "标点", description: "加标点", version: "1", sizeBytes: 100 }];
    catalog.error = "网络不通";
    cmd.mockResolvedValue({ apiVersion: 5, errors: [], plugins: [] });
    render(<LocalModelsPanel />);
    expect(await screen.findByRole("button", { name: "下载标点" })).toBeInTheDocument();
    expect(await screen.findByRole("alert")).toHaveTextContent("网络不通");
    catalog.error = "";
    officialPacks.push({ id: "official.punct", name: "标点", description: "加标点", version: "1", sizeBytes: 100 });
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });

  it("切到别的页面再回来，进行中的下载仍显示进度", async () => {
    officialPacks.push({ id: "official.punct", name: "标点", description: "加标点", version: "1", sizeBytes: 200 });
    cmd.mockResolvedValue(snapshot());
    useLocalModels.setState({ installing: ["official.punct"], activeInstallingIds: ["official.punct"], downloaded: { "official.punct": 50 } });
    render(<LocalModelsPanel />);
    expect(await screen.findByRole("progressbar", { name: "标点下载进度" })).toHaveAttribute("aria-valuenow", "25");
    expect(screen.queryByRole("button", { name: "下载标点" })).toBeNull();
  });

  it("下载中还能点另一个模型的下载，超过并行上限的显示排队中", async () => {
    officialPacks.push(
      { id: "official.punct", name: "标点", description: "加标点", version: "1", sizeBytes: 200 },
      { id: "official.sherpa-funasr-nano-ctc", name: "Fun-ASR", description: "识别", version: "1", sizeBytes: 200 },
    );
    cmd.mockResolvedValue({ apiVersion: 5, errors: [], plugins: [] });
    useLocalModels.setState({ installing: ["official.punct"], activeInstallingIds: ["official.punct"] });
    render(<LocalModelsPanel />);
    expect(await screen.findByRole("button", { name: "下载Fun-ASR" })).toBeEnabled();
    useLocalModels.setState({ installing: ["official.punct", "official.sherpa-funasr-nano-ctc"] });
    expect(await screen.findByText("排队中…")).toBeInTheDocument();
  });

  it("清单已装但权重没下完时继续下载，不重装清单", async () => {
    officialPacks.push({ id: "official.test", name: "本地测试", description: "测试", version: "1", sizeBytes: 100 });
    const partial = plugin();
    partial.modelPack!.state = "partial";
    cmd.mockResolvedValue(snapshot(partial));
    render(<LocalModelsPanel />);
    fireEvent.click(await screen.findByRole("button", { name: "继续下载本地测试" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("download_provider_model_pack", { pluginId: "official.test" }));
    expect(cmd).not.toHaveBeenCalledWith("install_official_model_pack", expect.anything());
  });

  it("下载中隐藏运行模式三态与卸载按钮，并提供暂停与取消操作", async () => {
    officialPacks.push({ id: "official.test", name: "本地测试", description: "测试", version: "2.0.0", sizeBytes: 1000 });
    const downloading = plugin({ version: "2.0.0" });
    downloading.modelPack!.state = "downloading";
    downloading.modelPack!.totalBytes = 1000;
    downloading.modelPack!.readyBytes = 0;
    downloading.modelPack!.downloadedBytes = 400;
    cmd.mockResolvedValue(snapshot(downloading));
    render(<LocalModelsPanel />);

    expect(await screen.findByRole("progressbar", { name: "本地测试下载进度" })).toHaveAttribute("aria-valuenow", "40");
    expect(screen.queryByRole("radiogroup", { name: "本地测试运行模式" })).toBeNull();
    expect(screen.queryByRole("button", { name: "卸载本地测试" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "暂停下载本地测试" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("cancel_provider_model_download", {
      pluginId: "official.test",
      deletePartial: false,
    }));

    fireEvent.click(screen.getByRole("button", { name: "取消下载本地测试" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("cancel_provider_model_download", {
      pluginId: "official.test",
      deletePartial: true,
    }));
  });

  it("暂停态显示断点已下载大小，并隐藏运行模式三态", async () => {
    const partial = plugin();
    partial.modelPack!.state = "partial";
    partial.modelPack!.totalBytes = 100 * 1024 * 1024;
    partial.modelPack!.readyBytes = 0;
    partial.modelPack!.downloadedBytes = 40 * 1024 * 1024;
    cmd.mockResolvedValue(snapshot(partial));
    render(<LocalModelsPanel />);

    expect(await screen.findByText("已暂停 · 40.0 MB / 100.0 MB")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "继续下载本地测试" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "卸载本地测试" })).toBeInTheDocument();
    expect(screen.queryByRole("radiogroup", { name: "本地测试运行模式" })).toBeNull();
  });
});

describe("插件页", () => {
  beforeEach(() => { cmd.mockReset(); listeners.clear(); resetDownloads(); });
  afterEach(cleanup);

  it("只列连接器插件，模型包归本地模型页", async () => {
    cmd.mockResolvedValue({ apiVersion: 5, errors: [], plugins: [plugin(), plugin({ id: "connector", name: "连接器", runtimeKind: "javascript", modelPack: undefined })] });
    render(<PluginsPanel />);
    expect(await screen.findByText("连接器")).toBeInTheDocument();
    expect(screen.queryByText("本地测试")).not.toBeInTheDocument();
  });

  it("展示官方插件目录并支持一键安装与版本更新", async () => {
    officialPlugins.push(
      {
        id: "teleai-xingchen-asr",
        name: "天翼 AI 星辰语音识别",
        description: "普通话实时语音识别",
        version: "1.0.0",
        sizeBytes: 4471,
        capabilities: ["asr"],
        allowedHosts: ["api-maas.teleai.com.cn"],
      },
      {
        id: "connector",
        name: "连接器",
        description: "测试连接器",
        version: "1.2.0",
        sizeBytes: 3200,
        capabilities: ["asr"],
        allowedHosts: ["api.example.com"],
      },
    );
    const installedConnector = plugin({ id: "connector", name: "连接器", version: "1.0.0", runtimeKind: "javascript", modelPack: undefined });
    const installedTeleai = plugin({ id: "teleai-xingchen-asr", name: "天翼 AI 星辰语音识别", version: "1.0.0", providerId: "teleai-xingchen-asr", runtimeKind: "javascript", modelPack: undefined });
    cmd
      .mockResolvedValueOnce({ apiVersion: 5, errors: [], plugins: [installedConnector] })
      .mockResolvedValueOnce({ apiVersion: 5, errors: [], plugins: [installedConnector, installedTeleai] });

    render(<PluginsPanel />);
    expect(await screen.findByText("天翼 AI 星辰语音识别")).toBeInTheDocument();
    expect(screen.getByText("访问域名：api-maas.teleai.com.cn")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "更新连接器" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "安装天翼 AI 星辰语音识别" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("install_official_provider_plugin", { pluginId: "teleai-xingchen-asr" }));
  });

  it("安装官方插件时展示加载状态，并在完成后提供一键去配置提示", async () => {
    officialPlugins.push({
      id: "teleai-xingchen-asr",
      name: "天翼星辰",
      description: "普通话实时语音识别",
      version: "1.0.1",
      sizeBytes: 4930,
      capabilities: ["asr"],
      allowedHosts: ["api-maas.teleai.com.cn"],
    });
    const installedTeleai = plugin({
      id: "teleai-xingchen-asr",
      name: "天翼星辰",
      version: "1.0.1",
      providerId: "teleai-xingchen-asr",
      runtimeKind: "javascript",
      modelPack: undefined,
    });
    let resolveInstall!: (value: unknown) => void;
    cmd
      .mockResolvedValueOnce({ apiVersion: 5, errors: [], plugins: [] })
      .mockImplementationOnce(() => new Promise((resolve) => { resolveInstall = resolve; }));

    const onConfigureProvider = vi.fn();
    const { container } = render(<PluginsPanel onConfigureProvider={onConfigureProvider} />);
    expect(await screen.findByText("天翼星辰")).toBeInTheDocument();
    expect(container.querySelector('[data-provider-icon="teleai"]')).not.toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "安装天翼星辰" }));
    expect(await screen.findByText("正在下载并校验官方插件包…")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "安装天翼星辰" })).toBeDisabled();

    resolveInstall({ apiVersion: 5, errors: [], plugins: [installedTeleai] });
    await waitFor(() => expect(screen.queryByText("正在下载并校验官方插件包…")).toBeNull());
  });

  it("已安装的本地导入插件直接展示清单简介并按复用品牌渲染图标", async () => {
    cmd.mockResolvedValue({
      apiVersion: 5,
      errors: [],
      plugins: [
        plugin({
          id: "official.bailian-livetranslate",
          name: "阿里云百炼同声传译",
          description: "支持声音克隆实时语音翻译与双语字幕同步。",
          providerId: "bailian-livetranslate",
          credentialProviderId: "bailian",
          runtimeKind: "javascript",
          modelPack: undefined,
        }),
      ],
    });
    const { container } = render(<PluginsPanel />);
    expect(await screen.findByText("阿里云百炼同声传译")).toBeInTheDocument();
    expect(screen.getByText("支持声音克隆实时语音翻译与双语字幕同步。")).toBeInTheDocument();
    expect(container.querySelector('[data-provider-icon="bailian"]')).not.toBeNull();
  });
});
