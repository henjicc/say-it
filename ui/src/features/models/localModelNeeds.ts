import { useEffect } from "react";
import { useCachedQuery, type Query } from "@/hooks/useCachedQuery";
import { t } from "@/i18n";
import { isMacOS } from "@/lib/platform";
import { CMD, cmd } from "@/lib/tauri";

/** 后端 `detect_hardware` 的结果；读不到的项为 0 或空。 */
export interface HardwareSummary {
  gpuName: string | null;
  /** 显卡可用的内存；统一内存的 Mac 上是系统建议给显卡常驻的上限。 */
  gpuMemoryMb: number;
  /** 显卡现在还能用的内存（此刻的读数）；读不到为 0。 */
  gpuAvailableMb: number;
  memoryMb: number;
  /** 显卡与处理器共用内存（Apple 芯片）。 */
  unifiedMemory: boolean;
}

/** 本地模型按用途分的类：语音识别、听写整理、标点补全；目录里不认识的归「其他」。 */
export type LocalModelKind = "asr" | "polish" | "punct" | "other";

/** 识别模型的特性，用于在模型页筛选。 */
export type LocalModelFeature = "subtitle" | "hotword" | "cpu";

/** 本地模型的说明与对电脑的要求。数字来自实测，见 docs/experience 里本地模型的实测记录。 */
export interface LocalModelNeed {
  kind: Exclude<LocalModelKind, "other">;
  features: LocalModelFeature[];
  /** 一句短话说明这个模型做什么，以句号结尾。 */
  description: string;
  /** 一句话的占用说明。 */
  summary: string;
  /** 运行时实际占用的内存或显存，数字来自实测。 */
  footprintMb: number;
  /** 跑得顺需要的独立显存。 */
  gpuMemoryMb?: number;
  /** required：没有够用的显卡就别用；preferred：没有也能用处理器跑，只是慢。 */
  gpu?: "required" | "preferred";
}

// Mac 上这些模型都用芯片自带的显卡跑，占的是共用的内存。
export const LOCAL_MODEL_NEEDS: Record<string, LocalModelNeed> = {
  "official.transcribe-cohere-2.0": {
    footprintMb: 1700,
    kind: "asr",
    features: ["subtitle"],
    get description() { return t("models.localNeed.cohere2.description"); },
    get summary() { return isMacOS ? t("models.localNeed.cohere2.summaryMac") : t("models.localNeed.cohere2.summaryWin"); },
    gpuMemoryMb: 4 * 1024,
    gpu: "preferred",
  },
  "official.transcribe-cohere-2.0-nano": {
    footprintMb: 600,
    kind: "asr",
    features: ["subtitle", "cpu"],
    get description() { return t("models.localNeed.cohere2Nano.description"); },
    get summary() { return isMacOS ? t("models.localNeed.cohere2Nano.summaryMac") : t("models.localNeed.cohere2Nano.summaryWin"); },
  },
  "official.transcribe-qwen3-asr-1.7b": {
    footprintMb: 1800,
    kind: "asr",
    features: ["hotword"],
    get description() { return t("models.localNeed.qwen3Asr17b.description"); },
    get summary() { return isMacOS ? t("models.localNeed.qwen3Asr17b.summaryMac") : t("models.localNeed.qwen3Asr17b.summaryWin"); },
    gpuMemoryMb: 4 * 1024,
    gpu: "preferred",
  },
  "official.llama-polish-1.7b": {
    footprintMb: 1800,
    kind: "polish",
    features: [],
    get description() { return t("models.localNeed.polish17b.description"); },
    get summary() { return isMacOS ? t("models.localNeed.polish17b.summaryMac") : t("models.localNeed.polish17b.summaryWin"); },
    gpuMemoryMb: 4 * 1024,
    gpu: "required",
  },
  "official.llama-polish-4b": {
    footprintMb: 3500,
    kind: "polish",
    features: [],
    get description() { return t("models.localNeed.polish4b.description"); },
    get summary() { return isMacOS ? t("models.localNeed.polish4b.summaryMac") : t("models.localNeed.polish4b.summaryWin"); },
    gpuMemoryMb: 6 * 1024,
    gpu: "required",
  },
  "official.llama-polish-9b": {
    footprintMb: 5500,
    kind: "polish",
    features: [],
    get description() { return t("models.localNeed.polish9b.description"); },
    get summary() { return isMacOS ? t("models.localNeed.polish9b.summaryMac") : t("models.localNeed.polish9b.summaryWin"); },
    gpuMemoryMb: 8 * 1024,
    gpu: "required",
  },
  "official.transcribe-qwen3-asr-0.6b": {
    footprintMb: 1000,
    kind: "asr",
    features: ["hotword"],
    get description() { return t("models.localNeed.qwen3Asr06b.description"); },
    get summary() { return isMacOS ? t("models.localNeed.qwen3Asr06b.summaryMac") : t("models.localNeed.qwen3Asr06b.summaryWin"); },
    gpuMemoryMb: 2 * 1024,
    gpu: "preferred",
  },
  "official.sherpa-funasr-nano-ctc": {
    footprintMb: 550,
    kind: "asr",
    features: ["subtitle", "cpu"],
    get description() { return t("models.localNeed.funasrNano.description"); },
    get summary() { return t("models.localNeed.funasrNano.summary"); },
  },
  "official.sherpa-sensevoice-small": {
    footprintMb: 450,
    kind: "asr",
    features: ["subtitle", "cpu"],
    get description() { return t("models.localNeed.sensevoiceSmall.description"); },
    get summary() { return t("models.localNeed.sensevoiceSmall.summary"); },
  },
  "official.sherpa-paraformer-online": {
    footprintMb: 300,
    kind: "asr",
    features: ["cpu"],
    get description() { return t("models.localNeed.paraformerOnline.description"); },
    get summary() { return t("models.localNeed.paraformerOnline.summary"); },
  },
  "official.sherpa-ct-punct-zh-en": {
    footprintMb: 100,
    kind: "punct",
    features: ["cpu"],
    get description() { return t("models.localNeed.ctPunct.description"); },
    get summary() { return t("models.localNeed.ctPunct.summary"); },
  },
};

export function localModelKind(id: string): LocalModelKind {
  return LOCAL_MODEL_NEEDS[id]?.kind ?? "other";
}

/** 模型页分类与分类说明，按显示顺序排列。 */
export const LOCAL_MODEL_KINDS: ReadonlyArray<{ kind: LocalModelKind; label: string; hint: string }> = [
  { kind: "asr", get label() { return t("models.localKind.asr.label"); }, get hint() { return t("models.localKind.asr.hint"); } },
  { kind: "polish", get label() { return t("models.localKind.polish.label"); }, get hint() { return t("models.localKind.polish.hint"); } },
  { kind: "punct", get label() { return t("models.localKind.punct.label"); }, get hint() { return t("models.localKind.punct.hint"); } },
  { kind: "other", get label() { return t("models.localKind.other.label"); }, hint: "" },
];

/** 模型页上那一行的说明；不认识的模型为空。占用放在名称的悬停提示里。 */
export function localModelDescription(id: string): string | undefined {
  return LOCAL_MODEL_NEEDS[id]?.description;
}

/** 「本地模型」页的显示顺序，按推荐程度手动排。 */
const LOCAL_MODEL_ORDER = [
  "official.transcribe-cohere-2.0",
  "official.transcribe-qwen3-asr-1.7b",
  "official.transcribe-cohere-2.0-nano",
  "official.llama-polish-9b",
  "official.llama-polish-4b",
  "official.llama-polish-1.7b",
  "official.transcribe-qwen3-asr-0.6b",
  "official.sherpa-funasr-nano-ctc",
  "official.sherpa-sensevoice-small",
  "official.sherpa-paraformer-online",
  "official.sherpa-ct-punct-zh-en",
];

/** 推荐顺序里的位置；不认识的模型排在最后。 */
export function localModelRank(id: string): number {
  const index = LOCAL_MODEL_ORDER.indexOf(id);
  return index < 0 ? LOCAL_MODEL_ORDER.length : index;
}

const gb = (mb: number) => `${Math.round(mb / 1024)} GB`;

function known(hardware: HardwareSummary | undefined): hardware is HardwareSummary {
  return Boolean(hardware && (hardware.gpuMemoryMb || hardware.memoryMb));
}

/** 这台电脑的一句话描述；什么都没读到时为空。 */
export function hardwareLabel(hardware: HardwareSummary | undefined): string {
  if (!known(hardware)) return "";
  if (hardware.unifiedMemory) {
    const chip = hardware.gpuName ?? t("models.hardware.appleSilicon");
    return t("models.hardware.unifiedSummary", {
      chip,
      ram: gb(hardware.memoryMb),
      vram: gb(hardware.gpuMemoryMb),
    });
  }
  const gpu = hardware.gpuMemoryMb >= 1024 && hardware.gpuName
    ? t("models.hardware.discreteGpu", { gpuName: hardware.gpuName, vram: gb(hardware.gpuMemoryMb) })
    : t("models.hardware.noDiscreteGpu");
  return hardware.memoryMb ? t("models.hardware.withRam", { gpu, ram: gb(hardware.memoryMb) }) : gpu;
}

/** 系统报出的显存比标称值略少（6 GB 的卡报 6000 MB 左右），比较时留出这点余量。 */
const NOMINAL_SLACK_MB = 512;

/** 显卡够不够跑一个需要这么多显存的模型；没读到硬件信息时不下结论。 */
export function gpuEnough(hardware: HardwareSummary | undefined, gpuMemoryMb: number): boolean | undefined {
  return known(hardware) ? hardware.gpuMemoryMb + NOMINAL_SLACK_MB >= gpuMemoryMb : undefined;
}

/** 某个本地模型在这台电脑上合不合适。只用处理器的模型和没读到硬件信息时不提示。 */
export function hardwareFit(
  need: LocalModelNeed | undefined,
  hardware: HardwareSummary | undefined,
): { ok: boolean; text: string } | undefined {
  if (!need?.gpu || !need.gpuMemoryMb) return undefined;
  const enough = gpuEnough(hardware, need.gpuMemoryMb);
  if (enough === undefined) return undefined;
  if (enough) return { ok: true, text: t("models.hardware.fitOk") };
  if (hardware?.unifiedMemory) {
    return need.gpu === "required"
      ? {
          ok: false,
          text: t("models.hardware.macTooSmallRequired", {
            available: gb(hardware.gpuMemoryMb),
            required: gb(need.gpuMemoryMb),
          }),
        }
      : { ok: false, text: t("models.hardware.macTooSmallPreferred") };
  }
  return need.gpu === "required"
    ? { ok: false, text: t("models.hardware.gpuTooSmallRequired", { required: gb(need.gpuMemoryMb) }) }
    : { ok: false, text: t("models.hardware.gpuTooSmallPreferred") };
}

const GPU_ASR_PACK_ID = "official.transcribe-qwen3-asr-1.7b";
const CPU_ASR_PACK_ID = "official.sherpa-funasr-nano-ctc";
/** 听写整理的候选，从好到差；旗舰版占用太大，不作为推荐。 */
const POLISH_PACK_IDS = ["official.llama-polish-4b", "official.llama-polish-1.7b"];

/** 实时空闲只能把可用预算在标称总量的这个比例到 100% 之间拉动：一时被别的程序占满不改推荐，长期紧张也不会按标称虚高推荐。 */
const BUDGET_FLOOR = 0.6;

/** 留给系统和其他程序的内存：Mac 上显卡与处理器共用内存，留得多一些。 */
const reserveMb = (hardware: HardwareSummary) => (hardware.unifiedMemory ? 1024 : 512);

/** 能给本地模型用的预算：标称总量按此刻的空闲读数向下折中；读不到空闲读数时按总量。 */
function budgetMb(hardware: HardwareSummary, live: boolean): number {
  const total = hardware.gpuMemoryMb;
  if (!live || !hardware.gpuAvailableMb) return total;
  return Math.min(total, Math.max(hardware.gpuAvailableMb, total * BUDGET_FLOOR));
}

/** 占用的是显卡内存（只用处理器的模型不占）。 */
const gpuFootprintMb = (id: string) => (LOCAL_MODEL_NEEDS[id].gpu ? LOCAL_MODEL_NEEDS[id].footprintMb : 0);

function planFor(hardware: HardwareSummary, live: boolean): { asr: string; polish?: string } {
  const budget = budgetMb(hardware, live) + NOMINAL_SLACK_MB;
  const asr = budget >= LOCAL_MODEL_NEEDS[GPU_ASR_PACK_ID].gpuMemoryMb! ? GPU_ASR_PACK_ID : CPU_ASR_PACK_ID;
  const left = budget - gpuFootprintMb(asr) - reserveMb(hardware);
  const polish = POLISH_PACK_IDS.find((id) => budget >= LOCAL_MODEL_NEEDS[id].gpuMemoryMb! && gpuFootprintMb(id) <= left);
  return { asr, polish };
}

export interface RecommendedPlan {
  asr: string;
  polish?: string;
  /** 两个模型合计占用的内存或显存。 */
  footprintMb: number;
  /** 因为此刻空闲偏少，选得比按总量算更轻。 */
  eased: boolean;
}

/**
 * 这台电脑首选的「识别 + 整理」组合：识别优先，整理在剩下的预算里选最好的一档。
 * 预算按标称总量，再按此刻的空闲读数折中；没读到硬件信息时不推荐。
 */
export function recommendedPlan(hardware: HardwareSummary | undefined): RecommendedPlan | undefined {
  if (!known(hardware)) return undefined;
  const plan = planFor(hardware, true);
  const stable = planFor(hardware, false);
  const ids = [plan.asr, plan.polish].filter((id): id is string => Boolean(id));
  return {
    ...plan,
    footprintMb: ids.reduce((sum, id) => sum + LOCAL_MODEL_NEEDS[id].footprintMb, 0),
    eased: plan.asr !== stable.asr || plan.polish !== stable.polish,
  };
}

export const hardwareQuery: Query<HardwareSummary> = {
  key: "hardware",
  load: () => cmd<HardwareSummary>(CMD.detectHardware),
};

/** 空闲读数在页面上保持新鲜的刷新间隔。 */
const LIVE_REFRESH_MS = 10_000;

/**
 * 这台电脑的硬件信息；读到之前和读不到时为空，界面只是少一句提示。
 * live 为真时，页面开着期间定期重读，让「现在还剩多少」跟上其他程序的变化。
 */
export function useHardware(live = false): HardwareSummary | undefined {
  const { data, error, refresh } = useCachedQuery(hardwareQuery);
  useEffect(() => {
    if (error) console.error("读取硬件信息失败", error);
  }, [error]);
  useEffect(() => {
    if (!live) return;
    const timer = window.setInterval(() => void refresh(), LIVE_REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [live, refresh]);
  return data;
}
