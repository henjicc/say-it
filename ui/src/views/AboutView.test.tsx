import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const cmd = vi.fn();
const saveDialog = vi.fn();
const copyText = vi.fn();
vi.mock("@/lib/tauri", () => ({
  CMD: new Proxy({}, { get: (_target, key) => String(key) }),
  cmd: (...args: unknown[]) => cmd(...args),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({
  save: (...args: unknown[]) => saveDialog(...args),
}));
vi.mock("@/lib/clipboard", () => ({
  copyText: (...args: unknown[]) => copyText(...args),
}));
vi.mock("@tauri-apps/api/app", () => ({
  getName: async () => "说吧!",
  getVersion: async () => "0.5.0-beta.1",
}));
vi.stubEnv("DEV", false);

const { AboutDialog, AboutInfoSection } = await import("./AboutView");
const { useDeveloperStore } = await import("@/store/useDeveloperStore");
const { useAppSettings } = await import("@/store/useAppSettingsStore");

afterEach(cleanup);

describe("关于", () => {
  it("连点图标 7 次打开开发者模式，中途提示还差几次", async () => {
    useDeveloperStore.setState({ enabled: false });
    // 设置在启动时已载入。
    const settings = { assistantPrefs: {}, historyPrefs: {}, diagnosticsPrefs: {} };
    useAppSettings.setState({ settings });
    cmd.mockResolvedValue(settings);
    render(<AboutDialog open onClose={() => {}} />);
    const icon = screen.getByRole("button", { name: /图标/ });

    for (let i = 0; i < 6; i += 1) fireEvent.click(icon);
    expect(screen.getByRole("status").textContent).toBe("再点 1 次开启开发者模式");
    expect(useDeveloperStore.getState().enabled).toBe(false);

    fireEvent.click(icon);
    await waitFor(() => expect(useDeveloperStore.getState().enabled).toBe(true));
    expect(cmd).toHaveBeenCalledWith("updateAppSettings", {
      domain: "diagnostics",
      value: { developerMode: true },
    });
  });

  it("标题感叹号展示为半角并可打开 GitHub 仓库与 GPL-3.0 协议", async () => {
    cmd.mockResolvedValue(undefined);
    render(<AboutDialog open onClose={() => {}} />);

    await waitFor(() =>
      expect(screen.getByRole("heading", { level: 2 }).textContent).toBe("说吧!"),
    );

    fireEvent.click(screen.getByRole("button", { name: "henjicc/say-it" }));
    await waitFor(() =>
      expect(cmd).toHaveBeenCalledWith("openExternalLink", {
        url: "https://github.com/henjicc/say-it",
      }),
    );

    fireEvent.click(screen.getByRole("button", { name: "GPL-3.0" }));
    await waitFor(() =>
      expect(cmd).toHaveBeenCalledWith("openExternalLink", {
        url: "https://github.com/henjicc/say-it/blob/main/LICENSE",
      }),
    );
  });

  it("支持复制脱敏诊断摘要并导出不含正文的诊断包", async () => {
    cmd.mockReset();
    copyText.mockReset();
    saveDialog.mockReset();
    cmd.mockImplementation(async (name: string) => {
      if (name === "getDiagnosticSummary") return "### SayIt 诊断摘要";
      return undefined;
    });
    saveDialog.mockResolvedValue("C:\\Users\\example\\say-it-diagnostics.zip");
    render(<AboutDialog open onClose={() => {}} />);

    fireEvent.click(screen.getByRole("button", { name: "复制摘要" }));
    await waitFor(() => expect(copyText).toHaveBeenCalledWith("### SayIt 诊断摘要"));
    expect(screen.getByRole("status").textContent).toContain("脱敏诊断摘要已复制");

    fireEvent.click(screen.getByRole("button", { name: "导出诊断包" }));
    await waitFor(() =>
      expect(cmd).toHaveBeenCalledWith("exportDiagnosticBundle", {
        destination: "C:\\Users\\example\\say-it-diagnostics.zip",
        includeContent: false,
      }),
    );
    expect(screen.getByRole("status").textContent).toContain("不含输入内容");
  });

  it("内联软件信息区直接平铺展示品牌、链接与诊断入口，无需弹窗", async () => {
    cmd.mockReset();
    copyText.mockReset();
    cmd.mockImplementation(async (name: string) => {
      if (name === "getDiagnosticSummary") return "### SayIt 诊断摘要";
      return undefined;
    });
    render(<AboutInfoSection />);

    await waitFor(() => expect(screen.getByText("说吧!")).toBeTruthy());
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "henjicc/say-it" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "复制摘要" }));
    await waitFor(() => expect(copyText).toHaveBeenCalledWith("### SayIt 诊断摘要"));
    expect(screen.getByRole("status").textContent).toContain("脱敏诊断摘要已复制");
  });
});
