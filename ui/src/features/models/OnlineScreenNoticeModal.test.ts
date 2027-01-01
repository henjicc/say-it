import { describe, expect, it } from "vitest";
import type { ProviderProfile } from "@/store/useProviderStore";
import { isVisionCapableLlm } from "./OnlineScreenNoticeModal";

function profile(kind: string): ProviderProfile {
  return { id: "test", kind, displayName: "Test", authKind: "api-key", capabilities: ["llm"], enabled: true };
}

describe("isVisionCapableLlm", () => {
  it("非 DeepSeek 供应商的 V4.1 Flash 支持看屏，纯文字的 V4 Flash 不支持", () => {
    expect(isVisionCapableLlm(profile("sdk:bailian"), "deepseek-v4.1-flash")).toBe(true);
    expect(isVisionCapableLlm(profile("sdk:volcengine"), "deepseek-v4-1-flash-261017")).toBe(true);
    expect(isVisionCapableLlm(profile("sdk:volcengine"), "deepseek-v4-flash-ga-260731")).toBe(false);
  });
});
