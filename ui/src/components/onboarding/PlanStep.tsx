import { useState } from "react";
import { SecretInput } from "@/components/ui/SecretInput";
import type { HardwareSummary } from "@/features/models/localModelNeeds";
import { useLocalModelProgress } from "@/features/models/localModels";
import { providerReady } from "@/features/models/providerModels";
import {
  apiKeyUrlForBundle,
  bundleAlreadyConfigured,
  findProviderForSpec,
  HYBRID_LLM_OPTIONS,
  hybridLlmAlreadyConfigured,
  LOCAL_FULL_ASR_TIERS,
  LOCAL_LITE_PACKS,
  localPlanPacks,
  localPolishDisallowed,
  localPolishFits,
  localPolishVramHint,
  ONLINE_BUNDLES,
  type HybridLlmId,
  type LocalAsrTier,
  type LocalPlanKey,
  type OnlineBundleId,
  type UsageMode,
} from "@/features/onboarding/setup";
import { ApiKeyLink } from "@/features/settings/apiKeyLinks";
import { cn } from "@/lib/cn";
import type { DataRootStatus } from "@/lib/tauri";
import { useProviderStore } from "@/store/useProviderStore";
import { PackDownloadPanel } from "./PackDownloadPanel";

/**
 * 第 3 步 · 一键配好方案（离线模式套餐 / 组合模式本地识别+云端润色 / 在线一站式服务商）。
 */
export function PlanStep({
  mode,
  hardware,
  dataRoot,
  localPlan,
  asrTier,
  onlineId,
  hybridLlmId,
  onlineKeys,
  hybridKeys,
  error,
  onSwitchToOnline,
  onOpenDirPicker,
  onLocalPlan,
  onAsrTier,
  onOnlineId,
  onHybridLlmId,
  onOnlineKeyChange,
  onHybridKeyChange,
}: {
  mode: UsageMode;
  hardware: HardwareSummary | undefined;
  dataRoot: DataRootStatus | undefined;
  localPlan: LocalPlanKey;
  asrTier: LocalAsrTier;
  onlineId: OnlineBundleId;
  hybridLlmId: HybridLlmId;
  onlineKeys: Record<string, Record<string, string>>;
  hybridKeys: Record<string, string>;
  error: string;
  onSwitchToOnline: () => void;
  onOpenDirPicker: () => void;
  onLocalPlan: (plan: LocalPlanKey) => void;
  onAsrTier: (tier: LocalAsrTier) => void;
  onOnlineId: (id: OnlineBundleId) => void;
  onHybridLlmId: (id: HybridLlmId) => void;
  onOnlineKeyChange: (bundleId: OnlineBundleId, field: string, value: string) => void;
  onHybridKeyChange: (llmId: HybridLlmId, value: string) => void;
}) {
  if (mode === "local") {
    return (
      <LocalPlanSection
        hardware={hardware}
        dataRoot={dataRoot}
        localPlan={localPlan}
        asrTier={asrTier}
        error={error}
        onSwitchToOnline={onSwitchToOnline}
        onOpenDirPicker={onOpenDirPicker}
        onLocalPlan={onLocalPlan}
        onAsrTier={onAsrTier}
      />
    );
  }
  if (mode === "hybrid") {
    return (
      <HybridPlanSection
        hybridLlmId={hybridLlmId}
        hybridKeys={hybridKeys}
        error={error}
        onHybridLlmId={onHybridLlmId}
        onHybridKeyChange={onHybridKeyChange}
      />
    );
  }
  return (
    <OnlinePlanSection
      onlineId={onlineId}
      onlineKeys={onlineKeys}
      error={error}
      onOnlineId={onOnlineId}
      onOnlineKeyChange={onOnlineKeyChange}
    />
  );
}

function LocalPlanSection({
  hardware,
  dataRoot,
  localPlan,
  asrTier,
  error,
  onSwitchToOnline,
  onOpenDirPicker,
  onLocalPlan,
  onAsrTier,
}: {
  hardware: HardwareSummary | undefined;
  dataRoot: DataRootStatus | undefined;
  localPlan: LocalPlanKey;
  asrTier: LocalAsrTier;
  error: string;
  onSwitchToOnline: () => void;
  onOpenDirPicker: () => void;
  onLocalPlan: (plan: LocalPlanKey) => void;
  onAsrTier: (tier: LocalAsrTier) => void;
}) {
  const gpuFits = localPolishFits(hardware);
  const fullDisabled = localPolishDisallowed(hardware);
  const items = localPlanPacks(localPlan, asrTier);
  const { downloading } = useLocalModelProgress(items.map((item) => item.id));
  const activeDir = dataRoot?.configuredRoot ?? "读取中…";

  const plans = [
    {
      key: "lite" as const,
      title: "轻量极速",
      badge: fullDisabled ? "适合你的电脑" : "极省资源",
      disabled: false,
      size: "约 650 MB",
      points: [
        "纯 CPU 流畅运行，不挑电脑",
        "Fun-ASR-Nano + 中英自动标点 + 本地去语气词",
      ],
    },
    {
      key: "full" as const,
      title: "全能本地",
      badge: gpuFits ? "推荐" : fullDisabled ? "需要独立显卡" : "高配推荐",
      disabled: fullDisabled,
      size: asrTier === "1.7b" ? "约 5.3 GB" : "约 4.1 GB",
      points: [
        "Qwen3-ASR 听写 + 本地 AI 智能润色",
        "理顺语序、长段分点、保留原本语气",
      ],
    },
  ];

  return (
    <div className="space-y-6" aria-label="选择离线方案">
      <div className="space-y-1.5 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">选择离线方案</h1>
        <p className="flex min-h-[24px] flex-wrap items-center justify-center gap-x-1.5 text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          <span>将自动下载到</span>
          <span className="inline-block max-w-[340px] truncate rounded-[var(--radius-xs)] bg-[var(--color-surface-hover)] px-1.5 py-0.5 font-mono text-xs leading-4 text-[var(--color-fg)]" title={activeDir}>
            {activeDir}
          </span>
          <button
            type="button"
            disabled={downloading || !dataRoot || dataRoot.restartRequired}
            onClick={onOpenDirPicker}
            className="text-xs font-medium text-[var(--color-accent-text)] hover:underline disabled:cursor-not-allowed disabled:opacity-45"
          >
            更改
          </button>
        </p>
      </div>

      {fullDisabled && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-sm)] bg-[color-mix(in_srgb,var(--color-warn)_12%,transparent)] px-4 py-3 text-xs text-[var(--color-warn)]">
          <span>{localPolishVramHint(hardware)}</span>
          <button
            type="button"
            onClick={onSwitchToOnline}
            className="shrink-0 font-medium underline"
          >
            改选在线
          </button>
        </div>
      )}

      <div role="radiogroup" aria-label="离线方案" className="grid grid-cols-1 items-stretch gap-4 md:grid-cols-2">
        {plans.map((plan) => {
          const selected = localPlan === plan.key;
          return (
            <div
              key={plan.key}
              role="radio"
              tabIndex={plan.disabled ? -1 : 0}
              aria-checked={selected}
              aria-disabled={plan.disabled}
              onClick={() => {
                if (!plan.disabled) onLocalPlan(plan.key);
              }}
              onKeyDown={(event) => {
                if (plan.disabled) return;
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  onLocalPlan(plan.key);
                }
              }}
              className={cn(
                "flex flex-col justify-between gap-4 rounded-[var(--radius-md)] bg-[var(--color-surface)] p-5 transition-colors",
                "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                plan.disabled ? "cursor-not-allowed opacity-50" : "cursor-pointer",
                selected && !plan.disabled
                  ? "border border-[var(--color-accent)] ring-1 ring-[var(--color-accent)]"
                  : "border border-[var(--color-line)] hover:border-[var(--color-line-hover)]",
              )}
            >
              <div className="space-y-3.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="text-[15.5px] font-semibold text-[var(--color-fg)]">{plan.title}</span>
                    <span
                      className={cn(
                        "rounded-[var(--radius-xs)] px-1.5 py-0.5 text-[11px] font-medium",
                        selected && !plan.disabled
                          ? "bg-[var(--accent-soft)] text-[var(--color-accent-text)]"
                          : "bg-[var(--color-surface-hover)] text-[var(--color-fg-muted)]",
                      )}
                    >
                      {plan.badge}
                    </span>
                  </div>
                  <span className="font-mono text-xs text-[var(--color-fg-muted)]">{plan.size}</span>
                </div>
                <ul className="space-y-2 text-[13px] text-[var(--color-fg-muted)]">
                  {plan.points.map((point) => (
                    <li key={point} className="flex items-start gap-2">
                      <span className="text-[var(--color-accent)]" aria-hidden>•</span>
                      <span>{point}</span>
                    </li>
                  ))}
                </ul>
              </div>

              {/* 两侧卡片统一常驻等高底栏，切换方案时卡片高度与下方下载面板位置 0px 跳动 */}
              {plan.key === "full" ? (
                <div
                  className={cn(
                    "flex h-10 items-center justify-between border-t border-[var(--color-line)] pt-3 text-xs transition-opacity",
                    !selected && !plan.disabled && "opacity-70",
                  )}
                  onClick={(event) => event.stopPropagation()}
                >
                  <span className="text-[var(--color-fg-muted)]">听写底座</span>
                  {plan.disabled ? (
                    <span className="text-[var(--color-fg-faint)]">需 ≥ 6 GB 显存</span>
                  ) : (
                    <div className="inline-flex rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]">
                      {(["0.6b", "1.7b"] as const).map((tier) => {
                        const active = asrTier === tier;
                        return (
                          <button
                            key={tier}
                            type="button"
                            onClick={() => {
                              if (!selected) onLocalPlan("full");
                              onAsrTier(tier);
                            }}
                            className={cn(
                              "cursor-pointer rounded-[5px] border px-2.5 py-1 transition-colors",
                              active
                                ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)]"
                                : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
                            )}
                          >
                            {LOCAL_FULL_ASR_TIERS[tier].label}
                          </button>
                        );
                      })}
                    </div>
                  )}
                </div>
              ) : (
                <div className="flex h-10 items-center justify-between border-t border-[var(--color-line)] pt-3 text-xs text-[var(--color-fg-muted)]">
                  <span>运行方式</span>
                  <span>纯 CPU 本地运行</span>
                </div>
              )}
            </div>
          );
        })}
      </div>

      <PackDownloadPanel items={items} />

      {error && (
        <p role="alert" className="text-center text-xs text-[var(--color-err)]">
          {error}
        </p>
      )}
    </div>
  );
}

function HybridPlanSection({
  hybridLlmId,
  hybridKeys,
  error,
  onHybridLlmId,
  onHybridKeyChange,
}: {
  hybridLlmId: HybridLlmId;
  hybridKeys: Record<string, string>;
  error: string;
  onHybridLlmId: (id: HybridLlmId) => void;
  onHybridKeyChange: (llmId: HybridLlmId, value: string) => void;
}) {
  const profiles = useProviderStore((state) => state.profiles);
  const [linkError, setLinkError] = useState("");

  const currentOption = HYBRID_LLM_OPTIONS.find((item) => item.id === hybridLlmId) ?? HYBRID_LLM_OPTIONS[0];
  const currentProfile = findProviderForSpec(currentOption, profiles);
  const keyReady = Boolean(currentProfile && providerReady(currentProfile, currentOption.key.capability));
  const keyUrl = apiKeyUrlForBundle(currentOption, currentOption.key, currentProfile);

  return (
    <div className="space-y-5" aria-label="配置组合方案">
      <div className="space-y-1.5 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">配置组合方案</h1>
        <p className="flex min-h-[24px] items-center justify-center text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          本地免费语音识别搭配云端 AI 润色，兼顾零延迟与高准确率。
        </p>
      </div>

      <div role="radiogroup" aria-label="云端润色服务商" className="grid grid-cols-1 items-stretch gap-3 md:grid-cols-2">
        {HYBRID_LLM_OPTIONS.map((option) => {
          const selected = hybridLlmId === option.id;
          const configured = hybridLlmAlreadyConfigured(option, profiles);
          return (
            <button
              key={option.id}
              type="button"
              role="radio"
              aria-checked={selected}
              onClick={() => onHybridLlmId(option.id)}
              className={cn(
                "cursor-pointer space-y-1.5 rounded-[var(--radius-md)] bg-[var(--color-surface)] px-4 py-3 text-left transition-colors",
                "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                selected
                  ? "border border-[var(--color-accent)] ring-1 ring-[var(--color-accent)]"
                  : "border border-[var(--color-line)] hover:border-[var(--color-line-hover)]",
              )}
            >
              <div className="flex items-center justify-between gap-2">
                <span className="text-[14.5px] font-semibold text-[var(--color-fg)]">{option.name}</span>
                <span
                  className={cn(
                    "rounded-[var(--radius-xs)] px-1.5 py-0.5 text-[11px] font-medium",
                    configured
                      ? "bg-[color-mix(in_srgb,var(--color-ok)_12%,transparent)] text-[var(--color-ok)]"
                      : option.accent
                        ? "bg-[var(--accent-soft)] text-[var(--color-accent-text)]"
                        : "bg-[var(--color-surface-hover)] text-[var(--color-fg-muted)]",
                  )}
                >
                  {configured ? "已配置" : option.tag}
                </span>
              </div>
              <div className="truncate text-xs text-[var(--color-fg-muted)]">{option.line}</div>
            </button>
          );
        })}
      </div>

      <div className="space-y-1.5 border-t border-[var(--color-line)] pt-3.5">
        <div className="flex h-4 items-center gap-2 text-xs text-[var(--color-fg-muted)]">
          <label htmlFor={`ob-hybrid-key-${currentOption.id}`} className="font-medium text-[var(--color-fg)]">
            {currentOption.key.label}
          </label>
          {keyUrl && <ApiKeyLink url={keyUrl} label="获取密钥" onError={setLinkError} />}
        </div>
        <SecretInput
          id={`ob-hybrid-key-${currentOption.id}`}
          aria-label={`${currentOption.name} ${currentOption.key.label}`}
          draftValue={hybridKeys[currentOption.id] ?? ""}
          hasStoredValue={keyReady}
          onDraftChange={(value) => onHybridKeyChange(currentOption.id, value)}
          placeholder={`${currentOption.key.label}（${currentOption.key.placeholder}）`}
          autoComplete="off"
          spellCheck={false}
        />
      </div>

      <PackDownloadPanel
        items={LOCAL_LITE_PACKS}
        titleIdle="下载本地免费语音识别模型"
        titleDone="本地免费语音识别模型已就绪"
      />

      {(linkError || error) && (
        <p role="alert" className="text-center text-xs text-[var(--color-err)]">
          {error || linkError}
        </p>
      )}
    </div>
  );
}

function OnlinePlanSection({
  onlineId,
  onlineKeys,
  error,
  onOnlineId,
  onOnlineKeyChange,
}: {
  onlineId: OnlineBundleId;
  onlineKeys: Record<string, Record<string, string>>;
  error: string;
  onOnlineId: (id: OnlineBundleId) => void;
  onOnlineKeyChange: (bundleId: OnlineBundleId, field: string, value: string) => void;
}) {
  const profiles = useProviderStore((state) => state.profiles);
  const [linkError, setLinkError] = useState("");

  const currentBundle = ONLINE_BUNDLES.find((item) => item.id === onlineId) ?? ONLINE_BUNDLES[0];
  const currentProfile = findProviderForSpec(currentBundle, profiles);

  return (
    <div className="space-y-6" aria-label="选择在线服务商">
      <div className="space-y-1.5 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">选择在线服务商</h1>
        <p className="flex min-h-[24px] items-center justify-center text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          优先推荐同时提供「语音识别 + 大模型润色」的一站式平台。
        </p>
      </div>

      <div role="radiogroup" aria-label="在线服务商" className="grid grid-cols-1 items-stretch gap-3.5 md:grid-cols-2">
        {ONLINE_BUNDLES.map((bundle) => {
          const selected = onlineId === bundle.id;
          const configured = bundleAlreadyConfigured(bundle, profiles);
          return (
            <button
              key={bundle.id}
              type="button"
              role="radio"
              aria-checked={selected}
              onClick={() => onOnlineId(bundle.id)}
              className={cn(
                "cursor-pointer space-y-2 rounded-[var(--radius-md)] bg-[var(--color-surface)] p-4 text-left transition-colors",
                "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                selected
                  ? "border border-[var(--color-accent)] ring-1 ring-[var(--color-accent)]"
                  : "border border-[var(--color-line)] hover:border-[var(--color-line-hover)]",
              )}
            >
              <div className="flex items-center justify-between gap-2">
                <span className="text-[15px] font-semibold text-[var(--color-fg)]">{bundle.name}</span>
                <span
                  className={cn(
                    "rounded-[var(--radius-xs)] px-1.5 py-0.5 text-[11px] font-medium",
                    configured
                      ? "bg-[color-mix(in_srgb,var(--color-ok)_12%,transparent)] text-[var(--color-ok)]"
                      : bundle.accent
                        ? "bg-[var(--accent-soft)] text-[var(--color-accent-text)]"
                        : "bg-[var(--color-surface-hover)] text-[var(--color-fg-muted)]",
                  )}
                >
                  {configured ? "已配置" : bundle.tag}
                </span>
              </div>
              <div className="truncate text-[13px] text-[var(--color-fg-muted)]">{bundle.line}</div>
            </button>
          );
        })}
      </div>

      {/* 密钥输入区：已保存密钥直接显示点点点掩码，获取链接紧挨字段标签左侧，单/双密钥高度恒定 */}
      <div className="space-y-3 border-t border-[var(--color-line)] pt-4">
        <div className="flex h-5 items-center text-[13px] font-medium text-[var(--color-fg)]">
          填写 {currentBundle.name} 密钥
        </div>

        <div className={cn("grid min-h-[54px] gap-3", currentBundle.keys.length > 1 ? "grid-cols-1 md:grid-cols-2" : "grid-cols-1")}>
          {currentBundle.keys.map((spec) => {
            const keyReady = Boolean(currentProfile && providerReady(currentProfile, spec.capability));
            const url = apiKeyUrlForBundle(currentBundle, spec, currentProfile);
            return (
              <div key={spec.field} className="space-y-1.5">
                <div className="flex h-4 items-center gap-2 text-xs text-[var(--color-fg-muted)]">
                  <label htmlFor={`ob-key-${currentBundle.id}-${spec.field}`}>{spec.label}</label>
                  {url && (
                    <ApiKeyLink
                      url={url}
                      label={currentBundle.keys.length > 1 ? "获取" : "获取密钥"}
                      onError={setLinkError}
                    />
                  )}
                </div>
                <SecretInput
                  id={`ob-key-${currentBundle.id}-${spec.field}`}
                  aria-label={`${currentBundle.name} ${spec.label}`}
                  draftValue={onlineKeys[currentBundle.id]?.[spec.field] ?? ""}
                  hasStoredValue={keyReady}
                  onDraftChange={(value) => onOnlineKeyChange(currentBundle.id, spec.field, value)}
                  placeholder={`${spec.label}（${spec.placeholder}）`}
                  autoComplete="off"
                  spellCheck={false}
                />
              </div>
            );
          })}
        </div>
      </div>

      {(linkError || error) && (
        <p role="alert" className="text-center text-xs text-[var(--color-err)]">
          {error || linkError}
        </p>
      )}
    </div>
  );
}
