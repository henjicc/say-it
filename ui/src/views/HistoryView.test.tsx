import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HistoryView } from "./HistoryView";

const cmd = vi.fn();
const events = vi.hoisted(() => new Map<string, () => void>());
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => `asset://${path}`,
}));
vi.mock("@/views/history/UsageSummaryLine", () => ({ UsageSummaryLine: () => null }));

vi.mock("@/lib/tauri", () => ({
  CMD: {
    queryHistory: "query_history",
    confirmHistoryFinalText: "confirm_history_final_text",
    discardHistoryFinalText: "discard_history_final_text",
    retryHistoryInjection: "retry_history_injection",
    deleteHistoryEntry: "delete_history_entry",
    getHistoryAudioPath: "get_history_audio_path",
    getLearningOverview: "get_learning_overview",
    queryLearningRules: "query_learning_rules",
    confirmHistoryLearning: "confirm_history_learning",
    rejectHistoryLearning: "reject_history_learning",
    setLearningRuleScope: "set_learning_rule_scope",
    setLearningRuleEnabled: "set_learning_rule_enabled",
    deleteLearningRule: "delete_learning_rule",
    generatePreferenceSummary: "generate_preference_summary",
    confirmPreferenceSummary: "confirm_preference_summary",
  },
  EVT: { historyChanged: "history-changed" },
  cmd: (...args: unknown[]) => cmd(...args),
  on: vi.fn(async (event: string, handler: () => void) => {
    events.set(event, handler);
    return () => events.delete(event);
  }),
}));

describe("HistoryView", () => {
  afterEach(cleanup);
  beforeEach(() => {
    events.clear();
    cmd.mockReset();
    cmd.mockImplementation((name: string) => {
      if (name === "get_learning_overview") return Promise.resolve({ observationEnabled: false, learningEnabled: false, cloudContextEnabled: false, pendingCount: 0, activeRuleCount: 0, eligibleSampleCount: 0, eligibleEntryCount: 0, summaryAvailable: false });
      if (name === "query_learning_rules") return Promise.resolve([]);
      if (name === "query_history") return Promise.resolve({ items: [{ id: "one", createdAt: 1, taskKind: "dictation", sourceText: "你好", outputText: "你好，世界", smartProcessingApplied: true, learningStatus: "none", appliedRuleIds: [], diffSegments: [], instruction: "", appName: "Notepad", processName: "notepad.exe", providerId: "fake", modelId: "fake", status: "succeeded", durationMs: 20 }], total: 1 });
      return Promise.resolve(undefined);
    });
  });

  it("renders observed draft differences and requires confirmation for medium confidence", async () => {
    cmd.mockResolvedValueOnce({ items: [{
      id: "observed", createdAt: 1, taskKind: "dictation", sourceText: "原文", outputText: "系统结果",
      finalText: "最终结果", finalTextConfidence: "medium", finalTextSource: "click",
      smartProcessingApplied: true,
      diffSegments: [{ kind: "delete", text: "系统" }, { kind: "insert", text: "最终" }, { kind: "equal", text: "结果" }],
      status: "succeeded", durationMs: 20,
    }], total: 1 });
    render(<HistoryView />);
    expect(await screen.findByText("最终结果")).toBeInTheDocument();
    expect(screen.getByText(/待确认/)).toBeInTheDocument();
    expect(screen.getByLabelText("最终草稿差异")).toHaveTextContent("系统最终结果");
    fireEvent.click(screen.getByRole("button", { name: "确认并学习" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("confirm_history_final_text", { id: "observed", finalText: "最终结果" }));
  });
  it("renders persisted history and its source application", async () => {
    render(<HistoryView />);
    expect(await screen.findByText("你好，世界")).toBeInTheDocument();
    expect(screen.getByText("Notepad")).toBeInTheDocument();
    expect(screen.getByText("识别原文")).toBeInTheDocument();
    expect(screen.getByText("你好")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "复制原文", hidden: true })).toBeInTheDocument();
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("query_history", expect.anything()));
  });

  it("shows audio playback button only when entry has audioPath and requests backend path", async () => {
    const playSpy = vi.fn().mockResolvedValue(undefined);
    const pauseSpy = vi.fn();
    const loadSpy = vi.fn();
    vi.stubGlobal(
      "Audio",
      class {
        src = "";
        onended: (() => void) | null = null;
        onerror: (() => void) | null = null;
        play = playSpy;
        pause = pauseSpy;
        load = loadSpy;
        removeAttribute() {}
      },
    );
    cmd.mockImplementation((name: string) => {
      if (name === "get_learning_overview") return Promise.resolve({ observationEnabled: false, learningEnabled: false, cloudContextEnabled: false, pendingCount: 0, activeRuleCount: 0, eligibleSampleCount: 0, eligibleEntryCount: 0, summaryAvailable: false });
      if (name === "query_learning_rules") return Promise.resolve([]);
      if (name === "get_history_audio_path") return Promise.resolve("C:/example/history-audio/with-audio.wav");
      if (name === "query_history") return Promise.resolve({ items: [{ id: "with-audio", createdAt: 1, taskKind: "dictation", sourceText: "测试", outputText: "测试", smartProcessingApplied: false, learningStatus: "none", appliedRuleIds: [], diffSegments: [], instruction: "", appName: "Notes", processName: "notes.exe", providerId: "local", modelId: "sensevoice", status: "succeeded", durationMs: 500, audioPath: "history-audio/with-audio.wav" }], total: 1 });
      return Promise.resolve(undefined);
    });
    render(<HistoryView />);
    const btn = await screen.findByRole("button", { name: "回放" });
    fireEvent.click(btn);
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("get_history_audio_path", { id: "with-audio" }));
    await waitFor(() => expect(playSpy).toHaveBeenCalledTimes(1));
    expect(screen.getByRole("button", { name: "停止" })).toBeInTheDocument();
    vi.unstubAllGlobals();
  });

  it("shows saved recognition while processing and prevents competing edits or injection", async () => {
    cmd.mockResolvedValueOnce({ items: [{ id: "pending", createdAt: 1, taskKind: "dictation", sourceText: "刚识别出的原文", outputText: "刚识别出的原文", status: "recognized" }], total: 1 });
    render(<HistoryView />);
    expect(await screen.findByText("刚识别出的原文")).toBeInTheDocument();
    expect(screen.getAllByText("原文已保存").length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: "复制" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "修正" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "重试注入" })).toBeDisabled();
  });

  it("shows a failure before recognition and preserves the full error without text actions", async () => {
    const error = "实时语音识别失败：[invalid_response] response has no text\n完整错误详情";
    cmd.mockResolvedValueOnce({ items: [{ id: "failed", createdAt: 1, taskKind: "dictation", sourceText: "", outputText: "", status: "failed", error }], total: 1 });
    render(<HistoryView />);
    expect(await screen.findByText("未获得识别文字")).toBeInTheDocument();
    expect(screen.getByText(/完整错误详情/).textContent).toBe(error);
    expect(screen.getByRole("button", { name: "复制错误" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "复制" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "修正" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "重试注入" })).toBeDisabled();
  });

  it("does not let an older raw-text query overwrite an updated result", async () => {
    let finishOld: (value: unknown) => void = () => {};
    cmd.mockImplementationOnce(() => new Promise((resolve) => { finishOld = resolve; }));
    render(<HistoryView />);
    await waitFor(() => expect(events.has("history-changed")).toBe(true));
    await act(async () => events.get("history-changed")?.());
    expect(await screen.findByText("你好，世界")).toBeInTheDocument();
    await act(async () => finishOld({ items: [], total: 0 }));
    expect(screen.getByText("你好，世界")).toBeInTheDocument();
  });

  it("shows active learning rules and allows temporarily disabling them", async () => {
    cmd.mockImplementation((name: string) => {
      if (name === "query_history") return Promise.resolve({ items: [], total: 0 });
      if (name === "get_learning_overview") return Promise.resolve({ observationEnabled: true, learningEnabled: true, cloudContextEnabled: false, pendingCount: 0, activeRuleCount: 1, eligibleSampleCount: 2, eligibleEntryCount: 2, summaryAvailable: false });
      if (name === "query_learning_rules") return Promise.resolve([{ id: "rule-one", pairKey: "pair", beforeText: "开放AI", afterText: "OpenAI", appName: "Notes", scope: "app", origin: "observed", status: "active", evidenceCount: 2, confirmedCount: 0, negativeCount: 0, hotwordSuggested: false }]);
      return Promise.resolve(undefined);
    });
    render(<HistoryView />);
    expect(await screen.findByText(/开放AI/)).toBeInTheDocument();
    expect(screen.getByText(/2 次证据 · 生效中/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "停用" }));
    await waitFor(() => expect(cmd).toHaveBeenCalledWith("set_learning_rule_enabled", { id: "rule-one", enabled: false }));
  });

  it("refetches when paginating past page 2 and switching search/filters within the filtered cache slot", async () => {
    cmd.mockImplementation((name: string, payload?: { query?: { offset?: number; status?: string; search?: string } }) => {
      if (name === "get_learning_overview") return Promise.resolve({ observationEnabled: false, learningEnabled: false, cloudContextEnabled: false, pendingCount: 0, activeRuleCount: 0, eligibleSampleCount: 0, eligibleEntryCount: 0, summaryAvailable: false });
      if (name === "query_learning_rules") return Promise.resolve([]);
      if (name === "query_history") {
        const offset = payload?.query?.offset ?? 0;
        const status = payload?.query?.status ?? "";
        const search = payload?.query?.search ?? "";
        return Promise.resolve({
          items: [{ id: `row-${offset}-${status}-${search}`, createdAt: 1, taskKind: "dictation", sourceText: "", outputText: `第${offset}条-${status || "all"}-${search || "none"}`, status: "succeeded", durationMs: 10 }],
          total: 90,
        });
      }
      return Promise.resolve(undefined);
    });

    render(<HistoryView />);
    expect(await screen.findByText("第0条-all-none")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "下一页" }));
    expect(await screen.findByText("第30条-all-none")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "下一页" }));
    expect(await screen.findByText("第60条-all-none")).toBeInTheDocument();

    const searchInput = screen.getByLabelText("搜索历史");
    fireEvent.change(searchInput, { target: { value: "a" } });
    expect(await screen.findByText("第0条-all-a")).toBeInTheDocument();

    fireEvent.change(searchInput, { target: { value: "ab" } });
    expect(await screen.findByText("第0条-all-ab")).toBeInTheDocument();
  });
});
