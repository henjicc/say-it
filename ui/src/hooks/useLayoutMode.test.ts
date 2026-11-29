import { describe, expect, it } from "vitest";
import { nextLayoutMode } from "./useLayoutMode";

describe("nextLayoutMode", () => {
  it("switches by window width and restores the user's preferred mode when wide", () => {
    expect(nextLayoutMode("pro", 719, "pro")).toBe("simple");
    expect(nextLayoutMode("pro", 760, "pro")).toBe("pro");
    expect(nextLayoutMode("simple", 760, "pro")).toBe("simple");
    expect(nextLayoutMode("simple", 800, "pro")).toBe("pro");
    expect(nextLayoutMode("simple", 1080, "simple")).toBe("simple");
  });
});
