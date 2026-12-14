import { useEffect, useMemo, useRef, useState } from "react";
import { useI18n } from "@/i18n";
import { localizeProviderName } from "@/i18n/catalog";
import { ChevronDown, ChevronUp, Plus, Trash2, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Checkbox } from "@/components/ui/Checkbox";
import { Group, Reveal, Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Input, NumberInput, Select } from "@/components/ui/Input";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { Tooltip } from "@/components/ui/Tooltip";
import { InspectorBody, InspectorHeader } from "@/components/layout/MasterDetail";
import { useConfirm } from "@/components/ui/useConfirm";
import { RunningAppPicker } from "@/features/dictation/RunningAppPicker";
import { ShortcutRecorder } from "@/features/dictation/ShortcutRecorder";
import { isShortcutConflictError } from "@/features/hotkeys/conflictFeedback";
import {
  MAX_DICTATION_PROFILES,
  MAX_DICTATION_SHORTCUT_PROFILES,
  MAX_PROFILE_CONTEXT_NOTE_CHARS,
  shortcutLabel,
  updateDictationProfiles,
  type DictationProfile,
  type ProfilePolishLevel,
  type ProfileProcessingMode,
  type ShortcutTriggerMode,
} from "@/features/dictation/hotkeys";
import { DICTATION_FILE_ASR_MODEL_OPTIONS, REALTIME_ASR_MODEL_OPTIONS } from "@/features/asr/modelOptions";
import { useModelCatalogRevision } from "@/features/asr/modelRegistry";
import { ModelPicker, type ModelPickerOption } from "@/features/models/ModelPicker";
import {
  llmModelValue,
  llmPickerOptionsForMode,
  localPolishModelOptions,
  unavailableLlmLabel,
} from "@/features/models/llmModelOptions";
import {
  OnlineScreenNoticeModal,
  resolveOnlineLlm,
  type OnlineScreenNoticeRequest,
} from "@/features/models/OnlineScreenNoticeModal";
import { useOfferedAsrOptions } from "@/features/models/usage";
import { LOCAL_POLISH_TEMPLATES } from "@/features/onboarding/setup";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import {
  DEFAULT_SMART_PROCESSING_MIN_CHARS,
  MAX_SMART_PROCESSING_MIN_CHARS,
  displaySmartTemplateName,
  useDictPrefs,
} from "@/store/useDictPrefs";
import { useDictationStore } from "@/store/useDictationStore";
import { useExecutionModeStore } from "@/store/useExecutionModeStore";
import { useProviderStore } from "@/store/useProviderStore";

type TriOverride = "inherit" | "on" | "off";
type SmartTriggerMode = "inherit" | "always" | "minimum";
type PolishLevelChoice = "inherit" | ProfilePolishLevel;
type InjectMethodChoice = "inherit" | "paste" | "type";
type SectionKey = "trigger" | "model" | "output";

const MENU_CLOSE_MS = 125;

function triValue(value: boolean | null): TriOverride {
  return value === null ? "inherit" : value ? "on" : "off";
}

function parseTri(value: TriOverride): boolean | null {
  return value === "inherit" ? null : value === "on";
}

function smartTriggerMode(value: number | null): SmartTriggerMode {
  return value === null ? "inherit" : value === 0 ? "always" : "minimum";
}

function emptyProfile(name: string): DictationProfile {
  return {
    id: crypto.randomUUID(),
    name,
    enabled: true,
    matchers: [],
    keyCode: "",
    ctrl: false,
    shift: false,
    alt: false,
    meta: false,
    capsLock: false,
    triggerMode: "toggle",
    asrModel: null,
    smartLlmProviderId: null,
    smartLlmModel: null,
    activeAppContextEnabled: null,
    activeAppContextRedactionEnabled: null,
    contextNote: null,
    processingMode: "inherit",
    polishLevel: null,
    smartTemplateId: null,
    autoIntentEnabled: null,
    smartProcessingMinChars: null,
    injectMethod: null,
  };
}

function countModelOverrides(profile: DictationProfile): number {
  let count = 0;
  if (profile.asrModel) count += 1;
  if (profile.smartLlmProviderId) count += 1;
  if (profile.activeAppContextEnabled !== null) count += 1;
  if (profile.activeAppContextRedactionEnabled !== null) count += 1;
  if (profile.contextNote?.trim()) count += 1;
  return count;
}

function countOutputOverrides(profile: DictationProfile): number {
  let count = 0;
  if (profile.processingMode !== "inherit") count += 1;
  if (profile.polishLevel !== null) count += 1;
  if (profile.smartTemplateId) count += 1;
  if (profile.smartProcessingMinChars !== null) count += 1;
  if (profile.autoIntentEnabled !== null) count += 1;
  if (profile.injectMethod !== null) count += 1;
  return count;
}

function SectionToggle({
  title,
  summary,
  highlighted = false,
  open,
  onToggle,
  children,
}: {
  title: string;
  summary: string;
  highlighted?: boolean;
  open: boolean;
  onToggle: () => void;
  children: React.ReactNode;
}) {
  return (
    <div className="flex flex-col">
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        className="-mx-2 flex h-9 cursor-pointer items-center justify-between gap-3 rounded-[var(--radius-sm)] px-2 text-left transition-colors hover:bg-[var(--color-row-hover)] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]"
      >
        <span className="text-xs font-medium text-[var(--color-fg-muted)]">{title}</span>
        <span className="flex items-center gap-2 text-[11px]">
          <span className={highlighted ? "text-[var(--color-accent-text)]" : "text-[var(--color-fg-faint)]"}>
            {summary}
          </span>
          <ChevronDown
            className={cn(
              "h-3.5 w-3.5 text-[var(--color-fg-subtle)] transition-transform duration-200",
              open && "rotate-180",
            )}
            strokeWidth={1.8}
            aria-hidden
          />
        </span>
      </button>
      <Reveal open={open} className="mx-0">
        <div className="flex flex-col gap-0.5 pb-2 pt-0.5">{children}</div>
      </Reveal>
    </div>
  );
}

interface PresetDef {
  id: string;
  title: string;
  desc: string;
  build: () => DictationProfile;
}

export function DictationProfilesPanel() {
  const { t, locale } = useI18n();
  useModelCatalogRevision();
  const { confirm, dialog } = useConfirm();
  const prefs = useDictPrefs((state) => state.prefs);
  const patchDict = useDictPrefs((state) => state.patch);
  const profiles = useDictationStore((state) => state.profiles);
  const allProviderProfiles = useProviderStore((state) => state.profiles);
  const defaultLlmId = useProviderStore((state) => state.defaults.llm);
  const executionMode = useExecutionModeStore((state) => state.mode);

  const triTabs = useMemo<TabItem<TriOverride>[]>(() => [
    { key: "inherit", label: t("dictation.common.followGlobal") },
    { key: "on", label: t("dictation.common.on") },
    { key: "off", label: t("dictation.common.off") },
  ], [t]);

  const shortcutTriggerTabs = useMemo<TabItem<ShortcutTriggerMode>[]>(() => [
    { key: "toggle", label: t("dictation.profiles.triggerToggle") },
    { key: "pressHold", label: t("dictation.profiles.triggerHold") },
  ], [t]);

  const polishLevelTabs = useMemo<TabItem<PolishLevelChoice>[]>(() => [
    { key: "inherit", label: t("dictation.common.followGlobal") },
    { key: "light", label: t("dictation.polishLevel.light") },
    { key: "medium", label: t("dictation.polishLevel.medium") },
    { key: "high", label: t("dictation.polishLevel.high") },
  ], [t]);

  const injectTabs = useMemo<TabItem<InjectMethodChoice>[]>(() => [
    { key: "inherit", label: t("dictation.common.followGlobal") },
    { key: "paste", label: t("dictation.common.paste") },
    { key: "type", label: t("dictation.common.type") },
  ], [t]);

  const processingModes = useMemo<Array<{ value: ProfileProcessingMode; label: string; short: string }>>(() => [
    { value: "inherit", label: t("dictation.profiles.mode.inherit"), short: "" },
    { value: "raw", label: t("dictation.profiles.mode.raw"), short: t("dictation.profiles.mode.rawShort") },
    { value: "localOnly", label: t("dictation.profiles.mode.localOnly"), short: t("dictation.profiles.mode.localOnly") },
    { value: "smartOnly", label: t("dictation.profiles.mode.smartOnly"), short: t("dictation.profiles.mode.smartOnly") },
    { value: "smartAndLocal", label: t("dictation.profiles.mode.smartAndLocal"), short: t("dictation.profiles.mode.smartAndLocalShort") },
  ], [t]);

  const followGlobalAsrOption = useMemo<ModelPickerOption>(() => ({
    value: "",
    label: t("dictation.profiles.followGlobalAsr"),
    triggerLabel: t("dictation.common.followGlobal"),
    providerId: "default",
    providerLabel: t("dictation.profiles.defaultGroupLabel"),
  }), [t]);

  const followGlobalLlmOption = useMemo<ModelPickerOption>(() => ({
    value: "",
    label: t("dictation.profiles.followGlobalLlm"),
    triggerLabel: t("dictation.common.followGlobal"),
    providerId: "default",
    providerLabel: t("dictation.profiles.defaultGroupLabel"),
  }), [t]);

  const [editingId, setEditingId] = useState<string | null>(null);
  const [openSections, setOpenSections] = useState<Record<string, Record<SectionKey, boolean>>>({});
  const [draftNames, setDraftNames] = useState<Record<string, string>>({});
  const [draftNotes, setDraftNotes] = useState<Record<string, string>>({});
  const [presetMenuOpen, setPresetMenuOpen] = useState(false);
  const [presetMenuRendered, setPresetMenuRendered] = useState(false);
  const [saveError, setSaveError] = useState("");
  const [pendingNotice, setPendingNotice] = useState<{
    profileId: string;
    patch: Partial<DictationProfile>;
    disablePatch?: Partial<DictationProfile>;
    notice: OnlineScreenNoticeRequest;
  } | null>(null);
  const presetMenuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (presetMenuOpen) {
      setPresetMenuRendered(true);
      return;
    }
    const timer = window.setTimeout(() => setPresetMenuRendered(false), MENU_CLOSE_MS);
    return () => window.clearTimeout(timer);
  }, [presetMenuOpen]);

  useEffect(() => {
    if (!presetMenuOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!presetMenuRef.current?.contains(event.target as Node)) {
        setPresetMenuOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setPresetMenuOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [presetMenuOpen]);

  const llmProviders = useMemo(
    () => allProviderProfiles.filter((provider) => provider.enabled && provider.capabilities.includes("llm")),
    [allProviderProfiles],
  );
  const localPolishOptions = useMemo(
    () => localPolishModelOptions(allProviderProfiles),
    [allProviderProfiles],
  );
  const offeredAsrOptions = useOfferedAsrOptions(
    [...REALTIME_ASR_MODEL_OPTIONS, ...DICTATION_FILE_ASR_MODEL_OPTIONS],
    "",
  );
  const localAsrOption = useMemo(
    () => offeredAsrOptions.find((option) => option.filterProviderId === "local" || option.providerId.startsWith("local-")),
    [offeredAsrOptions],
  );

  const shortcutBoundCount = useMemo(
    () => profiles.filter((profile) => Boolean(profile.keyCode.trim())).length,
    [profiles],
  );

  const presets = useMemo<PresetDef[]>(() => [
    {
      id: "raw-direct",
      title: t("dictation.profiles.preset.rawTitle"),
      desc: t("dictation.profiles.preset.rawDesc"),
      build: () => ({
        ...emptyProfile(t("dictation.profiles.preset.rawTitle")),
        processingMode: "raw",
        activeAppContextEnabled: false,
        autoIntentEnabled: false,
      }),
    },
    {
      id: "private-chat",
      title: t("dictation.profiles.preset.privateChatTitle"),
      desc: t("dictation.profiles.preset.privateChatDesc"),
      build: () => ({
        ...emptyProfile(t("dictation.profiles.preset.privateChatTitle")),
        matchers: isMacOS ? ["WeChat", "QQ"] : ["Weixin.exe", "QQ.exe"],
        asrModel: localAsrOption?.value ?? null,
        smartLlmProviderId: localPolishOptions[0]?.providerId ?? null,
        smartLlmModel: null,
        activeAppContextEnabled: false,
        processingMode: "smartAndLocal",
        polishLevel: "light",
        autoIntentEnabled: false,
      }),
    },
    {
      id: "formal-writing",
      title: t("dictation.profiles.preset.formalWritingTitle"),
      desc: t("dictation.profiles.preset.formalWritingDesc"),
      build: () => ({
        ...emptyProfile(t("dictation.profiles.preset.formalWritingTitle")),
        matchers: isMacOS ? ["Pages", "Notion"] : ["WINWORD.EXE", "Notion.exe"],
        activeAppContextEnabled: true,
        activeAppContextRedactionEnabled: true,
        contextNote: t("dictation.profiles.preset.formalWritingNote"),
        processingMode: "smartAndLocal",
        polishLevel: "medium",
        smartProcessingMinChars: 0,
      }),
    },
  ], [localAsrOption, localPolishOptions, t]);

  const sectionState = (id: string): Record<SectionKey, boolean> =>
    openSections[id] ?? { trigger: true, model: false, output: false };

  const toggleSection = (id: string, key: SectionKey) => {
    setOpenSections((current) => {
      const base = current[id] ?? { trigger: true, model: false, output: false };
      return { ...current, [id]: { ...base, [key]: !base[key] } };
    });
  };

  const commit = (derive: (latest: DictationProfile[]) => DictationProfile[]) => {
    const next = derive(useDictationStore.getState().profiles);
    setSaveError("");
    void updateDictationProfiles(next).catch((error) => {
      if (!isShortcutConflictError(error)) {
        setSaveError(t("dictation.common.saveFailed", { error: String(error) }));
      }
    });
  };

  const update = (id: string, partial: Partial<DictationProfile>) => {
    commit((latest) =>
      latest.map((profile) => (profile.id === id ? { ...profile, ...partial } : profile)),
    );
  };

  const move = (id: string, dir: -1 | 1) => {
    commit((latest) => {
      const index = latest.findIndex((item) => item.id === id);
      const target = index + dir;
      if (index < 0 || target < 0 || target >= latest.length) return latest;
      const next = latest.slice();
      [next[index], next[target]] = [next[target], next[index]];
      return next;
    });
  };

  const remove = async (profile: DictationProfile) => {
    if (
      !(await confirm({
        title: t("dictation.profiles.deleteConfirmTitle"),
        message: t("dictation.profiles.deleteConfirmMessage", {
          name: profile.name || t("dictation.profiles.unnamed"),
        }),
        confirmLabel: t("dictation.common.delete"),
      }))
    ) {
      return;
    }
    commit((latest) => latest.filter((item) => item.id !== profile.id));
    if (editingId === profile.id) setEditingId(null);
  };

  const addBlank = () => {
    const latest = useDictationStore.getState().profiles;
    if (latest.length >= MAX_DICTATION_PROFILES) return;
    const profile = emptyProfile(t("dictation.profiles.defaultName", { index: latest.length + 1 }));
    commit((current) => [...current, profile]);
    setEditingId(profile.id);
    setOpenSections((current) => ({
      ...current,
      [profile.id]: { trigger: true, model: false, output: false },
    }));
  };

  const addFromPreset = (preset: PresetDef) => {
    if (useDictationStore.getState().profiles.length >= MAX_DICTATION_PROFILES) return;
    const profile = preset.build();
    commit((current) => [...current, profile]);
    setEditingId(profile.id);
    setOpenSections((current) => ({
      ...current,
      [profile.id]: {
        trigger: true,
        model: countModelOverrides(profile) > 0,
        output: countOutputOverrides(profile) > 0,
      },
    }));
    setPresetMenuOpen(false);
  };

  const summarize = (profile: DictationProfile): string => {
    const parts: string[] = [];
    if (profile.asrModel) {
      const asr = offeredAsrOptions.find((option) => option.value === profile.asrModel);
      parts.push(asr?.label ?? profile.asrModel);
    }
    if (profile.smartLlmProviderId) {
      const value = llmModelValue(profile.smartLlmProviderId, profile.smartLlmModel ?? "");
      const localOpt = localPolishOptions.find((option) => option.value === value);
      if (localOpt) {
        parts.push(localOpt.triggerLabel ?? localOpt.label);
      } else {
        const provider = allProviderProfiles.find((item) => item.id === profile.smartLlmProviderId);
        const providerName = provider
          ? localizeProviderName(provider.id, provider.displayName, locale)
          : profile.smartLlmProviderId;
        parts.push(
          profile.smartLlmModel
            ? `${providerName} · ${profile.smartLlmModel}`
            : providerName,
        );
      }
    }
    if (profile.activeAppContextEnabled === true) parts.push(t("dictation.profiles.summary.screenOn"));
    else if (profile.activeAppContextEnabled === false) parts.push(t("dictation.profiles.summary.screenOff"));
    if (profile.activeAppContextEnabled !== false && profile.activeAppContextRedactionEnabled === false) {
      parts.push(t("dictation.profiles.summary.noRedact"));
    }
    if (profile.contextNote?.trim()) parts.push(t("dictation.profiles.summary.hasNote"));

    const modeMeta = processingModes.find((item) => item.value === profile.processingMode);
    if (modeMeta?.short) parts.push(modeMeta.short);

    const smartSkipped = profile.processingMode === "raw" || profile.processingMode === "localOnly";
    if (!smartSkipped) {
      if (profile.polishLevel === "light") parts.push(t("dictation.profiles.summary.polishLight"));
      else if (profile.polishLevel === "medium") parts.push(t("dictation.profiles.summary.polishMedium"));
      else if (profile.polishLevel === "high") parts.push(t("dictation.profiles.summary.polishHigh"));

      if (profile.smartTemplateId) {
        const tpl = prefs.smartTemplates.find((item) => item.id === profile.smartTemplateId);
        if (tpl) parts.push(displaySmartTemplateName(tpl, locale));
      }
      if (profile.autoIntentEnabled === false) parts.push(t("dictation.profiles.summary.dictationOnly"));
      else if (profile.autoIntentEnabled === true) parts.push(t("dictation.profiles.summary.autoIntentOn"));
    }

    if (profile.injectMethod === "type") parts.push(t("dictation.common.type"));
    else if (profile.injectMethod === "paste") parts.push(t("dictation.common.paste"));

    return parts.length > 0 ? parts.join(" · ") : t("dictation.profiles.summary.allFollowGlobal");
  };

  return (
    <>
      <InspectorHeader
        title={(
          <Tooltip content={t("dictation.profiles.titleTooltip")}>
            <span tabIndex={0} className="ui-help-label">{t("dictation.profiles.title")}</span>
          </Tooltip>
        )}
        right={(
          <div className="flex items-center gap-2">
            <div ref={presetMenuRef} className="relative">
              <Button
                size="sm"
                variant="ghost"
                disabled={profiles.length >= MAX_DICTATION_PROFILES}
                aria-haspopup="menu"
                aria-expanded={presetMenuOpen}
                onClick={() => setPresetMenuOpen((open) => !open)}
              >
                <span className="whitespace-nowrap">{t("dictation.profiles.fromPreset")}</span>
                <ChevronDown
                  className={cn(
                    "h-3.5 w-3.5 transition-transform duration-[var(--dur-fast)]",
                    presetMenuOpen && "rotate-180",
                  )}
                  aria-hidden
                />
              </Button>
              {presetMenuRendered && (
                <div
                  role="menu"
                  aria-label={t("dictation.profiles.presetMenuAria")}
                  data-state={presetMenuOpen ? "open" : "closed"}
                  onAnimationEnd={() => {
                    if (!presetMenuOpen) setPresetMenuRendered(false);
                  }}
                  className="dropdown-menu-panel absolute right-0 top-[calc(100%+6px)] z-[var(--z-popover)] min-w-[236px] w-max max-w-[340px] rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] p-1 shadow-[var(--shadow-popover)]"
                >
                  {presets.map((preset) => (
                    <button
                      key={preset.id}
                      type="button"
                      role="menuitem"
                      onClick={() => addFromPreset(preset)}
                      className="flex w-full cursor-pointer flex-col gap-0.5 rounded-[var(--radius-xs)] px-2.5 py-2 text-left transition-colors hover:bg-[var(--color-surface-hover)] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]"
                    >
                      <span className="whitespace-nowrap text-[13px] font-medium text-[var(--color-fg)]">
                        {preset.title}
                      </span>
                      <span className="whitespace-nowrap text-[11px] text-[var(--color-fg-subtle)]">
                        {preset.desc}
                      </span>
                    </button>
                  ))}
                </div>
              )}
            </div>
            <Button
              size="sm"
              variant="primary"
              disabled={profiles.length >= MAX_DICTATION_PROFILES}
              onClick={addBlank}
            >
              <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              {t("dictation.profiles.newProfile")}
            </Button>
          </div>
        )}
      />

      <InspectorBody>
        {saveError && (
          <p role="alert" className="-mt-2 text-xs text-[var(--color-err)]">{saveError}</p>
        )}

        {profiles.length === 0 ? (
          <div className="flex flex-col gap-4">
            <p className="text-[13px] text-[var(--color-fg-subtle)]">
              {t("dictation.profiles.emptyHint")}
            </p>
            <div className="flex flex-col gap-2">
              {presets.map((preset) => (
                <button
                  key={preset.id}
                  type="button"
                  onClick={() => addFromPreset(preset)}
                  className="group flex w-full cursor-pointer items-center justify-between gap-4 rounded-[var(--radius-md)] border border-dashed border-[var(--color-line-strong)] bg-transparent px-3.5 py-2.5 text-left transition-colors hover:border-[var(--accent-soft-border)] hover:bg-[var(--color-surface-hover)] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]"
                >
                  <span className="flex min-w-0 flex-1 items-baseline gap-2.5">
                    <span className="shrink-0 whitespace-nowrap text-[13.5px] font-medium text-[var(--color-fg)]">
                      {preset.title}
                    </span>
                    <span className="truncate whitespace-nowrap text-xs text-[var(--color-fg-subtle)]">
                      {preset.desc}
                    </span>
                  </span>
                  <span className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap text-xs font-medium text-[var(--color-fg-muted)] transition-colors group-hover:text-[var(--color-accent-text)]">
                    <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                    {t("dictation.profiles.addPreset")}
                  </span>
                </button>
              ))}
            </div>
          </div>
        ) : (
          <Group>
            {profiles.map((profile, index) => {
              const open = editingId === profile.id;
              const sections = sectionState(profile.id);
              const hasShortcut = Boolean(profile.keyCode.trim());
              const hasMatchers = profile.matchers.length > 0;
              const hasTrigger = hasShortcut || hasMatchers;
              const keyLabel = shortcutLabel(profile);

              const smartSkipped = profile.processingMode === "raw" || profile.processingMode === "localOnly";
              const triggerMode = smartTriggerMode(profile.smartProcessingMinChars);
              const modelCount = countModelOverrides(profile);
              const outputCount = countOutputOverrides(profile);

              const asrSelected = profile.asrModel ?? "";
              const asrOptions: ModelPickerOption[] = [
                followGlobalAsrOption,
                ...offeredAsrOptions,
              ];

              const llmSelected = profile.smartLlmProviderId
                ? llmModelValue(profile.smartLlmProviderId, profile.smartLlmModel ?? "")
                : "";
              const llmOptions: ModelPickerOption[] = [
                followGlobalLlmOption,
                ...llmPickerOptionsForMode({
                  mode: executionMode,
                  onlineProfiles: llmProviders,
                  localOptions: localPolishOptions,
                  selected: llmSelected || undefined,
                  followOption: null,
                }),
              ];
              const llmFallbackLabel = profile.smartLlmProviderId
                ? unavailableLlmLabel(profile.smartLlmProviderId, profile.smartLlmModel ?? "", allProviderProfiles)
                : undefined;

              const effectiveLlmProviderId = profile.smartLlmProviderId ?? prefs.smartLlmProviderId;
              const effectiveTemplateId = profile.smartTemplateId ?? prefs.smartTemplateId;
              const selectedLocalPolish = Boolean(
                profile.smartLlmProviderId
                && localPolishOptions.some((option) => option.providerId === profile.smartLlmProviderId),
              );
              const effectiveUsesLocalPolish = localPolishOptions.some(
                (option) => option.providerId === effectiveLlmProviderId,
              );
              const localTierDiffersFromGlobal = selectedLocalPolish
                && localPolishOptions.some((option) => option.providerId === prefs.smartLlmProviderId)
                && profile.smartLlmProviderId !== prefs.smartLlmProviderId;
              const localTemplateConflict = !smartSkipped
                && effectiveUsesLocalPolish
                && !LOCAL_POLISH_TEMPLATES.includes(effectiveTemplateId);
              const shortcutLimitReached = !hasShortcut && shortcutBoundCount >= MAX_DICTATION_SHORTCUT_PROFILES;

              const triggerModeLabel = profile.triggerMode === "pressHold"
                ? t("dictation.profiles.triggerHold")
                : t("dictation.profiles.triggerToggle");
              const triggerSummary = [
                hasMatchers ? t("dictation.profiles.triggerAppsCount", { count: profile.matchers.length }) : "",
                keyLabel ? t("dictation.profiles.triggerShortcutSummary", { key: keyLabel, mode: triggerModeLabel }) : "",
              ].filter(Boolean).join(" + ") || t("dictation.profiles.triggerNone");

              return (
                <div key={profile.id} id={`dictation-profile-${profile.id}`}>
                  <div className="-mx-2 flex min-h-[54px] items-center gap-2.5 rounded-[var(--radius-sm)] px-2 py-2 transition-colors hover:bg-[var(--color-row-hover)]">
                    <Checkbox
                      checked={profile.enabled}
                      onChange={(event) => update(profile.id, { enabled: event.target.checked })}
                      title={profile.enabled ? t("dictation.common.enabled") : t("dictation.common.disabled")}
                    />
                    <button
                      type="button"
                      aria-expanded={open}
                      onClick={() => setEditingId(open ? null : profile.id)}
                      className="flex min-w-0 flex-1 cursor-pointer flex-col gap-0.5 text-left focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]"
                    >
                      <span className="flex flex-wrap items-center gap-1.5">
                        <span
                          className={cn(
                            "truncate text-[13.5px] font-medium",
                            profile.enabled ? "text-[var(--color-fg)]" : "text-[var(--color-fg-subtle)]",
                          )}
                        >
                          {profile.name || t("dictation.profiles.unnamed")}
                        </span>
                        {keyLabel && (
                          <span className="inline-flex shrink-0 items-center rounded-[var(--radius-xs)] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--color-accent-text)]">
                            {keyLabel} · {triggerModeLabel}
                          </span>
                        )}
                        {hasMatchers && (
                          <span className="inline-flex shrink-0 items-center rounded-[var(--radius-xs)] border border-[var(--color-line)] bg-[var(--color-surface)] px-1.5 py-0.5 text-[11px] text-[var(--color-fg-muted)]">
                            {profile.matchers.length === 1
                              ? profile.matchers[0]
                              : `${profile.matchers[0]} +${profile.matchers.length - 1}`}
                          </span>
                        )}
                        {!hasTrigger && (
                          <span className="shrink-0 text-[11px] text-[var(--color-warn)]">{t("dictation.profiles.noTriggerBadge")}</span>
                        )}
                      </span>
                      <span className="truncate text-[12px] text-[var(--color-fg-subtle)]">
                        {summarize(profile)}
                      </span>
                    </button>
                    <div className="flex flex-none items-center gap-0.5">
                      <IconButton
                        size="sm"
                        label={t("dictation.common.moveUp")}
                        disabled={index === 0}
                        onClick={() => move(profile.id, -1)}
                      >
                        <ChevronUp className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                      </IconButton>
                      <IconButton
                        size="sm"
                        label={t("dictation.common.moveDown")}
                        disabled={index === profiles.length - 1}
                        onClick={() => move(profile.id, 1)}
                      >
                        <ChevronDown className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                      </IconButton>
                      <IconButton
                        size="sm"
                        variant="dangerText"
                        label={t("dictation.profiles.deleteAria")}
                        onClick={() => void remove(profile)}
                      >
                        <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                      </IconButton>
                    </div>
                  </div>

                  <Reveal open={open} className="mx-0">
                    <div className="flex flex-col gap-3 pb-4 pl-[34px] pr-1 pt-1">
                      <Row label={t("dictation.profiles.nameLabel")}>
                        <Input
                          className={ROW_CONTROL_W}
                          aria-label={t("dictation.profiles.nameLabel")}
                          maxLength={80}
                          value={draftNames[profile.id] ?? profile.name}
                          onChange={(event) =>
                            setDraftNames((current) => ({ ...current, [profile.id]: event.target.value }))
                          }
                          onBlur={() => {
                            const name = (draftNames[profile.id] ?? profile.name).trim();
                            setDraftNames((current) => {
                              const next = { ...current };
                              delete next[profile.id];
                              return next;
                            });
                            if (name && name !== profile.name) update(profile.id, { name });
                          }}
                        />
                      </Row>

                      <SectionToggle
                        title={t("dictation.profiles.sectionTrigger")}
                        summary={triggerSummary}
                        highlighted={hasTrigger}
                        open={sections.trigger}
                        onToggle={() => toggleSection(profile.id, "trigger")}
                      >
                        <div className="flex flex-col gap-2 py-1">
                          <RunningAppPicker
                            value=""
                            label={t("dictation.profiles.matchAppsLabel")}
                            placeholder={t("dictation.profiles.matchAppsPlaceholder")}
                            hint={t("dictation.profiles.matchAppsHint")}
                            onSelect={(selection) => {
                              const key = selection.processName.trim().toLowerCase();
                              if (!key) return;
                              const exists = profile.matchers.some((item) => item.toLowerCase() === key);
                              if (!exists) {
                                update(profile.id, { matchers: [...profile.matchers, selection.processName] });
                              }
                            }}
                          />
                          {hasMatchers && (
                            <div className="flex flex-wrap gap-1.5 pt-0.5">
                              {profile.matchers.map((matcher) => (
                                <span
                                  key={matcher}
                                  className="inline-flex items-center gap-1 rounded-[var(--radius-xs)] border border-[var(--color-line-strong)] bg-[var(--color-bg)] px-2 py-0.5 text-xs text-[var(--color-fg-muted)]"
                                >
                                  <span>{matcher}</span>
                                  <button
                                    type="button"
                                    aria-label={t("dictation.profiles.removeMatcherAria", { matcher })}
                                    onClick={() =>
                                      update(profile.id, {
                                        matchers: profile.matchers.filter((item) => item !== matcher),
                                      })
                                    }
                                    className="cursor-pointer rounded-[2px] p-0.5 text-[var(--color-fg-subtle)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"
                                  >
                                    <X className="h-3 w-3" strokeWidth={2} aria-hidden />
                                  </button>
                                </span>
                              ))}
                            </div>
                          )}

                          <Row
                            label={t("dictation.profiles.shortcutLabel")}
                            hint={t("dictation.profiles.shortcutHint")}
                            message={shortcutLimitReached ? (
                              <span role="status" className="text-[var(--color-warn)]">
                                {t("dictation.profiles.shortcutLimitReached", { max: MAX_DICTATION_SHORTCUT_PROFILES })}
                              </span>
                            ) : undefined}
                          >
                            <div className="flex items-center gap-2">
                              {hasShortcut && (
                                <Tabs<ShortcutTriggerMode>
                                  variant="view"
                                  ariaLabel={t("dictation.profiles.shortcutTriggerAria")}
                                  tabs={shortcutTriggerTabs}
                                  active={profile.triggerMode}
                                  onChange={(mode) => update(profile.id, { triggerMode: mode })}
                                />
                              )}
                              <div className="w-40">
                                <ShortcutRecorder
                                  value={profile}
                                  disabled={shortcutLimitReached}
                                  ariaLabel={t("dictation.profiles.shortcutAria", { name: profile.name })}
                                  onChange={(shortcut) => update(profile.id, { ...shortcut, enabled: true })}
                                  onClear={() =>
                                    update(profile.id, {
                                      keyCode: "",
                                      ctrl: false,
                                      shift: false,
                                      alt: false,
                                      meta: false,
                                      capsLock: false,
                                      ...(profile.matchers.length === 0 ? { enabled: false } : {}),
                                    })
                                  }
                                />
                              </div>
                            </div>
                          </Row>
                        </div>
                      </SectionToggle>

                      <SectionToggle
                        title={t("dictation.profiles.sectionModel")}
                        summary={modelCount > 0 ? t("dictation.profiles.overridesCount", { count: modelCount }) : t("dictation.profiles.overridesNone")}
                        highlighted={modelCount > 0}
                        open={sections.model}
                        onToggle={() => toggleSection(profile.id, "model")}
                      >
                        <Row label={t("dictation.profiles.asrModelLabel")} hint={t("dictation.profiles.asrModelHint")}>
                          <div className={ROW_CONTROL_W}>
                            <ModelPicker
                              value={asrSelected}
                              options={asrOptions}
                              panelLabel={t("dictation.profiles.asrPickerLabel")}
                              onChange={(value) => update(profile.id, { asrModel: value || null })}
                            />
                          </div>
                        </Row>

                        <Row
                          label={t("dictation.profiles.llmModelLabel")}
                          hint={t("dictation.profiles.llmModelHint")}
                          message={localTierDiffersFromGlobal ? (
                            <span role="status" className="text-[var(--color-warn)]">
                              {t("dictation.profiles.localTierDiffers")}
                            </span>
                          ) : undefined}
                        >
                          <div className={ROW_CONTROL_W}>
                            <ModelPicker
                              value={llmSelected}
                              options={llmOptions}
                              fallbackLabel={llmFallbackLabel}
                              panelLabel={t("dictation.profiles.llmPickerLabel")}
                              onChange={(value) => {
                                const nextPatch: Partial<DictationProfile> = !value
                                  ? { smartLlmProviderId: null, smartLlmModel: null }
                                  : (() => {
                                      const [providerId, model] = JSON.parse(value) as [string, string];
                                      return { smartLlmProviderId: providerId, smartLlmModel: model || null };
                                    })();
                                const effectiveContext = profile.activeAppContextEnabled ?? prefs.activeAppContextEnabled;
                                const nextEffectiveProviderId = nextPatch.smartLlmProviderId ?? prefs.smartLlmProviderId;
                                const nextEffectiveModel = nextPatch.smartLlmProviderId
                                  ? (nextPatch.smartLlmModel ?? "")
                                  : prefs.smartLlmModel;
                                if (effectiveContext && !prefs.activeAppContextOnlineNoticeDismissed) {
                                  const online = resolveOnlineLlm(
                                    nextEffectiveProviderId,
                                    nextEffectiveModel,
                                    allProviderProfiles,
                                    defaultLlmId,
                                  );
                                  if (online) {
                                    setPendingNotice({
                                      profileId: profile.id,
                                      patch: nextPatch,
                                      disablePatch: { ...nextPatch, activeAppContextEnabled: false },
                                      notice: {
                                        kind: "polish-switch",
                                        modelLabel: online.label,
                                        contextLabel: t("dictation.profiles.screenContextLabel"),
                                      },
                                    });
                                    return;
                                  }
                                }
                                update(profile.id, nextPatch);
                              }}
                            />
                          </div>
                        </Row>

                        <Row
                          label={t("dictation.profiles.screenContextLabel")}
                          hint={t("dictation.profiles.screenContextHint")}
                        >
                          <Tabs<TriOverride>
                            variant="view"
                            ariaLabel={t("dictation.profiles.screenContextLabel")}
                            tabs={triTabs}
                            active={triValue(profile.activeAppContextEnabled)}
                            onChange={(value) => {
                              const nextEnabled = parseTri(value);
                              const prevEffectiveContext = profile.activeAppContextEnabled ?? prefs.activeAppContextEnabled;
                              const nextEffectiveContext = nextEnabled ?? prefs.activeAppContextEnabled;
                              const turningOn = !prevEffectiveContext && nextEffectiveContext;
                              if (turningOn && !prefs.activeAppContextOnlineNoticeDismissed) {
                                const effectiveProviderId = profile.smartLlmProviderId ?? prefs.smartLlmProviderId;
                                const effectiveModel = profile.smartLlmProviderId
                                  ? (profile.smartLlmModel ?? "")
                                  : prefs.smartLlmModel;
                                const online = resolveOnlineLlm(
                                  effectiveProviderId,
                                  effectiveModel,
                                  allProviderProfiles,
                                  defaultLlmId,
                                );
                                if (online) {
                                  setPendingNotice({
                                    profileId: profile.id,
                                    patch: { activeAppContextEnabled: nextEnabled },
                                    notice: {
                                      kind: "polish-toggle",
                                      modelLabel: online.label,
                                      contextLabel: t("dictation.profiles.screenContextLabel"),
                                    },
                                  });
                                  return;
                                }
                              }
                              update(profile.id, { activeAppContextEnabled: nextEnabled });
                            }}
                          />
                        </Row>

                        <Reveal open={profile.activeAppContextEnabled !== false} className="mx-0">
                          <Row
                            label={t("dictation.profiles.redactionLabel")}
                            hint={t("dictation.profiles.redactionHint")}
                          >
                            <Tabs<TriOverride>
                              variant="view"
                              ariaLabel={t("dictation.profiles.redactionLabel")}
                              tabs={triTabs}
                              active={triValue(profile.activeAppContextRedactionEnabled)}
                              onChange={(value) =>
                                update(profile.id, { activeAppContextRedactionEnabled: parseTri(value) })
                              }
                            />
                          </Row>
                        </Reveal>

                        <div className="flex flex-col gap-1.5 py-2">
                          <Tooltip content={t("dictation.profiles.contextNoteTooltip", { max: MAX_PROFILE_CONTEXT_NOTE_CHARS })}>
                            <span tabIndex={0} className="ui-help-label w-fit text-[13.5px] text-[var(--color-fg)]">
                              {t("dictation.profiles.contextNoteLabel")}
                            </span>
                          </Tooltip>
                          <textarea
                            rows={2}
                            maxLength={MAX_PROFILE_CONTEXT_NOTE_CHARS}
                            aria-label={t("dictation.profiles.contextNoteLabel")}
                            placeholder={t("dictation.profiles.contextNotePlaceholder")}
                            value={draftNotes[profile.id] ?? (profile.contextNote ?? "")}
                            onChange={(event) =>
                              setDraftNotes((current) => ({ ...current, [profile.id]: event.target.value }))
                            }
                            onBlur={() => {
                              const note = (draftNotes[profile.id] ?? (profile.contextNote ?? "")).trim();
                              setDraftNotes((current) => {
                                const next = { ...current };
                                delete next[profile.id];
                                return next;
                              });
                              const normalized = note || null;
                              if (normalized !== profile.contextNote) {
                                update(profile.id, { contextNote: normalized });
                              }
                            }}
                            className="w-full resize-none rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-surface)] px-2.5 py-2 text-xs text-[var(--color-fg)] placeholder:text-[var(--color-fg-faint)] focus:border-[var(--color-accent)] focus:outline-none"
                          />
                        </div>
                      </SectionToggle>

                      <SectionToggle
                        title={t("dictation.profiles.sectionOutput")}
                        summary={outputCount > 0 ? t("dictation.profiles.overridesCount", { count: outputCount }) : t("dictation.profiles.overridesNone")}
                        highlighted={outputCount > 0}
                        open={sections.output}
                        onToggle={() => toggleSection(profile.id, "output")}
                      >
                        <Row label={t("dictation.profiles.processingModeLabel")}>
                          <Select
                            className={ROW_CONTROL_W}
                            aria-label={t("dictation.profiles.processingModeLabel")}
                            value={profile.processingMode}
                            onChange={(event) =>
                              update(profile.id, {
                                processingMode: event.target.value as ProfileProcessingMode,
                              })
                            }
                          >
                            {processingModes.map((item) => (
                              <option key={item.value} value={item.value}>{item.label}</option>
                            ))}
                          </Select>
                        </Row>

                        <Reveal open={!smartSkipped} className="mx-0">
                          <Row label={t("dictation.profiles.polishLevelLabel")} hint={t("dictation.profiles.polishLevelHint")}>
                            <Tabs<PolishLevelChoice>
                              variant="view"
                              ariaLabel={t("dictation.profiles.polishLevelLabel")}
                              tabs={polishLevelTabs}
                              active={profile.polishLevel ?? "inherit"}
                              onChange={(value) =>
                                update(profile.id, { polishLevel: value === "inherit" ? null : value })
                              }
                            />
                          </Row>

                          <Row
                            label={t("dictation.profiles.templateLabel")}
                            message={localTemplateConflict ? (
                              <span role="alert" className="text-[var(--color-err)]">
                                {t("dictation.profiles.localTemplateConflict")}
                              </span>
                            ) : undefined}
                          >
                            <Select
                              className={ROW_CONTROL_W}
                              aria-label={t("dictation.profiles.templateLabel")}
                              value={profile.smartTemplateId ?? ""}
                              onChange={(event) =>
                                update(profile.id, { smartTemplateId: event.target.value || null })
                              }
                            >
                              <option value="">{t("dictation.profiles.followGlobalTemplate")}</option>
                              {prefs.smartTemplates.map((template) => (
                                <option key={template.id} value={template.id}>
                                  {displaySmartTemplateName(template, locale)}
                                </option>
                              ))}
                            </Select>
                          </Row>

                          <Row label={t("dictation.profiles.smartTriggerLabel")}>
                            <Select
                              className={ROW_CONTROL_W}
                              aria-label={t("dictation.profiles.smartTriggerLabel")}
                              value={triggerMode}
                              onChange={(event) => {
                                const mode = event.target.value as SmartTriggerMode;
                                update(profile.id, {
                                  smartProcessingMinChars:
                                    mode === "inherit"
                                      ? null
                                      : mode === "always"
                                        ? 0
                                        : profile.smartProcessingMinChars
                                          || prefs.smartProcessingMinChars
                                          || DEFAULT_SMART_PROCESSING_MIN_CHARS,
                                });
                              }}
                            >
                              <option value="inherit">
                                {t("dictation.profiles.smartTriggerInherit", {
                                  value: prefs.smartProcessingMinChars === 0
                                    ? t("dictation.profiles.smartTriggerAlways")
                                    : t("dictation.profiles.smartTriggerMinChars", { count: prefs.smartProcessingMinChars }),
                                })}
                              </option>
                              <option value="always">{t("dictation.profiles.smartTriggerAlways")}</option>
                              <option value="minimum">{t("dictation.profiles.smartTriggerMinimum")}</option>
                            </Select>
                          </Row>

                          <Reveal open={triggerMode === "minimum"} className="mx-0">
                            <Row label={t("dictation.profiles.minCharsLabel")}>
                              <NumberInput
                                className="w-32"
                                aria-label={t("dictation.profiles.minCharsLabel")}
                                min={1}
                                max={MAX_SMART_PROCESSING_MIN_CHARS}
                                step={10}
                                value={profile.smartProcessingMinChars || DEFAULT_SMART_PROCESSING_MIN_CHARS}
                                onValueChange={(value) => update(profile.id, { smartProcessingMinChars: value })}
                              />
                            </Row>
                          </Reveal>

                          <Row
                            label={t("dictation.profiles.autoIntentLabel")}
                            hint={t("dictation.profiles.autoIntentHint")}
                          >
                            <Tabs<TriOverride>
                              variant="view"
                              ariaLabel={t("dictation.profiles.autoIntentLabel")}
                              tabs={triTabs}
                              active={triValue(profile.autoIntentEnabled)}
                              onChange={(value) => update(profile.id, { autoIntentEnabled: parseTri(value) })}
                            />
                          </Row>
                        </Reveal>

                        <Row label={t("dictation.profiles.injectMethodLabel")}>
                          <Tabs<InjectMethodChoice>
                            variant="view"
                            ariaLabel={t("dictation.profiles.injectMethodLabel")}
                            tabs={injectTabs}
                            active={profile.injectMethod ?? "inherit"}
                            onChange={(value) =>
                              update(profile.id, { injectMethod: value === "inherit" ? null : value })
                            }
                          />
                        </Row>
                      </SectionToggle>
                    </div>
                  </Reveal>
                </div>
              );
            })}
          </Group>
        )}
        {dialog}
        <OnlineScreenNoticeModal
          request={pendingNotice?.notice ?? null}
          onClose={() => setPendingNotice(null)}
          onConfirm={(dontRemind) => {
            if (!pendingNotice) return;
            const { profileId, patch } = pendingNotice;
            setPendingNotice(null);
            update(profileId, patch);
            if (dontRemind) void patchDict({ activeAppContextOnlineNoticeDismissed: true });
          }}
          onDisableAndSwitch={pendingNotice?.disablePatch
            ? (dontRemind) => {
                if (!pendingNotice?.disablePatch) return;
                const { profileId, disablePatch } = pendingNotice;
                setPendingNotice(null);
                update(profileId, disablePatch);
                if (dontRemind) void patchDict({ activeAppContextOnlineNoticeDismissed: true });
              }
            : undefined}
        />
      </InspectorBody>
    </>
  );
}
