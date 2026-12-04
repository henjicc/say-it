import { useState } from "react";
import { ProviderIcon } from "@/components/ui/ProviderIcon";
import { SecretInput } from "@/components/ui/SecretInput";
import type { HardwareSummary } from "@/features/models/localModelNeeds";
import { useLocalModelProgress } from "@/features/models/localModels";
import { providerReady } from "@/features/models/providerModels";
import {
  apiKeyUrlForBundle,
  bundleAlreadyConfigured,
  findProviderForSpec,
  HYBRID_ASR_OPTIONS,
  HYBRID_LLM_OPTIONS,
  hybridAsrAlreadyConfigured,
  hybridLlmAlreadyConfigured,
  LOCAL_FULL_ASR_TIERS,
  LOCAL_LITE_PACKS,
  LOCAL_POLISH_PACK_INFO,
  localPlanPacks,
  localPolishDisallowed,
  localPolishFits,
  localPolishVramHint,
  ONLINE_BUNDLES,
  type HybridDirection,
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
  hybridDirection,
  hybridAsrId,
  hybridLlmId,
  onlineKeys,
  hybridAsrKeys,
  hybridLlmKeys,
  error,
  onSwitchToOnline,
  onOpenDirPicker,
  onLocalPlan,
  onAsrTier,
  onOnlineId,
  onHybridDirection,
  onHybridAsrId,
  onHybridLlmId,
  onOnlineKeyChange,
  onHybridAsrKeyChange,
  onHybridLlmKeyChange,
}: {
  mode: UsageMode;
  hardware: HardwareSummary | undefined;
  dataRoot: DataRootStatus | undefined;
  localPlan: LocalPlanKey;
  asrTier: LocalAsrTier;
  onlineId: OnlineBundleId;
  hybridDirection: HybridDirection;
  hybridAsrId: OnlineBundleId;
  hybridLlmId: HybridLlmId;
  onlineKeys: Record<string, Record<string, string>>;
  hybridAsrKeys: Record<string, string>;
  hybridLlmKeys: Record<string, string>;
  error: string;
  onSwitchToOnline: () => void;
  onOpenDirPicker: () => void;
  onLocalPlan: (plan: LocalPlanKey) => void;
  onAsrTier: (tier: LocalAsrTier) => void;
  onOnlineId: (id: OnlineBundleId) => void;
  onHybridDirection: (direction: HybridDirection) => void;
  onHybridAsrId: (id: OnlineBundleId) => void;
  onHybridLlmId: (id: HybridLlmId) => void;
  onOnlineKeyChange: (bundleId: OnlineBundleId, field: string, value: string) => void;
  onHybridAsrKeyChange: (asrId: OnlineBundleId, value: string) => void;
  onHybridLlmKeyChange: (llmId: HybridLlmId, value: string) => void;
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
        hardware={hardware}
        hybridDirection={hybridDirection}
        hybridAsrId={hybridAsrId}
        hybridLlmId={hybridLlmId}
        hybridAsrKeys={hybridAsrKeys}
        hybridLlmKeys={hybridLlmKeys}
        error={error}
        onHybridDirection={onHybridDirection}
        onHybridAsrId={onHybridAsrId}
        onHybridLlmId={onHybridLlmId}
        onHybridAsrKeyChange={onHybridAsrKeyChange}
        onHybridLlmKeyChange={onHybridLlmKeyChange}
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
      size: asrTier === "1.7b" ? "约 4.0 GB" : "约 3.2 GB",
      points: [
        "独家微调 SayIt-Polish 润色，去口误、补标点、不抢答",
        "搭配 Qwen3-ASR 本地听写，断网也能高准识别与分段",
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
  hardware,
  hybridDirection,
  hybridAsrId,
  hybridLlmId,
  hybridAsrKeys,
  hybridLlmKeys,
  error,
  onHybridDirection,
  onHybridAsrId,
  onHybridLlmId,
  onHybridAsrKeyChange,
  onHybridLlmKeyChange,
}: {
  hardware: HardwareSummary | undefined;
  hybridDirection: HybridDirection;
  hybridAsrId: OnlineBundleId;
  hybridLlmId: HybridLlmId;
  hybridAsrKeys: Record<string, string>;
  hybridLlmKeys: Record<string, string>;
  error: string;
  onHybridDirection: (direction: HybridDirection) => void;
  onHybridAsrId: (id: OnlineBundleId) => void;
  onHybridLlmId: (id: HybridLlmId) => void;
  onHybridAsrKeyChange: (asrId: OnlineBundleId, value: string) => void;
  onHybridLlmKeyChange: (llmId: HybridLlmId, value: string) => void;
}) {
  const profiles = useProviderStore((state) => state.profiles);
  const [linkError, setLinkError] = useState("");
  const localPolishBlocked = localPolishDisallowed(hardware);

  const isOnlineAsr = hybridDirection === "onlineAsrLocalPolish";
  const currentAsr = HYBRID_ASR_OPTIONS.find((item) => item.id === hybridAsrId) ?? HYBRID_ASR_OPTIONS[0];
  const currentLlm = HYBRID_LLM_OPTIONS.find((item) => item.id === hybridLlmId) ?? HYBRID_LLM_OPTIONS[0];
  const activeOption = isOnlineAsr ? currentAsr : currentLlm;
  const activeProfile = findProviderForSpec(activeOption, profiles);
  const keyReady = Boolean(activeProfile && providerReady(activeProfile, activeOption.key.capability));
  const keyUrl = apiKeyUrlForBundle(activeOption, activeOption.key, activeProfile);
  const draftKey = isOnlineAsr
    ? (hybridAsrKeys[currentAsr.id] ?? "")
    : (hybridLlmKeys[currentLlm.id] ?? "");

  return (
    <div className="space-y-4" aria-label="配置自由组合">
      <div className="space-y-1.5 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">配置自由组合</h1>
        <p className="flex min-h-[24px] items-center justify-center text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          推荐在线识别配本地润色，也可自由改为本地识别配在线润色。
        </p>
      </div>

      {/* 双向搭配分段切换：两个方向下的卡片、密钥槽与下载区保持严格对称等高，切换 0px 跳动 */}
      <div className="flex justify-center">
        <div
          role="radiogroup"
          aria-label="组合搭配方式"
          className="inline-flex h-[var(--control-h)] items-center gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px] text-xs"
        >
          <button
            type="button"
            role="radio"
            aria-checked={isOnlineAsr}
            disabled={localPolishBlocked}
            title={localPolishBlocked ? localPolishVramHint(hardware) : undefined}
            onClick={() => onHybridDirection("onlineAsrLocalPolish")}
            className={cn(
              "h-full rounded-[5px] border px-3 transition-colors",
              localPolishBlocked ? "cursor-not-allowed opacity-45" : "cursor-pointer",
              isOnlineAsr
                ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)]"
                : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
            )}
          >
            在线识别 + 本地润色
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={!isOnlineAsr}
            onClick={() => onHybridDirection("localAsrOnlinePolish")}
            className={cn(
              "h-full cursor-pointer rounded-[5px] border px-3 transition-colors",
              !isOnlineAsr
                ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)]"
                : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
            )}
          >
            本地识别 + 在线润色
          </button>
        </div>
      </div>

      <div
        role="radiogroup"
        aria-label={isOnlineAsr ? "在线语音识别服务商" : "云端润色服务商"}
        className="grid grid-cols-1 items-stretch gap-3 md:grid-cols-2"
      >
        {(isOnlineAsr ? HYBRID_ASR_OPTIONS : HYBRID_LLM_OPTIONS).map((option) => {
          const selected = isOnlineAsr ? hybridAsrId === option.id : hybridLlmId === option.id;
          const configured = isOnlineAsr
            ? hybridAsrAlreadyConfigured(option as (typeof HYBRID_ASR_OPTIONS)[number], profiles)
            : hybridLlmAlreadyConfigured(option as (typeof HYBRID_LLM_OPTIONS)[number], profiles);
          return (
            <button
              key={option.id}
              type="button"
              role="radio"
              aria-checked={selected}
              onClick={() => {
                if (isOnlineAsr) onHybridAsrId(option.id as OnlineBundleId);
                else onHybridLlmId(option.id as HybridLlmId);
              }}
              className={cn(
                "cursor-pointer space-y-1 rounded-[var(--radius-md)] bg-[var(--color-surface)] px-4 py-2.5 text-left transition-colors",
                "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                selected
                  ? "border border-[var(--color-accent)] ring-1 ring-[var(--color-accent)]"
                  : "border border-[var(--color-line)] hover:border-[var(--color-line-hover)]",
              )}
            >
              <div className="flex items-center justify-between gap-2">
                <span className="flex min-w-0 items-center gap-2">
                  <ProviderIcon provider={option} className="h-[18px] w-[18px]" />
                  <span className="truncate text-[14.5px] font-semibold text-[var(--color-fg)]">{option.name}</span>
                </span>
                <span
                  className={cn(
                    "shrink-0 rounded-[var(--radius-xs)] px-1.5 py-0.5 text-[11px] font-medium",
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

      <div className="space-y-1.5 border-t border-[var(--color-line)] pt-3">
        <div className="flex h-4 items-center gap-2 text-xs text-[var(--color-fg-muted)]">
          <ProviderIcon provider={activeOption} className="h-3.5 w-3.5" />
          <label htmlFor={`ob-hybrid-key-${hybridDirection}-${activeOption.id}`} className="font-medium text-[var(--color-fg)]">
            {activeOption.key.label}
          </label>
          {keyUrl && <ApiKeyLink url={keyUrl} label="获取密钥" onError={setLinkError} />}
        </div>
        <SecretInput
          id={`ob-hybrid-key-${hybridDirection}-${activeOption.id}`}
          aria-label={`${activeOption.name} ${activeOption.key.label}`}
          draftValue={draftKey}
          hasStoredValue={keyReady}
          onDraftChange={(value) => {
            if (isOnlineAsr) onHybridAsrKeyChange(currentAsr.id, value);
            else onHybridLlmKeyChange(currentLlm.id, value);
          }}
          placeholder={`${activeOption.key.label}（${activeOption.key.placeholder}）`}
          autoComplete="off"
          spellCheck={false}
        />
      </div>

      <PackDownloadPanel
        items={isOnlineAsr ? [LOCAL_POLISH_PACK_INFO] : LOCAL_LITE_PACKS}
        titleIdle={isOnlineAsr ? "下载独家本地润色模型" : "下载本地免费语音识别模型"}
        titleDone={isOnlineAsr ? "独家本地润色模型已就绪" : "本地免费语音识别模型已就绪"}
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
                <span className="flex min-w-0 items-center gap-2">
                  <ProviderIcon provider={bundle} className="h-5 w-5" />
                  <span className="truncate text-[15px] font-semibold text-[var(--color-fg)]">{bundle.name}</span>
                </span>
                <span
                  className={cn(
                    "shrink-0 rounded-[var(--radius-xs)] px-1.5 py-0.5 text-[11px] font-medium",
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
        <div className="flex h-5 items-center gap-2 text-[13px] font-medium text-[var(--color-fg)]">
          <ProviderIcon provider={currentBundle} className="h-4 w-4" />
          <span>填写 {currentBundle.name} 密钥</span>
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
