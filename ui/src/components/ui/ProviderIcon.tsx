import { useId, useMemo } from "react";
import {
  findModelIcon,
  findProviderIcon,
  renderBrandIconSvg,
  type BrandIconAsset,
  type BrandIconTheme,
  type BrandIconVariant,
} from "@henjicc/ai-sdk/icons";
import { Cloud } from "lucide-react";
import { AcpAgentIcon, AntigravityIcon, LocalModelIcon, TeleAiIcon, XfyunIcon } from "@/components/ui/icons";
import { cn } from "@/lib/cn";
import { resolveThemeTone, useThemeStore } from "@/store/useThemeStore";

export type ProviderIconTarget =
  | string
  | {
      id?: string;
      providerId?: string;
      kind?: string;
      adapter?: string;
      endpointProfile?: string;
    };

const NON_BRAND_IDS = new Set(["all", "default", "local", "other", "none", "custom", "open_router"]);

function pushCandidate(list: string[], raw: string | undefined) {
  const value = raw?.trim().toLowerCase();
  if (!value) return;
  if (!list.includes(value)) list.push(value);
}

/** 识别本地识别/润色模型来源，用于图标兜底与过滤。 */
export function isLocalProviderTarget(target?: ProviderIconTarget | null): boolean {
  if (!target) return false;
  if (typeof target === "string") {
    const normalized = target.trim().toLowerCase();
    return normalized === "local"
      || normalized.startsWith("local-")
      || normalized.startsWith("model-pack:")
      || normalized === "apple"
      || normalized === "apple-speech"
      || normalized === "sensevoice";
  }
  const kind = target.kind?.trim().toLowerCase() ?? "";
  if (kind.startsWith("model-pack:") || kind.startsWith("polish:local") || kind === "apple-speech" || kind === "local-ppocr") {
    return true;
  }
  return isLocalProviderTarget(target.providerId) || isLocalProviderTarget(target.id);
}

function collectProviderIconCandidates(target?: ProviderIconTarget | null): {
  candidates: string[];
  endpointProfile?: string;
} {
  if (!target || isLocalProviderTarget(target)) return { candidates: [] };

  const candidates: string[] = [];
  let endpointProfile: string | undefined;

  const collectFromRaw = (raw: string | undefined) => {
    const value = raw?.trim().toLowerCase();
    if (!value) return;
    if (value.startsWith("sdk:")) {
      pushCandidate(candidates, value.slice("sdk:".length));
      return;
    }
    if (value.startsWith("llm:")) {
      pushCandidate(candidates, value.slice("llm:".length));
      return;
    }
    if (value.startsWith("acp:")) {
      const preset = value.slice("acp:".length);
      if (preset === "codex") pushCandidate(candidates, "openai");
      else if (preset === "claude") pushCandidate(candidates, "anthropic");
      else if (preset === "antigravity") pushCandidate(candidates, "antigravity");
      else pushCandidate(candidates, "acp-agent");
      return;
    }
    if (value.startsWith("acp-")) {
      const firstSegment = value.slice("acp-".length).split("-")[0];
      if (firstSegment === "codex") pushCandidate(candidates, "openai");
      else if (firstSegment === "claude") pushCandidate(candidates, "anthropic");
      else if (firstSegment === "antigravity") pushCandidate(candidates, "antigravity");
      else pushCandidate(candidates, "acp-agent");
      return;
    }
    if (value.startsWith("plugin:")) {
      const rest = value.slice("plugin:".length);
      pushCandidate(candidates, rest);
      if (rest.startsWith("official.")) {
        const stripped = rest.slice("official.".length);
        pushCandidate(candidates, stripped);
        const firstSegment = stripped.split(/[-.]/)[0];
        if (firstSegment) pushCandidate(candidates, firstSegment);
      }
      return;
    }
    pushCandidate(candidates, value);
    // 可添加的大模型供应商 ID 形如 `llm-deepseek`、`llm-kimi-xxxx`，提取去前缀后的主段。
    if (value.startsWith("llm-")) {
      const rest = value.slice("llm-".length);
      pushCandidate(candidates, rest);
      const firstSegment = rest.split("-")[0];
      if (firstSegment) pushCandidate(candidates, firstSegment);
    } else if (value.startsWith("official.")) {
      const rest = value.slice("official.".length);
      pushCandidate(candidates, rest);
      const firstSegment = rest.split(/[-.]/)[0];
      if (firstSegment) pushCandidate(candidates, firstSegment);
    }
  };

  if (typeof target === "string") {
    collectFromRaw(target);
  } else {
    endpointProfile = target.endpointProfile;
    collectFromRaw(target.providerId);
    collectFromRaw(target.adapter);
    collectFromRaw(target.kind);
    collectFromRaw(target.id);
  }

  return { candidates, endpointProfile };
}

type AppBrandIconId = "teleai" | "xfyun" | "antigravity" | "acp-agent";

/** 识别由应用内置补充的品牌矢量图标（例如官方插件供应商，尚未进入 SDK 图标库）。 */
function resolveAppBrandIcon(target?: ProviderIconTarget | null): AppBrandIconId | null {
  const { candidates } = collectProviderIconCandidates(target);
  for (const candidate of candidates) {
    if (candidate === "antigravity" || candidate === "agy") {
      return "antigravity";
    }
    if (candidate === "acp-agent") {
      return "acp-agent";
    }
    if (
      candidate === "teleai"
      || candidate.startsWith("teleai-")
      || candidate === "xingchen"
      || candidate.startsWith("xingchen-")
    ) {
      return "teleai";
    }
    if (
      candidate === "xfyun"
      || candidate.startsWith("xfyun-")
      || candidate === "iflytek"
      || candidate.startsWith("iflytek-")
      || candidate === "xunfei"
      || candidate.startsWith("xunfei-")
    ) {
      return "xfyun";
    }
  }
  return null;
}

/**
 * 将「说吧！」内部供应商标识（`ProviderProfile`、引导配置项、adapter 或 providerId）
 * 解析为 `@henjicc/ai-sdk/icons` 中的规范品牌图标资产；未收录时返回 `null`。
 */
export function resolveProviderBrandIcon(target?: ProviderIconTarget | null): BrandIconAsset<string> | null {
  const { candidates, endpointProfile } = collectProviderIconCandidates(target);
  if (candidates.length === 0) return null;

  for (const candidate of candidates) {
    if (NON_BRAND_IDS.has(candidate)) continue;
    // 本应用中 Google Gemini 与 OpenAI 直接展示其高辨识度品牌图标（二者位于 SDK MODEL_ICONS 中）。
    if (candidate === "gemini") {
      const icon = findModelIcon("gemini");
      if (icon) return icon;
    }
    if (candidate === "openai") {
      const icon = findModelIcon("openai");
      if (icon) return icon;
    }
    const providerIcon = findProviderIcon(candidate, endpointProfile ? { endpointProfile } : undefined);
    if (providerIcon) return providerIcon;
  }

  for (const candidate of candidates) {
    if (NON_BRAND_IDS.has(candidate)) continue;
    const modelIcon = findModelIcon(candidate);
    if (modelIcon) return modelIcon;
  }

  return null;
}

export interface ProviderIconProps {
  provider?: ProviderIconTarget | null;
  /** 视觉变体：默认 `"color"`（纯单色品牌在 SDK 中自动沿用 `currentColor` 防暗底隐身）。 */
  variant?: BrandIconVariant;
  /** 宿主明暗主题；省略时自动跟随应用当前主题。 */
  theme?: BrandIconTheme;
  /** 未命中 SDK 图标时的兜底内容；传 `null` 表示不渲染兜底图标。 */
  fallback?: React.ReactNode;
  className?: string;
}

/**
 * 统一的供应商矢量图标组件：基于 `@henjicc/ai-sdk/icons` 的 24×24 光学平衡 SVG，
 * 自动跟随应用明暗色调并隔离 `<defs>` ID，防止同页多实例 SVG 冲突。
 */
export function ProviderIcon({
  provider,
  variant = "color",
  theme,
  fallback,
  className = "h-4 w-4",
}: ProviderIconProps) {
  const tone = useThemeStore((state) => resolveThemeTone(state.theme.tone, state.systemTone));
  const resolvedTheme: BrandIconTheme = theme ?? tone;
  const rawId = useId();
  const idPrefix = useMemo(() => `pi_${rawId.replace(/[^a-zA-Z0-9_-]/g, "")}`, [rawId]);
  const asset = useMemo(() => resolveProviderBrandIcon(provider), [provider]);
  const appBrandIcon = useMemo(() => (asset ? null : resolveAppBrandIcon(provider)), [asset, provider]);

  const svg = useMemo(() => {
    if (!asset) return null;
    return renderBrandIconSvg(asset, {
      variant,
      theme: resolvedTheme,
      idPrefix,
    });
  }, [asset, idPrefix, resolvedTheme, variant]);

  if (svg) {
    return (
      <span
        aria-hidden
        data-provider-icon={asset?.id}
        className={cn(
          "inline-flex shrink-0 items-center justify-center [&>svg]:h-full [&>svg]:w-full",
          className,
        )}
        dangerouslySetInnerHTML={{ __html: svg }}
      />
    );
  }

  if (appBrandIcon === "teleai") {
    return (
      <span
        aria-hidden
        data-provider-icon="teleai"
        className={cn(
          "inline-flex shrink-0 items-center justify-center [&>svg]:h-full [&>svg]:w-full",
          className,
        )}
      >
        <TeleAiIcon theme={resolvedTheme} variant={variant} idPrefix={idPrefix} />
      </span>
    );
  }

  if (appBrandIcon === "xfyun") {
    return (
      <span
        aria-hidden
        data-provider-icon="xfyun"
        className={cn(
          "inline-flex shrink-0 items-center justify-center [&>svg]:h-full [&>svg]:w-full",
          className,
        )}
      >
        <XfyunIcon theme={resolvedTheme} variant={variant} idPrefix={idPrefix} />
      </span>
    );
  }

  if (appBrandIcon === "antigravity") {
    return (
      <span
        aria-hidden
        data-provider-icon="antigravity"
        className={cn(
          "inline-flex shrink-0 items-center justify-center [&>svg]:h-full [&>svg]:w-full",
          className,
        )}
      >
        <AntigravityIcon theme={resolvedTheme} variant={variant} idPrefix={idPrefix} />
      </span>
    );
  }

  if (appBrandIcon === "acp-agent") {
    return (
      <span
        aria-hidden
        data-provider-icon="acp-agent"
        className={cn(
          "inline-flex shrink-0 items-center justify-center [&>svg]:h-full [&>svg]:w-full",
          className,
        )}
      >
        <AcpAgentIcon theme={resolvedTheme} variant={variant} />
      </span>
    );
  }

  if (fallback !== undefined) {
    return fallback ? (
      <span
        aria-hidden
        className={cn(
          "inline-flex shrink-0 items-center justify-center [&>svg]:h-full [&>svg]:w-full",
          className,
        )}
      >
        {fallback}
      </span>
    ) : null;
  }

  if (isLocalProviderTarget(provider)) {
    return (
      <span
        aria-hidden
        data-provider-icon="local"
        className={cn(
          "inline-flex shrink-0 items-center justify-center [&>svg]:h-full [&>svg]:w-full",
          className,
        )}
      >
        <LocalModelIcon theme={resolvedTheme} variant={variant} />
      </span>
    );
  }
  return <Cloud className={cn("shrink-0", className)} strokeWidth={1.6} aria-hidden />;
}
