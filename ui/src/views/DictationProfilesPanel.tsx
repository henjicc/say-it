import { useEffect, useMemo, useRef, useState } from "react";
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

const TRI_TABS: TabItem<TriOverride>[] = [
  { key: "inherit", label: "跟随全局" },
  { key: "on", label: "开启" },
  { key: "off", label: "关闭" },
];

const SHORTCUT_TRIGGER_TABS: TabItem<ShortcutTriggerMode>[] = [
  { key: "toggle", label: "单击" },
  { key: "pressHold", label: "长按" },
];

const POLISH_LEVEL_TABS: TabItem<PolishLevelChoice>[] = [
  { key: "inherit", label: "跟随全局" },
  { key: "light", label: "轻" },
  { key: "medium", label: "中" },
  { key: "high", label: "高" },
];

const INJECT_TABS: TabItem<InjectMethodChoice>[] = [
  { key: "inherit", label: "跟随全局" },
  { key: "paste", label: "粘贴" },
  { key: "type", label: "逐字输入" },
];

const MENU_CLOSE_MS = 125;

const PROCESSING_MODES: Array<{ value: ProfileProcessingMode; label: string; short: string }> = [
  { value: "inherit", label: "跟随全局", short: "" },
  { value: "raw", label: "原文直出（不润色）", short: "原文直出" },
  { value: "localOnly", label: "仅本地规则", short: "仅本地规则" },
  { value: "smartOnly", label: "仅智能处理", short: "仅智能处理" },
  { value: "smartAndLocal", label: "智能 + 本地规则", short: "智能+本地" },
];

const FOLLOW_GLOBAL_ASR_OPTION: ModelPickerOption = {
  value: "",
  label: "跟随全局识别模型",
  triggerLabel: "跟随全局",
  providerId: "default",
  providerLabel: "默认",
};

const FOLLOW_GLOBAL_LLM_OPTION: ModelPickerOption = {
  value: "",
  label: "跟随全局智能模型",
  triggerLabel: "跟随全局",
  providerId: "default",
  providerLabel: "默认",
};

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
  useModelCatalogRevision();
  const { confirm, dialog } = useConfirm();
  const prefs = useDictPrefs((state) => state.prefs);
  const patchDict = useDictPrefs((state) => state.patch);
  const profiles = useDictationStore((state) => state.profiles);
  const allProviderProfiles = useProviderStore((state) => state.profiles);
  const defaultLlmId = useProviderStore((state) => state.defaults.llm);
  const executionMode = useExecutionModeStore((state) => state.mode);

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
      title: "原文直出",
      desc: "纯语音识别、不润色、关读屏",
      build: () => ({
        ...emptyProfile("原文直出"),
        processingMode: "raw",
        activeAppContextEnabled: false,
        autoIntentEnabled: false,
      }),
    },
    {
      id: "private-chat",
      title: "私密聊天",
      desc: "微信 / QQ 本地离线、关读屏",
      build: () => ({
        ...emptyProfile("私密聊天"),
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
      title: "正式文档",
      desc: "文档软件自动生效、读屏脱敏",
      build: () => ({
        ...emptyProfile("正式文档"),
        matchers: isMacOS ? ["Pages", "Notion"] : ["WINWORD.EXE", "Notion.exe"],
        activeAppContextEnabled: true,
        activeAppContextRedactionEnabled: true,
        contextNote: "使用专业、清晰的书面表达，保留事实与专有名词，避免口语化重复。",
        processingMode: "smartAndLocal",
        polishLevel: "medium",
        smartProcessingMinChars: 0,
      }),
    },
  ], [localAsrOption, localPolishOptions]);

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
        setSaveError(`保存失败：${String(error)}`);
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
        title: "确认删除听写方案",
        message: `确定删除听写方案“${profile.name || "未命名方案"}”吗？`,
        confirmLabel: "删除",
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
    const profile = emptyProfile(`听写方案 ${latest.length + 1}`);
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
        parts.push(
          profile.smartLlmModel
            ? `${provider?.displayName ?? profile.smartLlmProviderId} · ${profile.smartLlmModel}`
            : provider?.displayName ?? profile.smartLlmProviderId,
        );
      }
    }
    if (profile.activeAppContextEnabled === true) parts.push("开读屏");
    else if (profile.activeAppContextEnabled === false) parts.push("关读屏");
    if (profile.activeAppContextEnabled !== false && profile.activeAppContextRedactionEnabled === false) {
      parts.push("不脱敏");
    }
    if (profile.contextNote?.trim()) parts.push("含背景说明");

    const modeMeta = PROCESSING_MODES.find((item) => item.value === profile.processingMode);
    if (modeMeta?.short) parts.push(modeMeta.short);

    const smartSkipped = profile.processingMode === "raw" || profile.processingMode === "localOnly";
    if (!smartSkipped) {
      if (profile.polishLevel === "light") parts.push("轻整理");
      else if (profile.polishLevel === "medium") parts.push("中整理");
      else if (profile.polishLevel === "high") parts.push("高整理");

      if (profile.smartTemplateId) {
        const tpl = prefs.smartTemplates.find((item) => item.id === profile.smartTemplateId);
        if (tpl) parts.push(tpl.name);
      }
      if (profile.autoIntentEnabled === false) parts.push("仅听写");
      else if (profile.autoIntentEnabled === true) parts.push("开意图识别");
    }

    if (profile.injectMethod === "type") parts.push("逐字输入");
    else if (profile.injectMethod === "paste") parts.push("粘贴");

    return parts.length > 0 ? parts.join(" · ") : "全部跟随全局设置";
  };

  return (
    <>
      <InspectorHeader
        title={(
          <Tooltip content="生效顺序：专属快捷键 > 前台软件匹配（自上而下）> 全局默认。方案内未修改的项自动跟随全局设置。">
            <span tabIndex={0} className="ui-help-label">听写方案</span>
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
                <span className="whitespace-nowrap">从预设创建</span>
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
                  aria-label="推荐听写方案预设"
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
              新建方案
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
              当前还没有听写方案。可点击右上角「新建方案」自定义，或试试以下预设模板：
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
                    添加预设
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
                FOLLOW_GLOBAL_ASR_OPTION,
                ...offeredAsrOptions,
              ];

              const llmSelected = profile.smartLlmProviderId
                ? llmModelValue(profile.smartLlmProviderId, profile.smartLlmModel ?? "")
                : "";
              const llmOptions: ModelPickerOption[] = [
                FOLLOW_GLOBAL_LLM_OPTION,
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

              const triggerSummary = [
                hasMatchers ? `${profile.matchers.length} 个软件` : "",
                keyLabel ? `${keyLabel}（${profile.triggerMode === "pressHold" ? "长按" : "单击"}）` : "",
              ].filter(Boolean).join(" + ") || "未配置触发";

              return (
                <div key={profile.id} id={`dictation-profile-${profile.id}`}>
                  <div className="-mx-2 flex min-h-[54px] items-center gap-2.5 rounded-[var(--radius-sm)] px-2 py-2 transition-colors hover:bg-[var(--color-row-hover)]">
                    <Checkbox
                      checked={profile.enabled}
                      onChange={(event) => update(profile.id, { enabled: event.target.checked })}
                      title={profile.enabled ? "已启用" : "已停用"}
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
                          {profile.name || "未命名方案"}
                        </span>
                        {keyLabel && (
                          <span className="inline-flex shrink-0 items-center rounded-[var(--radius-xs)] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--color-accent-text)]">
                            {keyLabel} · {profile.triggerMode === "pressHold" ? "长按" : "单击"}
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
                          <span className="shrink-0 text-[11px] text-[var(--color-warn)]">● 未配置触发方式</span>
                        )}
                      </span>
                      <span className="truncate text-[12px] text-[var(--color-fg-subtle)]">
                        {summarize(profile)}
                      </span>
                    </button>
                    <div className="flex flex-none items-center gap-0.5">
                      <IconButton
                        size="sm"
                        label="上移"
                        disabled={index === 0}
                        onClick={() => move(profile.id, -1)}
                      >
                        <ChevronUp className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                      </IconButton>
                      <IconButton
                        size="sm"
                        label="下移"
                        disabled={index === profiles.length - 1}
                        onClick={() => move(profile.id, 1)}
                      >
                        <ChevronDown className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                      </IconButton>
                      <IconButton
                        size="sm"
                        variant="dangerText"
                        label="删除听写方案"
                        onClick={() => void remove(profile)}
                      >
                        <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                      </IconButton>
                    </div>
                  </div>

                  <Reveal open={open} className="mx-0">
                    <div className="flex flex-col gap-3 pb-4 pl-[34px] pr-1 pt-1">
                      <Row label="方案名称">
                        <Input
                          className={ROW_CONTROL_W}
                          aria-label="方案名称"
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
                        title="触发方式"
                        summary={triggerSummary}
                        highlighted={hasTrigger}
                        open={sections.trigger}
                        onToggle={() => toggleSection(profile.id, "trigger")}
                      >
                        <div className="flex flex-col gap-2 py-1">
                          <RunningAppPicker
                            value=""
                            label="按前台软件自动生效"
                            placeholder="从运行中软件添加…"
                            hint="可添加多个进程名（大小写不敏感）；列表自上而下匹配第一条启用的方案。"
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
                                    aria-label={`移除 ${matcher}`}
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
                            label="专属快捷键"
                            hint="绑定后按该快捷键会直接触发本方案，优先级高于前台软件匹配。可与软件匹配同时启用。"
                            message={shortcutLimitReached ? (
                              <span role="status" className="text-[var(--color-warn)]">
                                最多支持 {MAX_DICTATION_SHORTCUT_PROFILES} 条方案同时绑定专属快捷键。
                              </span>
                            ) : undefined}
                          >
                            <div className="flex items-center gap-2">
                              {hasShortcut && (
                                <Tabs<ShortcutTriggerMode>
                                  variant="view"
                                  ariaLabel="快捷键触发方式"
                                  tabs={SHORTCUT_TRIGGER_TABS}
                                  active={profile.triggerMode}
                                  onChange={(mode) => update(profile.id, { triggerMode: mode })}
                                />
                              )}
                              <div className="w-40">
                                <ShortcutRecorder
                                  value={profile}
                                  disabled={shortcutLimitReached}
                                  ariaLabel={`${profile.name}的专属快捷键`}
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
                        title="模型与隐私"
                        summary={modelCount > 0 ? `已覆写 ${modelCount} 项` : "全部跟随全局"}
                        highlighted={modelCount > 0}
                        open={sections.model}
                        onToggle={() => toggleSection(profile.id, "model")}
                      >
                        <Row label="语音识别模型" hint="可为本方案单独指定本地离线或云端识别模型。">
                          <div className={ROW_CONTROL_W}>
                            <ModelPicker
                              value={asrSelected}
                              options={asrOptions}
                              panelLabel="选择方案语音识别模型"
                              onChange={(value) => update(profile.id, { asrModel: value || null })}
                            />
                          </div>
                        </Row>

                        <Row
                          label="智能润色模型"
                          hint="可指定本地 SayIt-Polish 档位或云端大模型；留空跟随全局智能模型。"
                          message={localTierDiffersFromGlobal ? (
                            <span role="status" className="text-[var(--color-warn)]">
                              与全局本地整理模型档位不同，触发该方案时会在说话期间自动切换加载。
                            </span>
                          ) : undefined}
                        >
                          <div className={ROW_CONTROL_W}>
                            <ModelPicker
                              value={llmSelected}
                              options={llmOptions}
                              fallbackLabel={llmFallbackLabel}
                              panelLabel="选择方案智能润色模型"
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
                                      notice: { kind: "polish-switch", modelLabel: online.label, contextLabel: "软件屏幕上下文" },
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
                          label="软件屏幕上下文"
                          hint="强制开启时会优先读取当前窗口内容（仍保护密码框等敏感窗口）；私密场景建议设为关闭。"
                        >
                          <Tabs<TriOverride>
                            variant="view"
                            ariaLabel="软件屏幕上下文"
                            tabs={TRI_TABS}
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
                                    notice: { kind: "polish-toggle", modelLabel: online.label, contextLabel: "软件屏幕上下文" },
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
                            label="屏幕内容脱敏"
                            hint="屏幕文字交给模型前自动遮蔽 API 密钥、手机号、证件号与银行卡号。"
                          >
                            <Tabs<TriOverride>
                              variant="view"
                              ariaLabel="屏幕内容脱敏"
                              tabs={TRI_TABS}
                              active={triValue(profile.activeAppContextRedactionEnabled)}
                              onChange={(value) =>
                                update(profile.id, { activeAppContextRedactionEnabled: parseTri(value) })
                              }
                            />
                          </Row>
                        </Reveal>

                        <div className="flex flex-col gap-1.5 py-2">
                          <Tooltip content={`可选短文本（最多 ${MAX_PROFILE_CONTEXT_NOTE_CHARS} 字），自动拼入本次上下文供模型参考。`}>
                            <span tabIndex={0} className="ui-help-label w-fit text-[13.5px] text-[var(--color-fg)]">
                              补充背景与术语说明
                            </span>
                          </Tooltip>
                          <textarea
                            rows={2}
                            maxLength={MAX_PROFILE_CONTEXT_NOTE_CHARS}
                            aria-label="补充背景与术语说明"
                            placeholder="例如：当前为正式邮件沟通，保留项目专有名词缩写…"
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
                        title="整理与输出"
                        summary={outputCount > 0 ? `已覆写 ${outputCount} 项` : "全部跟随全局"}
                        highlighted={outputCount > 0}
                        open={sections.output}
                        onToggle={() => toggleSection(profile.id, "output")}
                      >
                        <Row label="处理模式">
                          <Select
                            className={ROW_CONTROL_W}
                            aria-label="处理模式"
                            value={profile.processingMode}
                            onChange={(event) =>
                              update(profile.id, {
                                processingMode: event.target.value as ProfileProcessingMode,
                              })
                            }
                          >
                            {PROCESSING_MODES.map((item) => (
                              <option key={item.value} value={item.value}>{item.label}</option>
                            ))}
                          </Select>
                        </Row>

                        <Reveal open={!smartSkipped} className="mx-0">
                          <Row label="整理程度" hint="仅对内置润色模板和本地整理模型生效。">
                            <Tabs<PolishLevelChoice>
                              variant="view"
                              ariaLabel="整理程度"
                              tabs={POLISH_LEVEL_TABS}
                              active={profile.polishLevel ?? "inherit"}
                              onChange={(value) =>
                                update(profile.id, { polishLevel: value === "inherit" ? null : value })
                              }
                            />
                          </Row>

                          <Row
                            label="提示词模板"
                            message={localTemplateConflict ? (
                              <span role="alert" className="text-[var(--color-err)]">
                                本地 SayIt-Polish 模型仅支持内置润色模板；使用该模板请在「模型与隐私」中切为云端大模型。
                              </span>
                            ) : undefined}
                          >
                            <Select
                              className={ROW_CONTROL_W}
                              aria-label="提示词模板"
                              value={profile.smartTemplateId ?? ""}
                              onChange={(event) =>
                                update(profile.id, { smartTemplateId: event.target.value || null })
                              }
                            >
                              <option value="">跟随全局模板</option>
                              {prefs.smartTemplates.map((template) => (
                                <option key={template.id} value={template.id}>{template.name}</option>
                              ))}
                            </Select>
                          </Row>

                          <Row label="智能处理时机">
                            <Select
                              className={ROW_CONTROL_W}
                              aria-label="智能处理时机"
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
                                跟随全局（{prefs.smartProcessingMinChars === 0
                                  ? "每次语音输入"
                                  : `达到 ${prefs.smartProcessingMinChars} 字符`}）
                              </option>
                              <option value="always">每次语音输入</option>
                              <option value="minimum">达到指定长度</option>
                            </Select>
                          </Row>

                          <Reveal open={triggerMode === "minimum"} className="mx-0">
                            <Row label="最少文本长度">
                              <NumberInput
                                className="w-32"
                                aria-label="最少文本长度"
                                min={1}
                                max={MAX_SMART_PROCESSING_MIN_CHARS}
                                step={10}
                                value={profile.smartProcessingMinChars || DEFAULT_SMART_PROCESSING_MIN_CHARS}
                                onValueChange={(value) => update(profile.id, { smartProcessingMinChars: value })}
                              />
                            </Row>
                          </Reveal>

                          <Row
                            label="自动识别意图"
                            hint="设为关闭时强制仅做听写，不会触发选区改写、查词或提问。"
                          >
                            <Tabs<TriOverride>
                              variant="view"
                              ariaLabel="自动识别意图"
                              tabs={TRI_TABS}
                              active={triValue(profile.autoIntentEnabled)}
                              onChange={(value) => update(profile.id, { autoIntentEnabled: parseTri(value) })}
                            />
                          </Row>
                        </Reveal>

                        <Row label="文字输入方式">
                          <Tabs<InjectMethodChoice>
                            variant="view"
                            ariaLabel="文字输入方式"
                            tabs={INJECT_TABS}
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
