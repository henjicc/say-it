import { memo, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { createPortal } from "react-dom";
import { formatLocaleDateTime, useI18n, type Locale, type MessageKey } from "@/i18n";
import { isImeComposing } from "@/lib/ime";
import {
  closestCenter,
  defaultDropAnimationSideEffects,
  DndContext,
  DragOverlay,
  KeyboardSensor,
  PointerSensor,
  useSensor,
  useSensors,
  type DragEndEvent,
  type DragStartEvent,
  type DropAnimation,
  type Modifier,
} from "@dnd-kit/core";
import {
  arrayMove,
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import {
  ArchiveRestore,
  Copy,
  GripVertical,
  Plus,
  RotateCcw,
  Trash2,
} from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Tabs } from "@/components/ui/Tabs";
import { LOCAL_POLISH_TEMPLATES } from "@/features/onboarding/setup";
import { cn } from "@/lib/cn";
import {
  GLOBAL_CONTEXT_PLACEHOLDER,
  HOTWORDS_PLACEHOLDER,
} from "@/store/useCustomizationStore";
import {
  ACTIVE_APP_CONTEXT_PLACEHOLDER,
  APP_SCENE_PLACEHOLDER,
  MAX_SMART_TEXT_TEMPLATES,
  SMART_TEXT_PLACEHOLDER,
  canonicalizeSmartTemplateDraft,
  defaultSmartTextTemplates,
  displaySmartTemplateName,
  displaySmartTemplatePrompt,
  isBuiltinSmartTemplateDirty,
  useDictPrefs,
  type DeletedSmartTextTemplate,
  type SmartTextTemplate,
} from "@/store/useDictPrefs";
import { useProviderStore } from "@/store/useProviderStore";
import { resolveThemeTone, useThemeStore } from "@/store/useThemeStore";

type ManagerTab = "templates" | "trash";
type Notice = { tone: "ok" | "err"; text: string };

interface PlaceholderMeta {
  token: string;
  labelKey: MessageKey;
  lightColor: string;
  darkColor: string;
}

const PLACEHOLDERS: readonly PlaceholderMeta[] = [
  { token: SMART_TEXT_PLACEHOLDER, labelKey: "dictation.smartTemplate.placeholder.text", lightColor: "#2563EB", darkColor: "#60A5FA" },
  { token: ACTIVE_APP_CONTEXT_PLACEHOLDER, labelKey: "dictation.smartTemplate.placeholder.appContext", lightColor: "#059669", darkColor: "#34D399" },
  { token: GLOBAL_CONTEXT_PLACEHOLDER, labelKey: "dictation.smartTemplate.placeholder.globalContext", lightColor: "#7C3AED", darkColor: "#A78BFA" },
  { token: HOTWORDS_PLACEHOLDER, labelKey: "dictation.smartTemplate.placeholder.hotwords", lightColor: "#D97706", darkColor: "#FBBF24" },
  { token: APP_SCENE_PLACEHOLDER, labelKey: "dictation.smartTemplate.placeholder.appScene", lightColor: "#0891B2", darkColor: "#22D3EE" },
];

const PLACEHOLDER_MAP = new Map<string, PlaceholderMeta>(
  PLACEHOLDERS.map((item) => [item.token, item]),
);

const PLACEHOLDER_REGEX = new RegExp(
  `(${PLACEHOLDERS.map((item) => item.token.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|")})`,
  "g",
);

function placeholderColor(meta: PlaceholderMeta, dark: boolean): string {
  return dark ? meta.darkColor : meta.lightColor;
}

/** 拆出占位符分段渲染，保持字宽与原始文本完全一致（不加横向 padding/加粗），避免与光标错位。 */
function renderHighlightedPrompt(text: string, dark: boolean) {
  const parts = text.split(PLACEHOLDER_REGEX);
  return (
    <>
      {parts.map((part, index) => {
        const meta = PLACEHOLDER_MAP.get(part);
        if (!meta) return <span key={index}>{part}</span>;
        const color = placeholderColor(meta, dark);
        return (
          <mark
            key={index}
            style={{
              color,
              backgroundColor: `color-mix(in srgb, ${color} ${dark ? "18%" : "12%"}, transparent)`,
            }}
            className="rounded-[4px]"
          >
            {part}
          </mark>
        );
      })}
      {text.endsWith("\n") ? "\u200b" : null}
    </>
  );
}

const DELETED_AT_OPTIONS: Intl.DateTimeFormatOptions = {
  month: "numeric",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
};

function formatDeletedAt(timestamp: number, locale: Locale, fallback: string): string {
  return Number.isFinite(timestamp)
    ? formatLocaleDateTime(new Date(timestamp), DELETED_AT_OPTIONS, locale)
    : fallback;
}

const restrictToVerticalAxis: Modifier = ({ transform }) => ({
  ...transform,
  x: 0,
});

const sortableModifiers = [restrictToVerticalAxis];

const templateDropAnimation: DropAnimation = {
  duration: 200,
  easing: "cubic-bezier(0.22, 1, 0.36, 1)",
  sideEffects: defaultDropAnimationSideEffects({
    styles: { active: { opacity: "0" } },
  }),
};

const SortableTemplateItem = memo(function SortableTemplateItem({
  template,
  displayName,
  selected,
  isCurrent,
  disabled,
  dragAriaLabel,
  unnamedLabel,
  currentLabel,
  onSelect,
}: {
  template: SmartTextTemplate;
  displayName: string;
  selected: boolean;
  isCurrent: boolean;
  disabled: boolean;
  dragAriaLabel: string;
  unnamedLabel: string;
  currentLabel: string;
  onSelect: (id: string) => void;
}) {
  const {
    attributes,
    listeners,
    setActivatorNodeRef,
    setNodeRef,
    transform,
    transition,
    isDragging,
  } = useSortable({ id: template.id, disabled });

  const style: CSSProperties = {
    transform: CSS.Transform.toString(transform),
    transition,
    zIndex: isDragging ? 2 : undefined,
  };

  return (
    <div
      ref={setNodeRef}
      style={style}
      onClick={() => onSelect(template.id)}
      role="button"
      tabIndex={0}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          onSelect(template.id);
        }
      }}
      className={cn(
        "flex items-center gap-1.5 rounded-[var(--radius-md)] px-2 py-2 text-[13px] transition-colors cursor-pointer",
        selected
          ? "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)] font-medium"
          : "text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]",
        isDragging && "opacity-25",
      )}
    >
      <button
        ref={setActivatorNodeRef}
        type="button"
        disabled={disabled}
        {...attributes}
        {...listeners}
        aria-label={dragAriaLabel}
        onClick={(event) => event.stopPropagation()}
        className={cn(
          "flex h-6 w-5 shrink-0 touch-none items-center justify-center rounded",
          selected
            ? "text-[var(--color-accent-control-contrast)]/80"
            : "text-[var(--color-fg-faint)] hover:text-[var(--color-fg-muted)]",
          isDragging ? "cursor-grabbing" : "cursor-grab",
        )}
      >
        <GripVertical className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
      </button>
      <span className="min-w-0 flex-1 truncate">{displayName || unnamedLabel}</span>
      {isCurrent && (
        <span
          className={cn(
            "shrink-0 rounded-[var(--radius-xs)] px-1.5 py-0.5 text-[11px]",
            selected
              ? "bg-white/20 text-[var(--color-accent-control-contrast)]"
              : "bg-[var(--accent-soft-strong)] text-[var(--color-accent-text)]",
          )}
        >
          {currentLabel}
        </span>
      )}
    </div>
  );
});

export function SmartTemplateManager({
  open,
  onClose,
  onNotice,
}: {
  open: boolean;
  onClose: () => void;
  onNotice?: (notice: Notice) => void;
}) {
  const { t, locale } = useI18n();
  const prefs = useDictPrefs((state) => state.prefs);
  const patch = useDictPrefs((state) => state.patch);
  const profiles = useProviderStore((state) => state.profiles);
  const isDark = useThemeStore((state) => resolveThemeTone(state.theme.tone, state.systemTone) === "dark");
  const templates = prefs.smartTemplates;
  const trash = prefs.smartTemplateTrash;

  const [tab, setTab] = useState<ManagerTab>("templates");
  const [orderedTemplates, setOrderedTemplates] = useState(templates);
  const [selectedId, setSelectedId] = useState(() => prefs.smartTemplateId || templates[0]?.id || "");
  const [selectedTrashId, setSelectedTrashId] = useState("");
  const [draftName, setDraftName] = useState("");
  const [draftPrompt, setDraftPrompt] = useState("");
  const [activeSortId, setActiveSortId] = useState("");
  const [pendingDelete, setPendingDelete] = useState<SmartTextTemplate>();
  const [pendingPurge, setPendingPurge] = useState<DeletedSmartTextTemplate>();
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice>();

  const draftIdRef = useRef("");
  const prevLocaleRef = useRef(locale);
  const promptRef = useRef<HTMLTextAreaElement>(null);
  const backdropRef = useRef<HTMLDivElement>(null);
  const titleRef = useRef<HTMLInputElement>(null);

  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 5 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );

  const defaultMap = useMemo(
    () => new Map(defaultSmartTextTemplates().map((item) => [item.id, item])),
    [],
  );

  const missingDefaults = useMemo(
    () => defaultSmartTextTemplates().filter((item) => !templates.some((cur) => cur.id === item.id)),
    [templates],
  );

  const usingLocalPolish = useMemo(
    () => profiles.some(
      (profile) => profile.enabled && profile.id === prefs.smartLlmProviderId && profile.capabilities.includes("polish"),
    ),
    [profiles, prefs.smartLlmProviderId],
  );

  useEffect(() => setOrderedTemplates(templates), [templates]);

  // 打开弹窗时定位到当前使用中的模板
  useEffect(() => {
    if (!open) {
      setNotice(undefined);
      setPendingDelete(undefined);
      setPendingPurge(undefined);
      setActiveSortId("");
      return;
    }
    setTab("templates");
    const initial = templates.find((item) => item.id === prefs.smartTemplateId) ?? templates[0];
    if (initial) {
      setSelectedId(initial.id);
      draftIdRef.current = initial.id;
      setDraftName(displaySmartTemplateName(initial, locale));
      setDraftPrompt(displaySmartTemplatePrompt(initial, locale));
    }
    setSelectedTrashId(trash[0]?.recoveryId ?? "");
  }, [open]);

  // 选中模板变更或模板列表变化时同步草稿
  const selectedTemplate = useMemo(
    () => templates.find((item) => item.id === selectedId) ?? templates[0],
    [selectedId, templates],
  );

  useEffect(() => {
    if (!open || !selectedTemplate) return;
    if (draftIdRef.current === selectedTemplate.id) return;
    draftIdRef.current = selectedTemplate.id;
    setSelectedId(selectedTemplate.id);
    setDraftName(displaySmartTemplateName(selectedTemplate, locale));
    setDraftPrompt(displaySmartTemplatePrompt(selectedTemplate, locale));
  }, [open, selectedTemplate, locale]);

  // 弹窗打开期间切换语言时，若草稿未偏离旧语言展示值，同步切换到新语言的内置文案。
  useEffect(() => {
    const prevLocale = prevLocaleRef.current;
    prevLocaleRef.current = locale;
    if (!open || !selectedTemplate || prevLocale === locale) return;
    setDraftName((current) =>
      current === displaySmartTemplateName(selectedTemplate, prevLocale)
        ? displaySmartTemplateName(selectedTemplate, locale)
        : current,
    );
    setDraftPrompt((current) =>
      current === displaySmartTemplatePrompt(selectedTemplate, prevLocale)
        ? displaySmartTemplatePrompt(selectedTemplate, locale)
        : current,
    );
  }, [locale, open, selectedTemplate]);

  const selectedTrash = useMemo(
    () => trash.find((entry) => entry.recoveryId === selectedTrashId) ?? trash[0],
    [selectedTrashId, trash],
  );

  const report = (next: Notice, share = false) => {
    setNotice(next);
    if (share) onNotice?.(next);
  };

  const commitDraft = async (overrides?: { name?: string; prompt?: string }) => {
    const id = draftIdRef.current;
    if (!id) return;
    const currentPrefs = useDictPrefs.getState().prefs;
    const target = currentPrefs.smartTemplates.find((item) => item.id === id);
    if (!target) return;
    const displayedName = displaySmartTemplateName(target, locale);
    const displayedPrompt = displaySmartTemplatePrompt(target, locale);
    const nextDisplayName = (overrides?.name ?? draftName).trim() || displayedName;
    const nextDisplayPrompt = overrides?.prompt ?? draftPrompt;
    if (nextDisplayName === displayedName && nextDisplayPrompt === displayedPrompt) return;
    setDraftName(nextDisplayName);
    const canonical = canonicalizeSmartTemplateDraft(id, nextDisplayName, nextDisplayPrompt, locale);
    if (canonical.name === target.name && canonical.prompt === target.prompt) return;
    try {
      await patch({
        smartTemplates: currentPrefs.smartTemplates.map((item) =>
          item.id === id ? { ...item, name: canonical.name, prompt: canonical.prompt } : item,
        ),
      });
    } catch (error) {
      report({ tone: "err", text: t("dictation.common.saveFailed", { error: String(error) }) });
    }
  };

  const selectTemplate = async (nextId: string) => {
    if (nextId === selectedId) return;
    await commitDraft();
    setNotice(undefined);
    const next = useDictPrefs.getState().prefs.smartTemplates.find((item) => item.id === nextId);
    if (!next) return;
    draftIdRef.current = next.id;
    setSelectedId(next.id);
    setDraftName(displaySmartTemplateName(next, locale));
    setDraftPrompt(displaySmartTemplatePrompt(next, locale));
  };

  const handleClose = async () => {
    await commitDraft();
    onClose();
  };

  const addTemplate = async () => {
    await commitDraft();
    if (templates.length >= MAX_SMART_TEXT_TEMPLATES) {
      report({ tone: "err", text: t("dictation.smartTemplate.maxLimit", { max: MAX_SMART_TEXT_TEMPLATES }) });
      return;
    }
    const created: SmartTextTemplate = {
      id: crypto.randomUUID(),
      name: t("dictation.smartTemplate.newName"),
      prompt: t("dictation.smartTemplate.newPrompt", { text: SMART_TEXT_PLACEHOLDER }),
    };
    setBusy(true);
    setNotice(undefined);
    try {
      const current = useDictPrefs.getState().prefs.smartTemplates;
      await patch({ smartTemplates: [...current, created] });
      setTab("templates");
      draftIdRef.current = created.id;
      setSelectedId(created.id);
      setDraftName(created.name);
      setDraftPrompt(created.prompt);
      requestAnimationFrame(() => {
        titleRef.current?.focus();
        titleRef.current?.select();
      });
    } catch (error) {
      report({ tone: "err", text: t("dictation.smartTemplate.createFailed", { error: String(error) }) });
    } finally {
      setBusy(false);
    }
  };

  const duplicateSelected = async () => {
    await commitDraft();
    if (!selectedTemplate) return;
    if (templates.length >= MAX_SMART_TEXT_TEMPLATES) {
      report({ tone: "err", text: t("dictation.smartTemplate.maxLimit", { max: MAX_SMART_TEXT_TEMPLATES }) });
      return;
    }
    const current = useDictPrefs.getState().prefs.smartTemplates;
    const index = current.findIndex((item) => item.id === selectedTemplate.id);
    const copy: SmartTextTemplate = {
      id: crypto.randomUUID(),
      name: t("dictation.smartTemplate.copySuffix", { name: displaySmartTemplateName(selectedTemplate, locale) }),
      prompt: displaySmartTemplatePrompt(selectedTemplate, locale),
    };
    const next = [...current];
    next.splice(index >= 0 ? index + 1 : next.length, 0, copy);
    setBusy(true);
    setNotice(undefined);
    try {
      await patch({ smartTemplates: next });
      draftIdRef.current = copy.id;
      setSelectedId(copy.id);
      setDraftName(copy.name);
      setDraftPrompt(copy.prompt);
    } catch (error) {
      report({ tone: "err", text: t("dictation.smartTemplate.duplicateFailed", { error: String(error) }) });
    } finally {
      setBusy(false);
    }
  };

  const setActiveTemplate = async (id: string) => {
    await commitDraft();
    try {
      await patch({ smartTemplateId: id });
    } catch (error) {
      report({ tone: "err", text: t("dictation.smartTemplate.switchFailed", { error: String(error) }) });
    }
  };

  const resetBuiltin = async () => {
    if (!selectedTemplate) return;
    const orig = defaultMap.get(selectedTemplate.id);
    if (!orig) return;
    const nextDisplayName = displaySmartTemplateName(orig, locale);
    const nextDisplayPrompt = displaySmartTemplatePrompt(orig, locale);
    setDraftName(nextDisplayName);
    setDraftPrompt(nextDisplayPrompt);
    const currentPrefs = useDictPrefs.getState().prefs;
    try {
      await patch({
        smartTemplates: currentPrefs.smartTemplates.map((item) =>
          item.id === orig.id ? { ...item, name: orig.name, prompt: orig.prompt } : item,
        ),
      });
      report({ tone: "ok", text: t("dictation.smartTemplate.resetDone") });
    } catch (error) {
      report({ tone: "err", text: t("dictation.common.saveFailed", { error: String(error) }) });
    }
  };

  const confirmDeleteTemplate = async () => {
    if (!pendingDelete) return;
    const currentPrefs = useDictPrefs.getState().prefs;
    const remaining = currentPrefs.smartTemplates.filter((item) => item.id !== pendingDelete.id);
    if (remaining.length === 0) {
      setPendingDelete(undefined);
      report({ tone: "err", text: t("dictation.smartTemplate.keepAtLeastOne") });
      return;
    }
    const deletedIndex = currentPrefs.smartTemplates.findIndex((item) => item.id === pendingDelete.id);
    const nextTarget = remaining[Math.min(Math.max(deletedIndex, 0), remaining.length - 1)] ?? remaining[0];
    const deletedEntry: DeletedSmartTextTemplate = {
      recoveryId: crypto.randomUUID(),
      template: { ...pendingDelete },
      deletedAt: Date.now(),
    };
    const deletedName = displaySmartTemplateName(pendingDelete, locale);
    setBusy(true);
    setNotice(undefined);
    try {
      await patch({
        smartTemplates: remaining,
        smartTemplateId: currentPrefs.smartTemplateId === pendingDelete.id ? nextTarget.id : currentPrefs.smartTemplateId,
        smartTemplateTrash: [deletedEntry, ...currentPrefs.smartTemplateTrash].slice(0, MAX_SMART_TEXT_TEMPLATES),
      });
      draftIdRef.current = nextTarget.id;
      setSelectedId(nextTarget.id);
      setDraftName(displaySmartTemplateName(nextTarget, locale));
      setDraftPrompt(displaySmartTemplatePrompt(nextTarget, locale));
      setSelectedTrashId(deletedEntry.recoveryId);
      setPendingDelete(undefined);
      report({ tone: "ok", text: t("dictation.smartTemplate.movedToTrash", { name: deletedName }) }, true);
    } catch (error) {
      report({ tone: "err", text: t("dictation.smartTemplate.deleteFailed", { error: String(error) }) });
    } finally {
      setBusy(false);
    }
  };

  const restoreTrashEntry = async (entry: DeletedSmartTextTemplate) => {
    const currentPrefs = useDictPrefs.getState().prefs;
    if (currentPrefs.smartTemplates.length >= MAX_SMART_TEXT_TEMPLATES) {
      report({ tone: "err", text: t("dictation.smartTemplate.maxLimit", { max: MAX_SMART_TEXT_TEMPLATES }) });
      return;
    }
    const idUsed = currentPrefs.smartTemplates.some((item) => item.id === entry.template.id);
    const restored: SmartTextTemplate = idUsed
      ? {
          ...entry.template,
          id: crypto.randomUUID(),
          name: t("dictation.smartTemplate.restoredSuffix", { name: displaySmartTemplateName(entry.template, locale) }),
        }
      : { ...entry.template };
    const restoredName = displaySmartTemplateName(restored, locale);
    setBusy(true);
    setNotice(undefined);
    try {
      await patch({
        smartTemplates: [...currentPrefs.smartTemplates, restored],
        smartTemplateTrash: currentPrefs.smartTemplateTrash.filter((item) => item.recoveryId !== entry.recoveryId),
      });
      setTab("templates");
      draftIdRef.current = restored.id;
      setSelectedId(restored.id);
      setDraftName(restoredName);
      setDraftPrompt(displaySmartTemplatePrompt(restored, locale));
      report({ tone: "ok", text: t("dictation.smartTemplate.restored", { name: restoredName }) }, true);
    } catch (error) {
      report({ tone: "err", text: t("dictation.smartTemplate.restoreFailed", { error: String(error) }) });
    } finally {
      setBusy(false);
    }
  };

  const confirmPurgeTrash = async () => {
    if (!pendingPurge) return;
    const currentPrefs = useDictPrefs.getState().prefs;
    const nextTrash = currentPrefs.smartTemplateTrash.filter(
      (item) => item.recoveryId !== pendingPurge.recoveryId,
    );
    setBusy(true);
    try {
      await patch({ smartTemplateTrash: nextTrash });
      setSelectedTrashId(nextTrash[0]?.recoveryId ?? "");
      setPendingPurge(undefined);
    } catch (error) {
      report({ tone: "err", text: t("dictation.smartTemplate.purgeFailed", { error: String(error) }) });
    } finally {
      setBusy(false);
    }
  };

  const restoreMissingDefaults = async () => {
    if (missingDefaults.length === 0) return;
    const current = useDictPrefs.getState().prefs.smartTemplates;
    if (current.length + missingDefaults.length > MAX_SMART_TEXT_TEMPLATES) {
      report({ tone: "err", text: t("dictation.smartTemplate.maxLimit", { max: MAX_SMART_TEXT_TEMPLATES }) });
      return;
    }
    setBusy(true);
    try {
      await patch({ smartTemplates: [...current, ...missingDefaults] });
      report({ tone: "ok", text: t("dictation.smartTemplate.restoredDefaults", { count: missingDefaults.length }) });
    } catch (error) {
      report({ tone: "err", text: t("dictation.smartTemplate.restoreDefaultsFailed", { error: String(error) }) });
    } finally {
      setBusy(false);
    }
  };

  const insertPlaceholder = (token: string) => {
    const textarea = promptRef.current;
    const start = textarea?.selectionStart ?? draftPrompt.length;
    const end = textarea?.selectionEnd ?? draftPrompt.length;
    const next = `${draftPrompt.slice(0, start)}${token}${draftPrompt.slice(end)}`;
    setDraftPrompt(next);
    void commitDraft({ prompt: next });
    requestAnimationFrame(() => {
      if (!textarea) return;
      textarea.focus();
      const pos = start + token.length;
      textarea.setSelectionRange(pos, pos);
    });
  };

  const onDragStart = (event: DragStartEvent) => {
    setActiveSortId(String(event.active.id));
  };

  const onDragEnd = (event: DragEndEvent) => {
    const { active, over } = event;
    setActiveSortId("");
    if (!over || active.id === over.id) return;
    const from = orderedTemplates.findIndex((item) => item.id === active.id);
    const to = orderedTemplates.findIndex((item) => item.id === over.id);
    if (from < 0 || to < 0) return;
    const reordered = arrayMove(orderedTemplates, from, to);
    setOrderedTemplates(reordered);
    void patch({ smartTemplates: reordered }).catch((error) => {
      setOrderedTemplates(templates);
      report({ tone: "err", text: t("dictation.smartTemplate.reorderFailed", { error: String(error) }) });
    });
  };

  const activeSortTemplate = orderedTemplates.find((item) => item.id === activeSortId);
  const builtinDirty = Boolean(
    selectedTemplate && isBuiltinSmartTemplateDirty(selectedTemplate.id, draftName, draftPrompt, locale),
  );
  const missingTextToken = Boolean(selectedTemplate && !draftPrompt.includes(SMART_TEXT_PLACEHOLDER));
  const unknownTimeLabel = t("dictation.smartTemplate.unknownTime");

  return (
    <>
      <Modal
        open={open}
        onClose={() => void handleClose()}
        title={t("dictation.smartTemplate.modalTitle")}
        padded={false}
        className="h-[82vh] w-[86vw] max-w-[980px]"
        bodyClassName="flex flex-col overflow-hidden"
      >
        {/* 顶部栏 */}
        <div className="flex items-center justify-between gap-3 border-b border-[var(--color-line)] px-5 py-2.5">
          <Tabs<ManagerTab>
            variant="view"
            ariaLabel={t("dictation.smartTemplate.tabsAria")}
            tabs={[
              { key: "templates", label: t("dictation.smartTemplate.tabTemplates", { count: templates.length }) },
              {
                key: "trash",
                label: trash.length > 0
                  ? t("dictation.smartTemplate.tabTrashCount", { count: trash.length })
                  : t("dictation.smartTemplate.tabTrash"),
              },
            ]}
            active={tab}
            onChange={(nextTab) => {
              void commitDraft();
              setTab(nextTab);
              setNotice(undefined);
            }}
          />
          <div className="flex items-center gap-2">
            {missingDefaults.length > 0 && (
              <Button variant="text" size="sm" disabled={busy} onClick={() => void restoreMissingDefaults()}>
                <RotateCcw className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                {t("dictation.smartTemplate.restoreMissing")}
              </Button>
            )}
            <Button
              variant="primary"
              size="sm"
              disabled={busy || templates.length >= MAX_SMART_TEXT_TEMPLATES}
              onClick={() => void addTemplate()}
            >
              <Plus className="h-3.5 w-3.5" strokeWidth={2} aria-hidden />
              {t("dictation.smartTemplate.newTemplate")}
            </Button>
          </div>
        </div>

        {/* 双栏内容区 */}
        <div className="grid min-h-0 flex-1 grid-cols-[232px_1fr]">
          {/* 左侧列表 */}
          <div className="flex min-h-0 flex-col border-r border-[var(--color-line)] bg-[var(--color-bg-content)]/50 p-2">
            {tab === "templates" ? (
              <div className="min-h-0 flex-1 space-y-1 overflow-y-auto">
                <DndContext
                  sensors={sensors}
                  collisionDetection={closestCenter}
                  modifiers={sortableModifiers}
                  onDragStart={onDragStart}
                  onDragEnd={onDragEnd}
                  onDragCancel={() => setActiveSortId("")}
                >
                  <SortableContext
                    items={orderedTemplates.map((item) => item.id)}
                    strategy={verticalListSortingStrategy}
                  >
                    {orderedTemplates.map((template) => {
                      const displayName = displaySmartTemplateName(template, locale);
                      return (
                        <SortableTemplateItem
                          key={template.id}
                          template={template}
                          displayName={displayName}
                          selected={template.id === selectedTemplate?.id}
                          isCurrent={template.id === prefs.smartTemplateId}
                          disabled={busy}
                          dragAriaLabel={t("dictation.smartTemplate.dragAria", { name: displayName })}
                          unnamedLabel={t("dictation.smartTemplate.unnamed")}
                          currentLabel={t("dictation.smartTemplate.currentBadge")}
                          onSelect={(id) => void selectTemplate(id)}
                        />
                      );
                    })}
                  </SortableContext>
                  {typeof document !== "undefined" && createPortal(
                    <DragOverlay dropAnimation={templateDropAnimation}>
                      {activeSortTemplate ? (
                        <div className="flex items-center gap-1.5 rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] px-2 py-2 text-[13px] shadow-[var(--shadow-popover)]">
                          <GripVertical className="h-3.5 w-3.5 text-[var(--color-fg-muted)]" strokeWidth={1.8} />
                          <span className="truncate">{displaySmartTemplateName(activeSortTemplate, locale)}</span>
                        </div>
                      ) : null}
                    </DragOverlay>,
                    document.body,
                  )}
                </DndContext>
              </div>
            ) : (
              <div className="min-h-0 flex-1 space-y-1 overflow-y-auto">
                {trash.length === 0 ? (
                  <div className="py-12 text-center text-xs text-[var(--color-fg-faint)]">
                    {t("dictation.smartTemplate.trashEmpty")}
                  </div>
                ) : (
                  trash.map((entry) => {
                    const selected = entry.recoveryId === selectedTrash?.recoveryId;
                    return (
                      <button
                        key={entry.recoveryId}
                        type="button"
                        onClick={() => setSelectedTrashId(entry.recoveryId)}
                        className={cn(
                          "w-full rounded-[var(--radius-md)] px-2.5 py-2 text-left transition-colors",
                          selected
                            ? "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)]"
                            : "text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]",
                        )}
                      >
                        <div className="truncate text-[13px] font-medium">
                          {displaySmartTemplateName(entry.template, locale)}
                        </div>
                        <div
                          className={cn(
                            "text-[11px]",
                            selected ? "opacity-80" : "text-[var(--color-fg-subtle)]",
                          )}
                        >
                          {formatDeletedAt(entry.deletedAt, locale, unknownTimeLabel)}
                        </div>
                      </button>
                    );
                  })
                )}
              </div>
            )}
          </div>

          {/* 右侧编辑 / 预览区 */}
          <div className="flex min-h-0 flex-col p-4">
            {tab === "templates" && selectedTemplate ? (
              <>
                <div className="flex items-center gap-2 pb-3">
                  <Input
                    ref={titleRef}
                    value={draftName}
                    maxLength={80}
                    aria-label={t("dictation.smartTemplate.nameAria")}
                    placeholder={t("dictation.smartTemplate.namePlaceholder")}
                    className="flex-1 font-medium"
                    onChange={(event) => setDraftName(event.target.value)}
                    onBlur={() => void commitDraft()}
                    onKeyDown={(event) => {
                      if (event.key === "Enter" && !isImeComposing(event)) event.currentTarget.blur();
                    }}
                  />
                  {selectedTemplate.id !== prefs.smartTemplateId && (
                    <Button size="sm" disabled={busy} onClick={() => void setActiveTemplate(selectedTemplate.id)}>
                      {t("dictation.smartTemplate.setCurrent")}
                    </Button>
                  )}
                  <Button variant="text" size="sm" disabled={busy} onClick={() => void duplicateSelected()}>
                    <Copy className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                    {t("dictation.smartTemplate.duplicate")}
                  </Button>
                  {builtinDirty && (
                    <Button variant="text" size="sm" disabled={busy} onClick={() => void resetBuiltin()}>
                      <RotateCcw className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                      {t("dictation.smartTemplate.resetDefault")}
                    </Button>
                  )}
                  <Button
                    variant="dangerText"
                    size="sm"
                    disabled={busy || templates.length <= 1}
                    title={templates.length <= 1 ? t("dictation.smartTemplate.keepAtLeastOne") : undefined}
                    onClick={() => setPendingDelete(selectedTemplate)}
                  >
                    <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                    {t("dictation.common.delete")}
                  </Button>
                </div>

                {usingLocalPolish && !LOCAL_POLISH_TEMPLATES.includes(selectedTemplate.id) && (
                  <div className="mb-2.5 text-xs text-[var(--color-warn)]">
                    {t("dictation.smartTemplate.localPolishNotice")}
                  </div>
                )}

                <div className="mb-2 flex flex-wrap items-center gap-1.5">
                  {PLACEHOLDERS.map((item) => {
                    const color = placeholderColor(item, isDark);
                    return (
                      <Button
                        key={item.token}
                        size="sm"
                        title={t("dictation.smartTemplate.insertPlaceholder", { token: item.token })}
                        onClick={() => insertPlaceholder(item.token)}
                      >
                        <span
                          className="h-2 w-2 shrink-0 rounded-full"
                          style={{ backgroundColor: color }}
                          aria-hidden
                        />
                        {t(item.labelKey)}
                      </Button>
                    );
                  })}
                </div>

                <div className="relative min-h-0 flex-1 overflow-hidden rounded-[var(--radius-sm)] border border-[var(--color-line-strong)] bg-[var(--color-surface)] shadow-[var(--shadow-sm)] transition-all duration-[var(--dur-fast)] focus-within:border-[var(--color-accent)] focus-within:ring-[3px] focus-within:ring-[var(--accent-soft)]">
                  <div
                    ref={backdropRef}
                    aria-hidden
                    className="pointer-events-none absolute inset-0 overflow-hidden whitespace-pre-wrap break-words px-3 py-2 text-[13px] leading-relaxed text-[var(--color-fg)]"
                  >
                    {renderHighlightedPrompt(draftPrompt, isDark)}
                  </div>
                  <textarea
                    ref={promptRef}
                    aria-label={t("dictation.smartTemplate.promptAria")}
                    value={draftPrompt}
                    spellCheck={false}
                    onScroll={(event) => {
                      if (!backdropRef.current) return;
                      backdropRef.current.scrollTop = event.currentTarget.scrollTop;
                      backdropRef.current.scrollLeft = event.currentTarget.scrollLeft;
                    }}
                    onChange={(event) => setDraftPrompt(event.target.value)}
                    onBlur={() => void commitDraft()}
                    className="relative z-[1] h-full w-full resize-none bg-transparent px-3 py-2 text-[13px] leading-relaxed text-transparent caret-[var(--color-fg)] selection:bg-[var(--accent-soft-strong)] focus:outline-none"
                  />
                </div>

                {(missingTextToken || notice) && (
                  <div className="mt-2 flex items-center justify-between gap-2 text-xs">
                    {missingTextToken ? (
                      <span className="text-[var(--color-err)]">
                        {t("dictation.smartTemplate.missingTextToken", { token: SMART_TEXT_PLACEHOLDER })}
                      </span>
                    ) : <span />}
                    {notice && (
                      <span className={notice.tone === "err" ? "text-[var(--color-err)]" : "text-[var(--color-ok)]"}>
                        {notice.text}
                      </span>
                    )}
                  </div>
                )}
              </>
            ) : tab === "trash" && selectedTrash ? (
              <>
                <div className="flex items-center justify-between gap-2 border-b border-[var(--color-line)] pb-3">
                  <div className="min-w-0">
                    <div className="truncate text-sm font-medium text-[var(--color-fg)]">
                      {displaySmartTemplateName(selectedTrash.template, locale)}
                    </div>
                    <div className="text-xs text-[var(--color-fg-subtle)]">
                      {t("dictation.smartTemplate.deletedAt", {
                        time: formatDeletedAt(selectedTrash.deletedAt, locale, unknownTimeLabel),
                      })}
                    </div>
                  </div>
                  <div className="flex items-center gap-2">
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={busy || templates.length >= MAX_SMART_TEXT_TEMPLATES}
                      onClick={() => void restoreTrashEntry(selectedTrash)}
                    >
                      <ArchiveRestore className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                      {t("dictation.smartTemplate.restore")}
                    </Button>
                    <Button
                      variant="dangerText"
                      size="sm"
                      disabled={busy}
                      onClick={() => setPendingPurge(selectedTrash)}
                    >
                      {t("dictation.smartTemplate.purge")}
                    </Button>
                  </div>
                </div>
                <pre className="mt-3 min-h-0 flex-1 overflow-y-auto whitespace-pre-wrap break-words rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-bg-content)] p-3 font-sans text-[13px] leading-relaxed text-[var(--color-fg-subtle)]">
                  {renderHighlightedPrompt(displaySmartTemplatePrompt(selectedTrash.template, locale), isDark)}
                </pre>
              </>
            ) : (
              <div className="flex flex-1 items-center justify-center text-xs text-[var(--color-fg-faint)]">
                {t("dictation.smartTemplate.empty")}
              </div>
            )}
          </div>
        </div>
      </Modal>

      {/* 删除确认 */}
      <Modal
        open={Boolean(pendingDelete)}
        onClose={() => !busy && setPendingDelete(undefined)}
        title={t("dictation.smartTemplate.deleteModalTitle")}
        showCloseButton={false}
        className="max-w-[400px]"
        footer={
          <>
            <Button size="sm" autoFocus disabled={busy} onClick={() => setPendingDelete(undefined)}>
              {t("dictation.common.cancel")}
            </Button>
            <Button size="sm" variant="danger" disabled={busy} onClick={() => void confirmDeleteTemplate()}>
              {t("dictation.common.delete")}
            </Button>
          </>
        }
      >
        <p className="text-sm leading-relaxed text-[var(--color-fg-subtle)]">
          {t("dictation.smartTemplate.deleteModalBody", {
            name: pendingDelete ? displaySmartTemplateName(pendingDelete, locale) : "",
          })}
        </p>
      </Modal>

      {/* 彻底清除确认 */}
      <Modal
        open={Boolean(pendingPurge)}
        onClose={() => !busy && setPendingPurge(undefined)}
        title={t("dictation.smartTemplate.purgeModalTitle")}
        showCloseButton={false}
        className="max-w-[400px]"
        footer={
          <>
            <Button size="sm" autoFocus disabled={busy} onClick={() => setPendingPurge(undefined)}>
              {t("dictation.common.cancel")}
            </Button>
            <Button size="sm" variant="danger" disabled={busy} onClick={() => void confirmPurgeTrash()}>
              {t("dictation.smartTemplate.purge")}
            </Button>
          </>
        }
      >
        <p className="text-sm leading-relaxed text-[var(--color-fg-subtle)]">
          {t("dictation.smartTemplate.purgeModalBody", {
            name: pendingPurge ? displaySmartTemplateName(pendingPurge.template, locale) : "",
          })}
        </p>
      </Modal>
    </>
  );
}
