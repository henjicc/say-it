import { describe, expect, it } from "vitest";
import { recommendedPlan, type HardwareSummary } from "./localModelNeeds";

const mac = (gpuAvailableMb: number, gpuMemoryMb = 12288): HardwareSummary => ({
  gpuName: "Apple M3", gpuMemoryMb, gpuAvailableMb, memoryMb: 18432, unifiedMemory: true,
});

describe("本地模型推荐组合", () => {
  it("空闲充足时识别和整理都选最好的，并算合计占用", () => {
    expect(recommendedPlan(mac(10000))).toEqual({
      asr: "official.transcribe-qwen3-asr-1.7b", polish: "official.llama-polish-4b", footprintMb: 5300, eased: false,
    });
  });

  it("一时被占满只在总量的六成到全量之间拉动，不改推荐", () => {
    expect(recommendedPlan(mac(1000))?.polish).toBe("official.llama-polish-4b");
  });

  it("总量不够放下合计时整理降一档，空闲偏少时标出", () => {
    const plan = recommendedPlan(mac(6000, 5500));
    expect(plan).toMatchObject({ asr: "official.transcribe-qwen3-asr-1.7b", polish: "official.llama-polish-1.7b" });
    expect(plan?.eased).toBe(false);
    expect(recommendedPlan(mac(4000, 9000))).toMatchObject({ polish: "official.llama-polish-1.7b", eased: true });
  });

  it("没有显卡时只推荐处理器能跑的识别，没读到硬件时不推荐", () => {
    expect(recommendedPlan({ gpuName: null, gpuMemoryMb: 0, gpuAvailableMb: 0, memoryMb: 16384, unifiedMemory: false }))
      .toMatchObject({ asr: "official.sherpa-funasr-nano-ctc", polish: undefined });
    expect(recommendedPlan(undefined)).toBeUndefined();
  });
});
