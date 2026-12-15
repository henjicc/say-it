import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useThemeStore } from "@/store/useThemeStore";
import { isLocalProviderTarget, ProviderIcon, resolveProviderBrandIcon } from "./ProviderIcon";

describe("resolveProviderBrandIcon", () => {
  it("resolves builtin, addable LLM, and alias providers to SDK brand icons", () => {
    expect(resolveProviderBrandIcon({ id: "bailian", kind: "sdk:bailian" })?.id).toBe("bailian");
    expect(resolveProviderBrandIcon({ id: "volcengine", kind: "sdk:volcengine" })?.id).toBe("volcengine");
    expect(resolveProviderBrandIcon({ id: "siliconflow", kind: "sdk:siliconflow" })?.id).toBe("siliconflow");
    expect(resolveProviderBrandIcon({ id: "llm-groq", kind: "llm:groq" })?.id).toBe("groq");
    expect(resolveProviderBrandIcon({ id: "llm-deepseek-abc123", kind: "llm:deepseek" })?.id).toBe("deepseek");
    expect(resolveProviderBrandIcon({ id: "llm-kimi", kind: "llm:kimi" })?.id).toBe("kimi");
    expect(resolveProviderBrandIcon({ id: "llm-bigmodel", kind: "llm:bigmodel" })?.id).toBe("bigmodel");
    expect(resolveProviderBrandIcon({ id: "llm-mimo", kind: "llm:mimo" })?.id).toBe("mimo");
    expect(resolveProviderBrandIcon({ id: "llm-minimax", kind: "llm:minimax" })?.id).toBe("minimax");
    expect(resolveProviderBrandIcon({ id: "llm-ppio", kind: "llm:ppio" })?.id).toBe("ppio");
    expect(resolveProviderBrandIcon({ id: "llm-anthropic", kind: "llm:anthropic" })?.id).toBe("anthropic");
    expect(resolveProviderBrandIcon({ id: "llm-gemini", kind: "llm:gemini" })?.id).toBe("gemini");
    expect(resolveProviderBrandIcon({ id: "llm-openai", kind: "llm:openai" })?.id).toBe("openai");
    expect(resolveProviderBrandIcon("google-ai-studio")?.id).toBe("google-ai-studio");
    expect(resolveProviderBrandIcon({ id: "bailian-livetranslate", providerId: "bailian", kind: "plugin:official.bailian-livetranslate" })?.id).toBe("bailian");
    expect(resolveProviderBrandIcon({ id: "official.bailian-livetranslate", kind: "plugin:official.bailian-livetranslate" })?.id).toBe("bailian");
  });

  it("returns null for local, custom, or uncataloged providers", () => {
    expect(resolveProviderBrandIcon("local")).toBeNull();
    expect(resolveProviderBrandIcon({ id: "local-polish-4b", kind: "model-pack:official.llama-polish-4b" })).toBeNull();
    expect(resolveProviderBrandIcon({ id: "llm-custom-1", kind: "llm:custom" })).toBeNull();
    expect(resolveProviderBrandIcon({ adapter: "open_router" })).toBeNull();
    expect(resolveProviderBrandIcon("default")).toBeNull();
  });
});

describe("ProviderIcon", () => {
  afterEach(() => {
    cleanup();
    useThemeStore.setState((state) => ({ theme: { ...state.theme, tone: "light" } }));
  });

  it("renders scoped SVG defs IDs across multiple instances and responds to dark/light tone", () => {
    useThemeStore.setState((state) => ({ theme: { ...state.theme, tone: "light" } }));
    const { container, rerender } = render(
      <div>
        <ProviderIcon provider="gemini" />
        <ProviderIcon provider="gemini" />
        <ProviderIcon provider="siliconflow" />
      </div>,
    );

    const geminiIcons = container.querySelectorAll('[data-provider-icon="gemini"]');
    expect(geminiIcons).toHaveLength(2);
    const firstGradientId = geminiIcons[0].querySelector("linearGradient")?.getAttribute("id");
    const secondGradientId = geminiIcons[1].querySelector("linearGradient")?.getAttribute("id");
    expect(firstGradientId).toBeTruthy();
    expect(secondGradientId).toBeTruthy();
    expect(firstGradientId).not.toBe(secondGradientId);

    const sfLightSvg = container.querySelector('[data-provider-icon="siliconflow"]')?.innerHTML;
    useThemeStore.setState((state) => ({ theme: { ...state.theme, tone: "dark" } }));
    rerender(
      <div>
        <ProviderIcon provider="gemini" />
        <ProviderIcon provider="gemini" />
        <ProviderIcon provider="siliconflow" />
      </div>,
    );
    const sfDarkSvg = container.querySelector('[data-provider-icon="siliconflow"]')?.innerHTML;
    expect(sfDarkSvg).not.toBe(sfLightSvg);
  });

  it("renders filled two-tone local model icon and responds to dark/light tone", () => {
    useThemeStore.setState((state) => ({ theme: { ...state.theme, tone: "light" } }));
    const { container, rerender } = render(<ProviderIcon provider="local" />);
    const lightHtml = container.querySelector('[data-provider-icon="local"]')?.innerHTML;
    expect(lightHtml).toContain("#1E293B");
    expect(lightHtml).toContain("#10B981");

    useThemeStore.setState((state) => ({ theme: { ...state.theme, tone: "dark" } }));
    rerender(<ProviderIcon provider="local" />);
    const darkHtml = container.querySelector('[data-provider-icon="local"]')?.innerHTML;
    expect(darkHtml).toContain("#52525B");
    expect(darkHtml).toContain("#34D399");
    expect(darkHtml).not.toBe(lightHtml);
  });

  it("renders bundled TeleAI brand icon with scoped gradient IDs, theme tone, and mono variant", () => {
    useThemeStore.setState((state) => ({ theme: { ...state.theme, tone: "light" } }));
    const { container, rerender } = render(
      <div>
        <ProviderIcon provider={{ id: "teleai-xingchen-asr", kind: "plugin:teleai-xingchen-asr" }} />
        <ProviderIcon provider="teleai-xingchen" />
      </div>,
    );

    const icons = container.querySelectorAll('[data-provider-icon="teleai"]');
    expect(icons).toHaveLength(2);
    const firstId = icons[0].querySelector("linearGradient")?.getAttribute("id");
    const secondId = icons[1].querySelector("linearGradient")?.getAttribute("id");
    expect(firstId).toBeTruthy();
    expect(secondId).toBeTruthy();
    expect(firstId).not.toBe(secondId);

    const lightHtml = icons[0].innerHTML;
    useThemeStore.setState((state) => ({ theme: { ...state.theme, tone: "dark" } }));
    rerender(
      <div>
        <ProviderIcon provider={{ id: "teleai-xingchen-asr", kind: "plugin:teleai-xingchen-asr" }} />
        <ProviderIcon provider="teleai-xingchen" variant="mono" />
      </div>,
    );

    const rerenderedIcons = container.querySelectorAll('[data-provider-icon="teleai"]');
    expect(rerenderedIcons[0].innerHTML).not.toBe(lightHtml);
    expect(rerenderedIcons[1].querySelector("defs")).toBeNull();
    expect(rerenderedIcons[1].innerHTML).toContain('fill="currentColor"');
  });

  it("renders bundled iFLYTEK brand icon with scoped gradient IDs, theme tone, and mono variant", () => {
    useThemeStore.setState((state) => ({ theme: { ...state.theme, tone: "light" } }));
    const { container, rerender } = render(
      <div>
        <ProviderIcon provider={{ id: "xfyun-iat-asr", kind: "plugin:xfyun-iat-asr" }} />
        <ProviderIcon provider="iflytek" />
      </div>,
    );

    const icons = container.querySelectorAll('[data-provider-icon="xfyun"]');
    expect(icons).toHaveLength(2);
    const firstId = icons[0].querySelector("linearGradient")?.getAttribute("id");
    const secondId = icons[1].querySelector("linearGradient")?.getAttribute("id");
    expect(firstId).toBeTruthy();
    expect(secondId).toBeTruthy();
    expect(firstId).not.toBe(secondId);

    const lightHtml = icons[0].innerHTML;
    useThemeStore.setState((state) => ({ theme: { ...state.theme, tone: "dark" } }));
    rerender(
      <div>
        <ProviderIcon provider={{ id: "xfyun-iat-asr", kind: "plugin:xfyun-iat-asr" }} />
        <ProviderIcon provider="iflytek" variant="mono" />
      </div>,
    );

    const rerenderedIcons = container.querySelectorAll('[data-provider-icon="xfyun"]');
    expect(rerenderedIcons[0].innerHTML).not.toBe(lightHtml);
    expect(rerenderedIcons[1].querySelector("defs")).toBeNull();
    expect(rerenderedIcons[1].innerHTML).toContain('fill="currentColor"');
  });

  it("falls back to vector icon when provider has no brand asset", () => {
    const { container } = render(<ProviderIcon provider={{ adapter: "custom" }} />);
    expect(container.querySelector("[data-provider-icon]")).toBeNull();
    expect(container.querySelector("svg")).not.toBeNull();
  });

  it("renders ACP Agent brand icons and treats ACP as non-local", () => {
    expect(isLocalProviderTarget({ id: "acp-codex-1", kind: "acp:codex" })).toBe(false);
    expect(resolveProviderBrandIcon({ id: "acp-codex-1", kind: "acp:codex" })?.id).toBe("openai");
    expect(resolveProviderBrandIcon({ id: "acp-claude-1", kind: "acp:claude" })?.id).toBe("anthropic");
    const { container } = render(
      <div>
        <ProviderIcon provider={{ id: "acp-antigravity-1", kind: "acp:antigravity" }} />
        <ProviderIcon provider={{ id: "acp-custom-1", kind: "acp:custom" }} />
      </div>,
    );
    expect(container.querySelector('[data-provider-icon="antigravity"]')).toBeInTheDocument();
    expect(container.querySelector('[data-provider-icon="acp-agent"]')).toBeInTheDocument();
  });
});
