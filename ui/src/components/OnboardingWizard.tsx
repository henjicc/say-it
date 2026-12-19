import { useEffect, useState } from "react";
import { AssistantStep, defaultAskShortcut } from "@/components/onboarding/AssistantStep";
import { DataDirModal } from "@/components/onboarding/DataDirModal";
import { ModeStep } from "@/components/onboarding/ModeStep";
import { PermissionStep } from "@/components/onboarding/PermissionStep";
import { PlanStep } from "@/components/onboarding/PlanStep";
import { PreferencesStep } from "@/components/onboarding/PreferencesStep";
import { TriggerStep } from "@/components/onboarding/TriggerStep";
import { WelcomeStep } from "@/components/onboarding/WelcomeStep";
import "@/components/onboarding/Onboarding.css";
import { Button } from "@/components/ui/Button";
import { Tooltip } from "@/components/ui/Tooltip";
import type { ShortcutCombo } from "@/features/dictation/hotkeys";
import { shortcutBindingsQuery, type ShortcutBindingItem } from "@/features/hotkeys/catalog";
import { useHardware } from "@/features/models/localModelNeeds";
import { useLocalModelProgress } from "@/features/models/localModels";
import { acpSnapshotOf, providerReady } from "@/features/models/providerModels";
import { useSetupPermissions } from "@/features/onboarding/permissions";
import {
  applyAssistantAgentSetup,
  applyAssistantCloudSetup,
  applyHybridLocalAsrPlan,
  applyHybridOnlineAsrPlan,
  applyLocalPlan,
  applyOnlineBundle,
  ASSISTANT_AGENT_OPTIONS,
  ASSISTANT_CLOUD_OPTIONS,
  assistantCloudAlreadyConfigured,
  bundleAlreadyConfigured,
  findAcpProfileForPreset,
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
  resolveAssistantAgentState,
  type AssistantAgentPresetId,
  type AssistantCloudId,
  type AssistantModelSource,
  type HybridDirection,
  type HybridLlmId,
  type LocalAsrTier,
  type LocalPlanKey,
  type OnlineBundleId,
  type UsageMode,
} from "@/features/onboarding/setup";
import { setQueryData, useCachedQuery, useQueryData } from "@/hooks/useCachedQuery";
import { useT } from "@/i18n";
import { copyText } from "@/lib/clipboard";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { CMD, cmd, type DataRootStatus } from "@/lib/tauri";
import { notify, notifyError } from "@/store/useToastStore";
import { useCustomizationStore } from "@/store/useCustomizationStore";
import { useDictationStore } from "@/store/useDictationStore";
import { POLISH_SCENE_GROUPS, useDictPrefs, type PolishLevel } from "@/store/useDictPrefs";
import { useProviderStore, type AcpPresetStatus } from "@/store/useProviderStore";
import { dataRootQuery } from "@/views/SettingsStartupPanel";

const STEP_KEYS = [
  "onboarding.step.welcome",
  "onboarding.step.prepare",
  "onboarding.step.mode",
  "onboarding.step.plan",
  "onboarding.step.preferences",
  "onboarding.step.shortcut",
  "onboarding.step.assistant",
] as const;
const STEP_TRANSITION_MS = 380;

interface StepTransition {
  from: number;
  to: number;
  dir: -1 | 1;
  seq: number;
}

/**
 * 覆盖主窗口的一体式 7 步用户引导。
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
  const t = useT();
  const [step, setStep] = useState(0);
  const [stepTransition, setStepTransition] = useState<StepTransition | null>(null);
  const hardware = useHardware();
  const { data: dataRoot } = useCachedQuery(dataRootQuery);
  const shortcutBindings = useQueryData<ShortcutBindingItem[]>(shortcutBindingsQuery);
  const dictationKeyCode = useDictationStore((state) => state.shortcut.keyCode);
  const permissions = useSetupPermissions(open);
  const [micBlocked, setMicBlocked] = useState(false);
  const [pendingCapsLock, setPendingCapsLock] = useState(false);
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

  const [acpPresets, setAcpPresets] = useState<AcpPresetStatus[]>([]);
  const [assistantSource, setAssistantSource] = useState<AssistantModelSource>("agent");
  const [assistantAgentId, setAssistantAgentId] = useState<AssistantAgentPresetId>("antigravity");
  const [assistantCloudId, setAssistantCloudId] = useState<AssistantCloudId>("bailian");
  const [assistantCloudKeys, setAssistantCloudKeys] = useState<Record<string, string>>({});
  const [assistantShortcut, setAssistantShortcut] = useState<ShortcutCombo>(() => defaultAskShortcut());
  const [assistantBusyAction, setAssistantBusyAction] = useState<"login" | "probe" | null>(null);

  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");

  const profiles = useProviderStore((state) => state.profiles);
  const loadProviders = useProviderStore((state) => state.load);
  const detectAcpPresets = useProviderStore((state) => state.detectAcpPresets);
  const probeAcpProvider = useProviderStore((state) => state.probeAcpProvider);
  const launchAcpLogin = useProviderStore((state) => state.launchAcpLogin);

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
    let alive = true;
    setStep(0);
    setStepTransition(null);
    setError("");
    setSaving(false);
    setMicBlocked(false);
    setPendingCapsLock(false);
    setDirModalOpen(false);
    setAssistantCloudKeys({});
    setAssistantBusyAction(null);
    setAssistantShortcut(defaultAskShortcut());
    void loadProviders();
    if (typeof detectAcpPresets === "function") {
      void detectAcpPresets()
        .then((list) => {
          if (alive && Array.isArray(list)) setAcpPresets(list);
        })
        .catch(() => { /* 探测失败保持空列表，不影响引导流程 */ });
    }
    return () => { alive = false; };
  }, [detectAcpPresets, loadProviders, open]);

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

  const activeAssistantAgent = ASSISTANT_AGENT_OPTIONS.find((item) => item.id === assistantAgentId)
    ?? ASSISTANT_AGENT_OPTIONS[0];
  const activeAssistantAgentState = resolveAssistantAgentState(assistantAgentId, acpPresets, profiles);
  const activeAssistantCloud = ASSISTANT_CLOUD_OPTIONS.find((item) => item.id === assistantCloudId)
    ?? ASSISTANT_CLOUD_OPTIONS[0];
  const assistantCloudReady = assistantCloudAlreadyConfigured(activeAssistantCloud, profiles)
    || Boolean((assistantCloudKeys[activeAssistantCloud.id] ?? "").trim());
  const assistantModelReady = assistantSource === "agent"
    ? activeAssistantAgentState.status === "ready" || activeAssistantAgentState.status === "detected"
    : assistantCloudReady;

  let canNext = !saving;
  let footerHint = "";
  let nextLabel = t("onboarding.wizard.next");

  if (step === 1) {
    if (micBlocked || permissions.microphoneDenied) {
      canNext = false;
      footerHint = t("onboarding.wizard.hint.grantMic");
    } else if (permissions.needed && (!permissions.loaded || !permissions.textInputReady)) {
      canNext = false;
      footerHint = t("onboarding.wizard.hint.grantAccessibility");
    }
  } else if (step === 3) {
    if (mode === "local") {
      canNext = !saving && packProgress.ready;
      footerHint = packProgress.downloading
        ? t("onboarding.wizard.hint.waitDownload")
        : packProgress.installError
          ? t("onboarding.wizard.hint.retryDownload")
          : packProgress.hasPartial
            ? t("onboarding.wizard.hint.resumeDownload")
            : t("onboarding.wizard.hint.startDownload");
    } else if (mode === "hybrid") {
      const activeName = hybridOnlineAsr ? currentHybridAsr.name : currentHybridLlm.name;
      canNext = !saving && hybridKeyReady && packProgress.ready;
      footerHint = !hybridKeyReady
        ? t("onboarding.wizard.hint.enterApiKey", { name: activeName })
        : packProgress.downloading
          ? t("onboarding.wizard.hint.waitLocalDownload")
          : packProgress.installError
            ? t("onboarding.wizard.hint.retryDownload")
            : packProgress.hasPartial
              ? t("onboarding.wizard.hint.resumeLocalDownload")
              : hybridOnlineAsr
                ? t("onboarding.wizard.hint.downloadLocalPolish")
                : t("onboarding.wizard.hint.downloadLocalAsr");
    } else {
      canNext = !saving && onlineKeysReady;
      footerHint = t("onboarding.wizard.hint.enterKeys");
    }
  } else if (step === 5) {
    if (permissions.needed && (pendingCapsLock || dictationKeyCode === "CapsLock") && !permissions.inputMonitoringReady) {
      canNext = false;
      footerHint = t("onboarding.wizard.hint.grantInputMonitoring");
    }
  } else if (step === 6) {
    canNext = !saving && assistantBusyAction === null && assistantModelReady;
    nextLabel = saving ? t("onboarding.wizard.saving") : t("onboarding.assistant.finishEnable");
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

  const finishOnboarding = async () => {
    // 必须落盘后再关闭，避免重启后又弹出引导。
    await cmd(CMD.completeOnboarding);
    setAssistantCloudKeys({});
    onComplete?.();
    onClose();
  };

  const prepareAssistantStepDefaults = () => {
    const latestProfiles = useProviderStore.getState().profiles;
    const readyAgent = ASSISTANT_AGENT_OPTIONS.find(
      (item) => resolveAssistantAgentState(item.id, acpPresets, latestProfiles).status === "ready",
    );
    const detectedAgent = ASSISTANT_AGENT_OPTIONS.find(
      (item) => resolveAssistantAgentState(item.id, acpPresets, latestProfiles).status === "detected",
    );
    const configuredCloud = ASSISTANT_CLOUD_OPTIONS.find((item) =>
      assistantCloudAlreadyConfigured(item, latestProfiles),
    );
    if (readyAgent) {
      setAssistantSource("agent");
      setAssistantAgentId(readyAgent.id);
    } else if (detectedAgent) {
      setAssistantSource("agent");
      setAssistantAgentId(detectedAgent.id);
    } else if (configuredCloud) {
      setAssistantSource("cloud");
      setAssistantCloudId(configuredCloud.id);
    } else {
      setAssistantSource("agent");
      setAssistantAgentId("antigravity");
    }
    const existingAsk = shortcutBindings?.find(
      (entry) => entry.target.kind === "assistant" && entry.target.action === "ask" && entry.keyCode,
    );
    setAssistantShortcut(
      existingAsk
        ? {
            keyCode: existingAsk.keyCode,
            ctrl: existingAsk.ctrl,
            shift: existingAsk.shift,
            alt: existingAsk.alt,
            meta: existingAsk.meta,
            capsLock: Boolean(existingAsk.capsLock),
          }
        : defaultAskShortcut(),
    );
  };

  const handleLaunchAgentLogin = async () => {
    setError("");
    setAssistantBusyAction("login");
    try {
      const store = useProviderStore.getState();
      let profile = findAcpProfileForPreset(assistantAgentId, store.profiles);
      if (!profile) {
        profile = await store.addAcpProvider({
          preset: assistantAgentId,
          displayName: activeAssistantAgent.name,
          keepLoaded: true,
        });
      }
      await launchAcpLogin(profile.id);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setAssistantBusyAction(null);
    }
  };

  const handleRecheckAgent = async () => {
    setError("");
    setAssistantBusyAction("probe");
    try {
      const list = typeof detectAcpPresets === "function" ? await detectAcpPresets() : [];
      if (Array.isArray(list)) setAcpPresets(list);
      const profile = findAcpProfileForPreset(assistantAgentId, useProviderStore.getState().profiles);
      if (profile && typeof probeAcpProvider === "function") {
        const updated = await probeAcpProvider(profile.id);
        const snap = acpSnapshotOf(updated);
        if (!snap?.ready && !snap?.authRequired && snap?.lastError) {
          setError(snap.lastError);
        }
      }
    } catch (reason) {
      setError(String(reason));
    } finally {
      setAssistantBusyAction(null);
    }
  };

  const handleSkipLocalDownload = async () => {
    setError("");
    setSaving(true);
    try {
      await applyLocalPlan(localPlan, asrTier);
      setScreenContextEnabled(polishIsLocal);
      setRedactionEnabled(true);
      setPolishLevel("medium");
      setBackground(useCustomizationStore.getState().prefs.contextTemplate ?? "");
      goToStep(4);
    } catch (reason) {
      setError(t("onboarding.wizard.error.savePlan", { reason: String(reason) }));
    } finally {
      setSaving(false);
    }
  };

  const handleSkipAssistant = async () => {
    setError("");
    setSaving(true);
    try {
      await finishOnboarding();
    } catch (reason) {
      setError(t("onboarding.wizard.error.saveStatus", { reason: String(reason) }));
    } finally {
      setSaving(false);
    }
  };

  const handleNext = async () => {
    setError("");
    if (step === 3) {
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
        // 提交成功后立即清空内存中的明文 API Key，避免在向导后续步骤滞留。
        setOnlineKeys({});
        setHybridAsrKeys({});
        setHybridLlmKeys({});
        // 本地润色默认开启看屏识词，在线润色默认关闭并交由用户在第 5 步显式确认。
        setScreenContextEnabled(polishIsLocal);
        setRedactionEnabled(true);
        setPolishLevel("medium");
        setBackground(useCustomizationStore.getState().prefs.contextTemplate ?? "");
        goToStep(4);
      } catch (reason) {
        setError(t("onboarding.wizard.error.savePlan", { reason: String(reason) }));
      } finally {
        setSaving(false);
      }
      return;
    }
    if (step === 4) {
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
        goToStep(5);
      } catch (reason) {
        setError(t("onboarding.wizard.error.savePrefs", { reason: String(reason) }));
      } finally {
        setSaving(false);
      }
      return;
    }
    if (step === 5) {
      prepareAssistantStepDefaults();
      goToStep(6);
      return;
    }
    if (step === 6) {
      setSaving(true);
      try {
        if (assistantSource === "agent") {
          const result = await applyAssistantAgentSetup(
            assistantAgentId,
            activeAssistantAgent.name,
            assistantShortcut,
          );
          if (result.ok === false) {
            if (result.reason === "error") setError(result.message);
            return;
          }
        } else {
          await applyAssistantCloudSetup(
            activeAssistantCloud,
            assistantCloudKeys[activeAssistantCloud.id] ?? "",
            assistantShortcut,
          );
        }
        await finishOnboarding();
      } catch (reason) {
        setError(t("onboarding.assistant.saveFailed", { reason: String(reason) }));
      } finally {
        setSaving(false);
      }
      return;
    }
    goToStep(Math.min(STEP_KEYS.length - 1, step + 1));
  };

  const handleBack = () => {
    setError("");
    goToStep(Math.max(0, step - 1));
  };

  const renderStepContent = (targetStep: number) => {
    if (targetStep === 0) {
      return <WelcomeStep />;
    }
    if (targetStep === 1) {
      return (
        <PermissionStep
          dataRoot={dataRoot}
          permissions={permissions}
          onOpenDirPicker={() => setDirModalOpen(true)}
          onMicBlockedChange={setMicBlocked}
        />
      );
    }
    if (targetStep === 2) {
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
    if (targetStep === 3) {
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
    if (targetStep === 4) {
      return (
        <PreferencesStep
          hasSmartPolish={hasSmartPolish}
          polishIsLocal={polishIsLocal}
          screenContextEnabled={screenContextEnabled}
          redactionEnabled={redactionEnabled}
          polishLevel={polishLevel}
          background={background}
          permissions={permissions}
          error={error}
          onScreenContextChange={setScreenContextEnabled}
          onRedactionChange={setRedactionEnabled}
          onPolishLevelChange={setPolishLevel}
          onBackgroundChange={setBackground}
        />
      );
    }
    if (targetStep === 5) {
      return (
        <TriggerStep
          permissions={permissions}
          pendingCapsLock={pendingCapsLock}
          onPendingCapsLockChange={setPendingCapsLock}
          error={error}
        />
      );
    }
    return (
      <AssistantStep
        source={assistantSource}
        agentId={assistantAgentId}
        cloudId={assistantCloudId}
        cloudKeys={assistantCloudKeys}
        shortcut={assistantShortcut}
        acpPresets={acpPresets}
        permissions={permissions}
        busyAction={assistantBusyAction}
        error={error}
        onSourceChange={(next) => {
          setError("");
          setAssistantSource(next);
        }}
        onAgentChange={(id) => {
          setError("");
          setAssistantAgentId(id);
        }}
        onCloudChange={(id) => {
          setError("");
          setAssistantCloudId(id);
        }}
        onCloudKeyChange={(id, value) => {
          setError("");
          setAssistantCloudKeys((prev) => ({ ...prev, [id]: value }));
        }}
        onShortcutChange={(combo) => {
          setError("");
          setAssistantShortcut(combo);
        }}
        onLaunchAgentLogin={() => void handleLaunchAgentLogin()}
        onRecheckAgent={() => void handleRecheckAgent()}
      />
    );
  };

  const visibleSteps = stepTransition && stepTransition.from !== step
    ? [stepTransition.from, step]
    : [step];

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={t("onboarding.wizard.dialogLabel")}
      className={cn(
        "ob-shell fixed inset-x-0 bottom-0 z-[var(--z-modal)] flex flex-col overflow-hidden",
        isMacOS ? "top-0" : "top-[var(--titlebar-h)]",
      )}
    >
      {/* 极简顶栏：macOS 无论简易/专业模式统一覆盖至顶部避让红绿灯并支持拖窗，消除双顶栏；Windows 仅非首次启动提供关闭入口 */}
      {(isMacOS || !required) && (
        <header
          data-tauri-drag-region={isMacOS ? "" : undefined}
          className={cn(
            "flex flex-none items-center justify-end gap-4 select-none",
            isMacOS ? "h-10 pr-5 pl-[86px]" : "h-9 px-6",
          )}
        >
          <div className="no-drag flex items-center justify-end gap-2">
            {!required && (
              <Button variant="text" size="sm" onClick={onClose}>
                {t("onboarding.wizard.close")}
              </Button>
            )}
          </div>
        </header>
      )}

      {/* 固定高度居中舞台：底栏按钮与步骤点位置全程不变，各页在舞台内保持均衡垂直留白 */}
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
                    "ob-step-pane px-1 pt-2 pb-2",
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
            <div className="flex items-center justify-start gap-1">
              {step > 0 && (
                <Button variant="text" onClick={handleBack} disabled={saving}>
                  {t("onboarding.wizard.back")}
                </Button>
              )}
              <Tooltip content={t("onboarding.wizard.copyDiagnosticsTip")}>
                <Button
                  variant="text"
                  size="sm"
                  className="text-[var(--color-fg-faint)] hover:text-[var(--color-fg-muted)]"
                  onClick={() => {
                    void cmd<string>(CMD.getDiagnosticSummary)
                      .then((summary) => copyText(summary))
                      .then(() => notify(t("onboarding.wizard.diagnosticsCopied")))
                      .catch(notifyError);
                  }}
                >
                  {t("onboarding.wizard.copyDiagnostics")}
                </Button>
              </Tooltip>
            </div>

            <nav aria-label={t("onboarding.wizard.stepsLabel")} className="flex items-center justify-center gap-2">
              {STEP_KEYS.map((stepKey, index) => {
                const label = t(stepKey);
                const active = index === step;
                const passed = index < step;
                return (
                  <button
                    key={stepKey}
                    type="button"
                    title={label}
                    aria-label={t("onboarding.wizard.stepAria", { num: index + 1, label })}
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

            <div className="flex items-center justify-end gap-2.5">
              {step === 6 ? (
                <Button
                  variant="text"
                  disabled={saving || assistantBusyAction !== null}
                  onClick={() => void handleSkipAssistant()}
                  className="shrink-0"
                >
                  {t("onboarding.assistant.skip")}
                </Button>
              ) : step === 3 && mode === "local" && !packProgress.ready ? (
                <Button
                  variant="text"
                  disabled={saving || packProgress.downloading}
                  onClick={() => void handleSkipLocalDownload()}
                  className="shrink-0"
                >
                  {t("onboarding.wizard.skipDownload")}
                </Button>
              ) : (
                !canNext && footerHint && (
                  <span className="truncate text-xs text-[var(--color-fg-faint)]">{footerHint}</span>
                )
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
