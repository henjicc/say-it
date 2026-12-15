import { create } from "zustand";
import { t } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";
import { useProviderStore, type ProviderProfile } from "@/store/useProviderStore";
import { useExecutionModeStore } from "@/store/useExecutionModeStore";

/** 上下文模板中引用全局热词的变量，与后端 `application::customization` 保持一致。 */
export const HOTWORDS_PLACEHOLDER = "{{hotwords}}";
/** 智能处理提示词中引用全局上下文的变量。 */
export const GLOBAL_CONTEXT_PLACEHOLDER = "{{global_context}}";

export const MIN_HOTWORD_WEIGHT = 1;
export const MAX_HOTWORD_WEIGHT = 5;
export const DEFAULT_HOTWORD_WEIGHT = 4;
/** 供应商侧的上下文长度上限，与后端截断规则一致，用于界面提示。 */
export const MAX_CONTEXT_CHARS = 400;
/** 热词条数上限，与后端 `MAX_HOTWORDS` 一致。 */
export const MAX_HOTWORDS = 500;

export interface Hotword {
  text: string;
  weight: number;
}

export interface CustomizationPrefs {
  hotwords: Hotword[];
  contextTemplate: string;
}

export interface ProviderSyncResult {
  providerId: string;
  displayName: string;
  ok: boolean;
  message: string;
}

interface SyncResponse {
  results: ProviderSyncResult[];
  providers: unknown;
}

function defaults(): CustomizationPrefs {
  return { hotwords: [], contextTemplate: "" };
}

function normalize(value: unknown): CustomizationPrefs {
  const source = (value ?? {}) as Partial<CustomizationPrefs>;
  const hotwords = Array.isArray(source.hotwords) ? source.hotwords : [];
  return {
    hotwords: hotwords
      .filter((item): item is Hotword => !!item && typeof item.text === "string")
      .map((item) => ({
        text: item.text,
        weight: Number.isFinite(item.weight)
          ? Math.min(MAX_HOTWORD_WEIGHT, Math.max(MIN_HOTWORD_WEIGHT, Math.round(item.weight)))
          : DEFAULT_HOTWORD_WEIGHT,
      })),
    contextTemplate: typeof source.contextTemplate === "string" ? source.contextTemplate : "",
  };
}

/**
 * 上下文预览：与后端 `render_context` 同规则——上下文完全由模板决定，
 * 模板留空不下发，模板里没有 {{hotwords}} 就不带热词。
 */
export function renderContextPreview(prefs: CustomizationPrefs): string {
  const template = prefs.contextTemplate.trim();
  if (!template) return "";
  const hotwordsText = prefs.hotwords
    .map((item) => item.text.trim())
    .filter(Boolean)
    .join(" ");
  const rendered = template.split(HOTWORDS_PLACEHOLDER).join(hotwordsText);
  return [...rendered.trim()].slice(0, MAX_CONTEXT_CHARS).join("");
}

/** 热词自动同步到云端的防抖时长：编辑停顿这么久才推送，避免逐字触发厂商接口。 */
const AUTO_SYNC_DELAY_MS = 1500;

export type SyncState = "idle" | "pending" | "syncing" | "done" | "error";

/** 是否参与云端词表同步。判定与后端 `sync_targets` 保持一致，只在这里定义一次。 */
export function supportsHotwordSync(profile: ProviderProfile): boolean {
  return (
    profile.enabled &&
    (profile.capabilities.includes("customization") ||
      (profile.actions?.includes("manageHotwords") ?? false))
  );
}

/** 只比较真正会上传的内容：空白词条与权重之外的改动不该触发同步。 */
function hotwordsFingerprint(prefs: CustomizationPrefs): string {
  return JSON.stringify(
    prefs.hotwords
      .map((item) => ({ text: item.text.trim(), weight: item.weight }))
      .filter((item) => item.text.length > 0),
  );
}

interface CustomizationState {
  prefs: CustomizationPrefs;
  /**
   * 是否已经从 Rust 权威配置填充过。
   *
   * 本 store **没有 localStorage 镜像**，热词与上下文模板的唯一来源就是启动时的
   * hydrateCustomizationPrefs。若初始化失败（自定义数据目录所在盘未挂载、settings
   * 落盘失败等），store 会停在空默认值上；此时用户随手加一条热词，patch 就会把
   * `{ ...空默认值, 新热词 }` 整份发给后端，把磁盘上真实的几百条热词与上下文模板
   * 覆盖掉，且不可恢复。所以未填充时一律拒绝写入。
   */
  hydrated: boolean;
  syncState: SyncState;
  syncMessage: string;
  syncResults: ProviderSyncResult[];
  /**
   * 写入热词/上下文。
   *
   * 传函数时会在**真正轮到这次写入**的那一刻拿最新的 prefs 计算负载。热词的增删改都是
   * 按下标算的，若沿用渲染时捕获的数组，第一次保存还没返回就做第二次操作，后者会基于
   * 旧数组算出负载并把前者整份覆盖掉。多次写入按调用顺序串行，不再互相竞争。
   */
  patch: (
    partial:
      | Partial<CustomizationPrefs>
      | ((current: CustomizationPrefs) => Partial<CustomizationPrefs>),
  ) => Promise<void>;
  pullFromProvider: (providerId: string) => Promise<void>;
  clearProviders: () => Promise<void>;
}

let autoSyncTimer: number | undefined;
let syncedFingerprint: string | undefined;
/** 串行化写入队列：热词的增删改必须按调用顺序落盘，否则彼此覆盖。 */
let writeChain: Promise<void> = Promise.resolve();
/** 最近一次成功落盘或从后端水合的配置快照，写入失败时回滚到这里。 */
let confirmedPrefs: CustomizationPrefs = defaults();
let latestPatchSeq = 0;

function cancelAutoSync() {
  if (autoSyncTimer !== undefined) window.clearTimeout(autoSyncTimer);
  autoSyncTimer = undefined;
}

/**
 * 把当前热词状态同步到所有支持云端词表的供应商。没有同步目标时才跳过。
 *
 * 热词被删光同样要同步：那是一次**清空**。此前这里对空列表提前 return（后端也拒收
 * 空热词），供应商侧的旧词表和 vocabularyIds 会一直留着并在识别时继续下发——用户以为
 * 删干净了，实际毫无变化。
 */
async function runAutoSync() {
  const state = useCustomizationStore.getState();
  const fingerprint = hotwordsFingerprint(state.prefs);
  if (useExecutionModeStore.getState().mode === "local") {
    syncedFingerprint = fingerprint;
    useCustomizationStore.setState({ syncState: "idle", syncMessage: "", syncResults: [] });
    return;
  }
  const clearing = fingerprint === "[]";
  const targets = useProviderStore.getState().profiles.filter(supportsHotwordSync);
  if (targets.length === 0) {
    syncedFingerprint = fingerprint;
    useCustomizationStore.setState({ syncState: "idle", syncMessage: "", syncResults: [] });
    return;
  }
  useCustomizationStore.setState({
    syncState: "syncing",
    syncMessage: clearing ? t("dictation.customization.syncClearing") : t("dictation.customization.syncing"),
  });
  try {
    const response = await cmd<SyncResponse>(CMD.customizationSyncProviders);
    useProviderStore.getState().hydrateCatalog(response.providers);
    syncedFingerprint = fingerprint;
    const failed = response.results.filter((item) => !item.ok);
    useCustomizationStore.setState({
      syncResults: response.results,
      syncState: failed.length ? "error" : "done",
      syncMessage: failed.length
        ? t("dictation.customization.syncPartialFailed")
        : clearing
          ? t("dictation.customization.syncCleared")
          : t("dictation.customization.syncDone"),
    });
  } catch (error) {
    useCustomizationStore.setState({
      syncState: "error",
      syncMessage: t("dictation.customization.syncFailed", { error: String(error) }),
      syncResults: [],
    });
  }
}

function scheduleAutoSync() {
  const fingerprint = hotwordsFingerprint(useCustomizationStore.getState().prefs);
  if (fingerprint === syncedFingerprint) return;
  if (useExecutionModeStore.getState().mode === "local") {
    cancelAutoSync();
    syncedFingerprint = fingerprint;
    useCustomizationStore.setState({ syncState: "idle", syncMessage: "", syncResults: [] });
    return;
  }
  cancelAutoSync();
  useCustomizationStore.setState({ syncState: "pending", syncMessage: t("dictation.customization.syncPending") });
  autoSyncTimer = window.setTimeout(() => {
    autoSyncTimer = undefined;
    void runAutoSync();
  }, AUTO_SYNC_DELAY_MS);
}

export const useCustomizationStore = create<CustomizationState>((set, get) => ({
  prefs: defaults(),
  hydrated: false,
  syncState: "idle",
  syncMessage: "",
  syncResults: [],

  patch: (partial) => {
    if (!get().hydrated) {
      return Promise.reject(new Error(t("dictation.customization.notHydrated")));
    }
    const current = get().prefs;
    const changes = typeof partial === "function" ? partial(current) : partial;
    const next = { ...current, ...changes };
    const hotwordsChanged = "hotwords" in changes;
    const seq = ++latestPatchSeq;
    // 同步更新界面状态，避免受控输入框在等待异步落盘期间收到滞后旧值而打断中文输入法组合态。
    set({ prefs: next });

    const run = writeChain.then(async () => {
      try {
        await cmd(CMD.updateAppSettings, { domain: "customization", value: next });
        confirmedPrefs = next;
        if (hotwordsChanged) scheduleAutoSync();
      } catch (error) {
        if (seq === latestPatchSeq) {
          set({ prefs: confirmedPrefs });
        }
        throw error;
      }
    });
    // 链条不能因为一次失败就断掉，但错误仍要交给调用方。
    writeChain = run.catch(() => {});
    return run;
  },

  pullFromProvider: async (providerId) => {
    cancelAutoSync();
    const prefs = await cmd<CustomizationPrefs>(CMD.customizationPullFromProvider, { providerId });
    const next = normalize(prefs);
    // 拉下来的就是云端现状，不需要再推回去。
    syncedFingerprint = hotwordsFingerprint(next);
    confirmedPrefs = next;
    latestPatchSeq += 1;
    set({ prefs: next, syncResults: [], syncState: "idle", syncMessage: "" });
  },

  clearProviders: async () => {
    cancelAutoSync();
    const response = await cmd<SyncResponse>(CMD.customizationClearProviders);
    useProviderStore.getState().hydrateCatalog(response.providers);
    // 云端已清空，本地热词与云端不再一致，下次编辑要重新推送。
    syncedFingerprint = undefined;
    set({ syncResults: response.results, syncState: "idle", syncMessage: "" });
  },
}));

export function hydrateCustomizationPrefs(value: Record<string, unknown> | undefined) {
  const prefs = normalize(value);
  // 启动时的已存配置视为与云端一致，不因为打开应用就触发一次同步。
  syncedFingerprint = hotwordsFingerprint(prefs);
  confirmedPrefs = prefs;
  latestPatchSeq += 1;
  useCustomizationStore.setState({ prefs, hydrated: true });
}
