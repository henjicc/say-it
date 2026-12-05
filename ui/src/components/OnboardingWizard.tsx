import { useEffect, useState } from "react";
import { DataDirModal } from "@/components/onboarding/DataDirModal";
import { ModeStep } from "@/components/onboarding/ModeStep";
import { PermissionStep } from "@/components/onboarding/PermissionStep";
import { PlanStep } from "@/components/onboarding/PlanStep";
import { PreferencesStep } from "@/components/onboarding/PreferencesStep";
import { TriggerStep } from "@/components/onboarding/TriggerStep";
import "@/components/onboarding/Onboarding.css";
import { AppMark } from "@/components/shell/AppMark";
import { Button } from "@/components/ui/Button";
import { useHardware } from "@/features/models/localModelNeeds";
import { useLocalModelProgress } from "@/features/models/localModels";
import { providerReady } from "@/features/models/providerModels";
import {
  applyHybridLocalAsrPlan,
  applyHybridOnlineAsrPlan,
  applyLocalPlan,
  applyOnlineBundle,
  bundleAlreadyConfigured,
  findProviderForSpec,
  HYBRID_ASR_OPTIONS,
  HYBRID_LLM_OPTIONS,
  hybridAsrAlreadyConfigured,
  hybridLlmAlreadyConfigured,
  LOCAL_LITE_PACKS,
  LOCAL_POLISH_PACK_INFO,
  localPlanPacks,
  localPolishDisallowed,
  localPolishFits,
  ONLINE_BUNDLES,
  type HybridDirection,
  type HybridLlmId,
  type LocalAsrTier,
  type LocalPlanKey,
  type OnlineBundleId,
  type UsageMode,
} from "@/features/onboarding/setup";
import { setQueryData, useCachedQuery } from "@/hooks/useCachedQuery";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { CMD, cmd, type DataRootStatus } from "@/lib/tauri";
import { useCustomizationStore } from "@/store/useCustomizationStore";
import { POLISH_SCENE_GROUPS, useDictPrefs, type PolishLevel } from "@/store/useDictPrefs";
import { useProviderStore } from "@/store/useProviderStore";
import { useUiStore } from "@/store/useUiStore";
import { dataRootQuery } from "@/views/SettingsStartupPanel";

const STEPS = ["准备", "模式", "方案", "偏好", "快捷键"] as const;
const STEP_TRANSITION_MS = 380;

interface StepTransition {
  from: number;
  to: number;
  dir: -1 | 1;
  seq: number;
}

/**
 * 覆盖主窗口的一体式 4 步用户引导。
 * 首次启动（`required`）时走完才可进入主界面；从设置页重新运行时可随时按 Esc 或点「关闭」退出。
 */
export function OnboardingWizard({
  open,
  required,
  onClose,
  onComplete,
}: {
  open: boolean;
  required: boolean;
  onClose: () => void;
  onComplete?: () => void;
}) {
  const [step, setStep] = useState(0);
  const [stepTransition, setStepTransition] = useState<StepTransition | null>(null);
  const hardware = useHardware();
  const layoutMode = useUiStore((state) => state.layoutMode);
  const { data: dataRoot } = useCachedQuery(dataRootQuery);
  const [dirModalOpen, setDirModalOpen] = useState(false);

  const [pickedMode, setPickedMode] = useState<UsageMode>();
  const mode: UsageMode = pickedMode ?? (localPolishFits(hardware) ? "local" : "online");

  const [pickedLocalPlan, setPickedLocalPlan] = useState<LocalPlanKey>();
  const localPlan: LocalPlanKey = localPolishDisallowed(hardware)
    ? "lite"
    : (pickedLocalPlan ?? (localPolishFits(hardware) ? "full" : "lite"));
  const [asrTier, setAsrTier] = useState<LocalAsrTier>("0.6b");

  const [onlineId, setOnlineId] = useState<OnlineBundleId>("bailian");
  const [pickedHybridDirection, setPickedHybridDirection] = useState<HybridDirection>();
  const hybridDirection: HybridDirection = localPolishDisallowed(hardware)
    ? "localAsrOnlinePolish"
    : (pickedHybridDirection ?? (localPolishFits(hardware) ? "onlineAsrLocalPolish" : "localAsrOnlinePolish"));
  const [hybridAsrId, setHybridAsrId] = useState<OnlineBundleId>("bailian");
  const [hybridLlmId, setHybridLlmId] = useState<HybridLlmId>("deepseek");
  const [onlineKeys, setOnlineKeys] = useState<Record<string, Record<string, string>>>({});
  const [hybridAsrKeys, setHybridAsrKeys] = useState<Record<string, string>>({});
  const [hybridLlmKeys, setHybridLlmKeys] = useState<Record<string, string>>({});

  const [screenContextEnabled, setScreenContextEnabled] = useState(true);
  const [redactionEnabled, setRedactionEnabled] = useState(true);
  const [polishLevel, setPolishLevel] = useState<PolishLevel>("medium");
  const [background, setBackground] = useState("");

  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");

  const profiles = useProviderStore((state) => state.profiles);
  const loadProviders = useProviderStore((state) => state.load);

  const activeLocalPackIds = (
    mode === "local"
      ? localPlanPacks(localPlan, asrTier)
      : mode === "hybrid"
        ? (hybridDirection === "onlineAsrLocalPolish" ? [LOCAL_POLISH_PACK_INFO] : LOCAL_LITE_PACKS)
        : []
  ).map((item) => item.id);
  const packProgress = useLocalModelProgress(activeLocalPackIds);

  useEffect(() => {
    if (!open) return;
    setStep(0);
    setStepTransition(null);
    setError("");
    setSaving(false);
    setDirModalOpen(false);
    void loadProviders();
  }, [loadProviders, open]);

  useEffect(() => {
    if (!stepTransition) return;
    const seq = stepTransition.seq;
    const timer = window.setTimeout(() => {
      setStepTransition((current) => (current?.seq === seq ? null : current));
    }, STEP_TRANSITION_MS + 60);
    return () => window.clearTimeout(timer);
  }, [stepTransition]);

  useEffect(() => {
    if (!open || required) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !dirModalOpen) onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [dirModalOpen, onClose, open, required]);

  if (!open) return null;

  const currentBundle = ONLINE_BUNDLES.find((item) => item.id === onlineId) ?? ONLINE_BUNDLES[0];
  const currentProfile = findProviderForSpec(currentBundle, profiles);
  const currentHybridAsr = HYBRID_ASR_OPTIONS.find((item) => item.id === hybridAsrId) ?? HYBRID_ASR_OPTIONS[0];
  const currentHybridLlm = HYBRID_LLM_OPTIONS.find((item) => item.id === hybridLlmId) ?? HYBRID_LLM_OPTIONS[0];

  const onlineKeysReady = (() => {
    if (bundleAlreadyConfigured(currentBundle, profiles)) return true;
    return currentBundle.keys.every((spec) => {
      const existing = Boolean(currentProfile && providerReady(currentProfile, spec.capability));
      const draft = Boolean((onlineKeys[currentBundle.id]?.[spec.field] ?? "").trim());
      return existing || draft;
    });
  })();

  const hybridOnlineAsr = hybridDirection === "onlineAsrLocalPolish";
  const hasSmartPolish = !(mode === "local" && localPlan === "lite");
  const polishIsLocal = (mode === "local" && localPlan === "full") || (mode === "hybrid" && hybridOnlineAsr);
  const hybridKeyReady = hybridOnlineAsr
    ? (hybridAsrAlreadyConfigured(currentHybridAsr, profiles) || Boolean((hybridAsrKeys[currentHybridAsr.id] ?? "").trim()))
    : (hybridLlmAlreadyConfigured(currentHybridLlm, profiles) || Boolean((hybridLlmKeys[currentHybridLlm.id] ?? "").trim()));

  let canNext = !saving;
  let footerHint = "";
  let nextLabel = "下一步 →";

  if (step === 2) {
    if (mode === "local") {
      canNext = !saving && packProgress.ready;
      footerHint = packProgress.downloading ? "下载完成后即可继续" : "先点击「开始下载」准备模型";
    } else if (mode === "hybrid") {
      const activeName = hybridOnlineAsr ? currentHybridAsr.name : currentHybridLlm.name;
      canNext = !saving && hybridKeyReady && packProgress.ready;
      footerHint = !hybridKeyReady
        ? `请填入 ${activeName} API Key`
        : packProgress.downloading
          ? "等待本地模型下载完成"
          : hybridOnlineAsr
            ? "请先下载本地智能润色模型"
            : "请先下载本地免费识别模型";
    } else {
      canNext = !saving && onlineKeysReady;
      footerHint = "填好密钥即可继续";
    }
  } else if (step === 4) {
    nextLabel = saving ? "正在保存…" : "开始使用";
  }

  const goToStep = (nextStep: number) => {
    if (nextStep === step) return;
    setStepTransition((current) => ({
      from: step,
      to: nextStep,
      dir: nextStep > step ? 1 : -1,
      seq: (current?.seq ?? 0) + 1,
    }));
    setStep(nextStep);
  };

  const handleNext = async () => {
    setError("");
    if (step === 2) {
      setSaving(true);
      try {
        if (mode === "local") {
          await applyLocalPlan(localPlan, asrTier);
        } else if (mode === "hybrid") {
          if (hybridOnlineAsr) {
            await applyHybridOnlineAsrPlan(currentHybridAsr, hybridAsrKeys[currentHybridAsr.id] ?? "");
          } else {
            await applyHybridLocalAsrPlan(currentHybridLlm, hybridLlmKeys[currentHybridLlm.id] ?? "");
          }
        } else {
          await applyOnlineBundle(currentBundle, onlineKeys[currentBundle.id] ?? {});
        }
        // 本地润色默认开启看屏识词，在线润色默认关闭并交由用户在第 4 步显式确认。
        setScreenContextEnabled(polishIsLocal);
        setRedactionEnabled(true);
        setPolishLevel("medium");
        setBackground(useCustomizationStore.getState().prefs.contextTemplate ?? "");
        goToStep(3);
      } catch (reason) {
        setError(`保存方案配置失败：${String(reason)}`);
      } finally {
        setSaving(false);
      }
      return;
    }
    if (step === 3) {
      setSaving(true);
      try {
        const allScenes = POLISH_SCENE_GROUPS.flatMap((group) => group.scenes);
        const existingLevels = useDictPrefs.getState().prefs.smartPolishLevels ?? {};
        await useDictPrefs.getState().patch({
          ...(hasSmartPolish
            ? {
                activeAppContextEnabled: screenContextEnabled,
                activeAppContextRedactionEnabled: redactionEnabled,
                smartPolishLevels: {
                  ...existingLevels,
                  ...Object.fromEntries(allScenes.map((scene) => [scene, polishLevel])),
                },
              }
            : {}),
        });
        const customStore = useCustomizationStore.getState();
        const trimmedBg = background.trim();
        if (customStore.hydrated && trimmedBg !== customStore.prefs.contextTemplate.trim()) {
          await customStore.patch({ contextTemplate: trimmedBg });
        }
        goToStep(4);
      } catch (reason) {
        setError(`保存偏好设置失败：${String(reason)}`);
      } finally {
        setSaving(false);
      }
      return;
    }
    if (step === 4) {
      setSaving(true);
      try {
        // 必须落盘后再关闭，避免重启后又弹出引导。
        await cmd(CMD.completeOnboarding);
        onComplete?.();
        onClose();
      } catch (reason) {
        setError(`保存引导状态失败：${String(reason)}`);
      } finally {
        setSaving(false);
      }
      return;
    }
    goToStep(Math.min(STEPS.length - 1, step + 1));
  };

  const handleBack = () => {
    setError("");
    goToStep(Math.max(0, step - 1));
  };

  const macPro = isMacOS && layoutMode === "pro";

  const renderStepContent = (targetStep: number) => {
    if (targetStep === 0) {
      return (
        <PermissionStep
          dataRoot={dataRoot}
          onOpenDirPicker={() => setDirModalOpen(true)}
        />
      );
    }
    if (targetStep === 1) {
      return (
        <ModeStep
          mode={mode}
          onMode={(nextMode) => {
            setError("");
            setPickedMode(nextMode);
          }}
          hardware={hardware}
        />
      );
    }
    if (targetStep === 2) {
      return (
        <PlanStep
          mode={mode}
          hardware={hardware}
          dataRoot={dataRoot}
          localPlan={localPlan}
          asrTier={asrTier}
          onlineId={onlineId}
          hybridDirection={hybridDirection}
          hybridAsrId={hybridAsrId}
          hybridLlmId={hybridLlmId}
          onlineKeys={onlineKeys}
          hybridAsrKeys={hybridAsrKeys}
          hybridLlmKeys={hybridLlmKeys}
          error={error}
          onSwitchToOnline={() => {
            setError("");
            setPickedMode("online");
          }}
          onOpenDirPicker={() => setDirModalOpen(true)}
          onLocalPlan={(plan) => {
            setError("");
            setPickedLocalPlan(plan);
          }}
          onAsrTier={setAsrTier}
          onOnlineId={(id) => {
            setError("");
            setOnlineId(id);
          }}
          onHybridDirection={(direction) => {
            setError("");
            setPickedHybridDirection(direction);
          }}
          onHybridAsrId={(id) => {
            setError("");
            setHybridAsrId(id);
          }}
          onHybridLlmId={(id) => {
            setError("");
            setHybridLlmId(id);
          }}
          onOnlineKeyChange={(bundleId, field, value) => {
            setError("");
            setOnlineKeys((prev) => ({
              ...prev,
              [bundleId]: { ...(prev[bundleId] ?? {}), [field]: value },
            }));
          }}
          onHybridAsrKeyChange={(asrId, value) => {
            setError("");
            setHybridAsrKeys((prev) => ({ ...prev, [asrId]: value }));
          }}
          onHybridLlmKeyChange={(llmId, value) => {
            setError("");
            setHybridLlmKeys((prev) => ({ ...prev, [llmId]: value }));
          }}
        />
      );
    }
    if (targetStep === 3) {
      return (
        <PreferencesStep
          hasSmartPolish={hasSmartPolish}
          polishIsLocal={polishIsLocal}
          screenContextEnabled={screenContextEnabled}
          redactionEnabled={redactionEnabled}
          polishLevel={polishLevel}
          background={background}
          error={error}
          onScreenContextChange={setScreenContextEnabled}
          onRedactionChange={setRedactionEnabled}
          onPolishLevelChange={setPolishLevel}
          onBackgroundChange={setBackground}
        />
      );
    }
    return <TriggerStep error={error} />;
  };

  const visibleSteps = stepTransition && stepTransition.from !== step
    ? [stepTransition.from, step]
    : [step];

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="首次使用设置"
      className={cn(
        "ob-shell fixed inset-x-0 bottom-0 z-[var(--z-modal)] flex flex-col overflow-hidden",
        macPro ? "top-0" : "top-[var(--titlebar-h)]",
      )}
    >
      {/* 极简顶栏：macOS 专业模式承载品牌拖动区；非首次启动提供关闭入口；其余简洁首次模式直接复用外层 Titlebar 避免双顶栏 */}
      {(macPro || !required) && (
        <header
          data-tauri-drag-region={macPro ? "" : undefined}
          className={cn(
            "flex flex-none items-center justify-between gap-4 px-6 select-none",
            macPro ? "h-12 pt-2 pl-[86px]" : "h-10",
          )}
        >
          <div data-tauri-drag-region={macPro ? "" : undefined} className="flex items-center gap-2.5">
            {macPro && (
              <>
                <AppMark />
                <span data-tauri-drag-region className="text-[14px] font-semibold tracking-tight text-[var(--color-fg)]">
                  说吧！
                </span>
              </>
            )}
          </div>

          <div className="no-drag flex items-center justify-end gap-2">
            {!required && (
              <Button variant="text" size="sm" onClick={onClose}>
                关闭
              </Button>
            )}
          </div>
        </header>
      )}

      {/* 固定高度居中舞台：各页内容严格顶部对齐、底栏按钮与步骤点位置全程不变 */}
      <div className="flex min-h-0 flex-1 flex-col items-center overflow-hidden px-6 pt-1 pb-6 sm:px-10">
        <div className="my-auto flex h-full max-h-[580px] w-full max-w-[760px] flex-col">
          <div className="relative min-h-0 flex-1 overflow-hidden">
            {visibleSteps.map((pageStep) => {
              const isActive = pageStep === step;
              const isEntering = isActive && stepTransition?.to === pageStep;
              const isExiting = !isActive && stepTransition?.from === pageStep;
              const transitionSeq = stepTransition?.seq;
              const motionClass = isEntering
                ? (stepTransition.dir === 1 ? "simple-view-enter-right" : "simple-view-enter-left")
                : isExiting
                  ? (stepTransition.dir === 1 ? "simple-view-exit-left" : "simple-view-exit-right")
                  : "";
              return (
                <div
                  key={pageStep}
                  aria-hidden={isExiting ? true : undefined}
                  onAnimationEnd={isEntering ? (event) => {
                    if (event.target !== event.currentTarget) return;
                    setStepTransition((current) => (current?.seq === transitionSeq ? null : current));
                  } : undefined}
                  className={cn(
                    "ob-step-pane px-1 pt-3 pb-2",
                    isEntering && `z-[2] ${motionClass}`,
                    isExiting && `pointer-events-none z-[1] ${motionClass}`,
                  )}
                >
                  {renderStepContent(pageStep)}
                </div>
              );
            })}
          </div>

          {/* 固定底栏：minmax(0,1fr) 保证左右列严格等宽，步骤进度点在任何文案与窗口宽度下绝对居中 */}
          <footer className="grid flex-none grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-4 pt-5">
            <div className="flex items-center justify-start">
              {step > 0 && (
                <Button variant="text" onClick={handleBack} disabled={saving}>
                  ← 上一步
                </Button>
              )}
            </div>

            <nav aria-label="设置步骤" className="flex items-center justify-center gap-2">
              {STEPS.map((label, index) => {
                const active = index === step;
                const passed = index < step;
                return (
                  <button
                    key={label}
                    type="button"
                    title={label}
                    aria-label={`第 ${index + 1} 步：${label}`}
                    aria-current={active ? "step" : undefined}
                    disabled={index > step}
                    onClick={() => {
                      if (index < step) {
                        setError("");
                        goToStep(index);
                      }
                    }}
                    className={cn(
                      "flex items-center py-1 transition-all",
                      index <= step ? "cursor-pointer" : "cursor-default",
                    )}
                  >
                    <span
                      className="h-1.5 rounded-full transition-all duration-300"
                      style={{
                        width: active ? "28px" : "8px",
                        backgroundColor: active || passed ? "var(--color-accent)" : "var(--color-line-strong)",
                        opacity: passed ? 0.45 : 1,
                      }}
                    />
                  </button>
                );
              })}
            </nav>

            <div className="flex items-center justify-end gap-3">
              {!canNext && footerHint && (
                <span className="truncate text-xs text-[var(--color-fg-faint)]">{footerHint}</span>
              )}
              <Button
                variant="primary"
                disabled={!canNext}
                onClick={() => void handleNext()}
                className="h-9 shrink-0 rounded-[7px] px-5 text-[13.5px]"
              >
                {nextLabel}
              </Button>
            </div>
          </footer>
        </div>
      </div>

      <DataDirModal
        open={dirModalOpen}
        status={dataRoot}
        onClose={() => setDirModalOpen(false)}
        onApplied={(next: DataRootStatus) => {
          setQueryData(dataRootQuery, next);
        }}
      />
    </div>
  );
}
