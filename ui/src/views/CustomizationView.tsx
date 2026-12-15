import { HelpLabel, Tooltip } from "@/components/ui/Tooltip";
import { useEffect, useMemo, useRef, useState } from "react";
import { useI18n, useT } from "@/i18n";
import { localizeProviderName } from "@/i18n/catalog";
import { notify } from "@/store/useToastStore";
import { Download, Plus, Trash2, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Input, NumberInput, Select, Textarea } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Tabs } from "@/components/ui/Tabs";
import { PersonaProposalBanner } from "@/views/McpIntegrationSection";
import { InspectorBody, InspectorHeader } from "@/components/layout/MasterDetail";
import { cn } from "@/lib/cn";
import { isImeComposing } from "@/lib/ime";
import { useProviderStore } from "@/store/useProviderStore";
import {
  DEFAULT_HOTWORD_WEIGHT,
  HOTWORDS_PLACEHOLDER,
  MAX_CONTEXT_CHARS,
  MAX_HOTWORDS,
  MAX_HOTWORD_WEIGHT,
  MIN_HOTWORD_WEIGHT,
  renderContextPreview,
  supportsHotwordSync,
  useCustomizationStore,
  type CustomizationPrefs,
  type Hotword,
  type SyncState,
} from "@/store/useCustomizationStore";

const TABLE_GRID = "grid grid-cols-[minmax(0,1fr)_5.5rem_2rem] items-center gap-3";

/**
 * 输入法组合态安全的受控文本草稿：组合期间仅更新本地状态，不触发异步持久化或回写，
 * 避免未上屏的拼音被写盘或被外部状态覆盖而打断输入法；非组合态与组合结束时立即提交。
 */
function useImeSafeDraft(externalValue: string, onCommit: (next: string) => void) {
  const [draft, setDraft] = useState(externalValue);
  const composingRef = useRef(false);
  const lastCommittedRef = useRef(externalValue);
  const onCommitRef = useRef(onCommit);
  onCommitRef.current = onCommit;

  useEffect(() => {
    if (!composingRef.current && externalValue !== lastCommittedRef.current) {
      setDraft(externalValue);
      lastCommittedRef.current = externalValue;
    }
  }, [externalValue]);

  const commit = (next: string) => {
    lastCommittedRef.current = next;
    onCommitRef.current(next);
  };

  return {
    value: draft,
    onChange: (event: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      const next = event.target.value;
      setDraft(next);
      if (!composingRef.current) commit(next);
    },
    onCompositionStart: () => {
      composingRef.current = true;
    },
    onCompositionEnd: (event: React.CompositionEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      composingRef.current = false;
      const next = event.currentTarget.value;
      setDraft(next);
      commit(next);
    },
    onBlur: () => {
      if (composingRef.current) {
        composingRef.current = false;
      }
      if (draft !== lastCommittedRef.current) {
        commit(draft);
      }
    },
  };
}

function HotwordTextInput({
  value,
  placeholder,
  ariaLabel,
  onCommit,
}: {
  value: string;
  placeholder: string;
  ariaLabel: string;
  onCommit: (next: string) => void;
}) {
  const field = useImeSafeDraft(value, onCommit);
  return (
    <input
      type="text"
      value={field.value}
      maxLength={64}
      placeholder={placeholder}
      spellCheck={false}
      aria-label={ariaLabel}
      onChange={field.onChange}
      onCompositionStart={field.onCompositionStart}
      onCompositionEnd={field.onCompositionEnd}
      onBlur={field.onBlur}
      className="h-7 w-full min-w-0 border-b border-transparent bg-transparent px-0 text-[13px] text-[var(--color-fg)] outline-none transition-colors focus:border-[var(--accent-ring)]"
    />
  );
}

function useHotwordsController() {
  const t = useT();
  const prefs = useCustomizationStore((state) => state.prefs);
  const patch = useCustomizationStore((state) => state.patch);
  const syncState = useCustomizationStore((state) => state.syncState);
  const syncMessage = useCustomizationStore((state) => state.syncMessage);
  const syncResults = useCustomizationStore((state) => state.syncResults);
  const pullFromProvider = useCustomizationStore((state) => state.pullFromProvider);
  const clearProviders = useCustomizationStore((state) => state.clearProviders);
  const profiles = useProviderStore((state) => state.profiles);

  const [busy, setBusy] = useState(false);
  const [pullProviderId, setPullProviderId] = useState("");
  const [clearConfirmOpen, setClearConfirmOpen] = useState(false);
  const [newWord, setNewWord] = useState("");

  const targets = useMemo(() => profiles.filter(supportsHotwordSync), [profiles]);

  useEffect(() => {
    if (targets.length && !targets.some((item) => item.id === pullProviderId)) {
      setPullProviderId(targets[0].id);
    }
  }, [targets, pullProviderId]);

  // 全部基于「写入时的最新状态」计算，并把失败显示出来。
  //
  // 此前这三个操作都用渲染时捕获的 prefs.hotwords 按下标算负载，再 `void patch(...)`
  // 发出去：第一次保存还没返回就做第二次操作，后者会基于旧数组算出负载把前者整份
  // 覆盖掉；而后端校验（单条 64 字符、模板 4000 字符）拒绝时，浮动的 promise 把错误
  // 吞掉，store 不更新，受控输入框无声回滚，用户完全不知道发生了什么。
  const save = (
    errorKey: "dictation.customization.saveHotwordFailed" | "dictation.customization.deleteHotwordFailed",
    updater: (current: CustomizationPrefs) => Partial<CustomizationPrefs>,
  ) => {
    void patch(updater).catch((error) => notify(t(errorKey, { error: String(error) }), "err"));
  };
  const updateHotword = (index: number, partial: Partial<Hotword>) => {
    save("dictation.customization.saveHotwordFailed", (current) => ({
      hotwords: current.hotwords.map((item, i) => (i === index ? { ...item, ...partial } : item)),
    }));
  };
  const removeHotword = (index: number) => {
    save("dictation.customization.deleteHotwordFailed", (current) => ({
      hotwords: current.hotwords.filter((_, i) => i !== index),
    }));
  };
  const addHotword = () => {
    const text = newWord.trim();
    if (!text || prefs.hotwords.length >= MAX_HOTWORDS) return;
    if (prefs.hotwords.some((item) => item.text.trim().toLocaleLowerCase() === text.toLocaleLowerCase())) {
      notify(t("dictation.customization.duplicateHotword"));
      return;
    }
    // 保存成功后才清空输入框，后端拒绝时（例如超长）原文还在，改一改就能再试。
    void patch((current) => ({ hotwords: [{ text, weight: DEFAULT_HOTWORD_WEIGHT }, ...current.hotwords] }))
      .then(() => setNewWord(""))
      .catch((error) => notify(t("dictation.customization.addHotwordFailed", { error: String(error) }), "err"));
  };

  const run = async (
    doneMessage: string,
    formatError: (error: string) => string,
    action: () => Promise<void>,
  ) => {
    setBusy(true);
    try {
      await action();
      notify(doneMessage);
    } catch (error) {
      notify(formatError(String(error)), "err");
    } finally {
      setBusy(false);
    }
  };

  return {
    prefs,
    syncState,
    syncMessage,
    syncResults,
    pullFromProvider,
    clearProviders,
    targets,
    busy,
    pullProviderId,
    setPullProviderId,
    clearConfirmOpen,
    setClearConfirmOpen,
    newWord,
    setNewWord,
    addHotword,
    updateHotword,
    removeHotword,
    run,
  };
}

type HotwordsController = ReturnType<typeof useHotwordsController>;

function HotwordsAddBar({ ctrl, className }: { ctrl: HotwordsController; className?: string }) {
  const t = useT();
  const full = ctrl.prefs.hotwords.length >= MAX_HOTWORDS;
  return (
    <div className={cn("flex items-center gap-2", className)}>
      <Input
        size="sm"
        value={ctrl.newWord}
        placeholder={t("dictation.customization.newWordPlaceholder")}
        spellCheck={false}
        aria-label={t("dictation.customization.newWordAria")}
        maxLength={64}
        disabled={full}
        onChange={(event) => ctrl.setNewWord(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && !isImeComposing(event)) {
            ctrl.addHotword();
          }
        }}
        className="flex-1"
      />
      <Button
        size="sm"
        variant="primary"
        disabled={full || !ctrl.newWord.trim()}
        onClick={ctrl.addHotword}
      >
        <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
        <span>{t("dictation.common.add")}</span>
      </Button>
    </div>
  );
}

function HotwordsTable({
  ctrl,
  rowPaddingClass,
  scrollClassName,
}: {
  ctrl: HotwordsController;
  rowPaddingClass: string;
  scrollClassName?: string;
}) {
  const t = useT();
  const { hotwords } = ctrl.prefs;

  if (hotwords.length === 0) {
    return (
      <div className={cn("flex flex-1 items-center justify-center py-10 text-xs text-[var(--color-fg-subtle)]", rowPaddingClass)}>
        {t("dictation.customization.emptyHotwords")}
      </div>
    );
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className={cn(TABLE_GRID, "h-8 shrink-0 border-b border-[var(--color-line)] text-[11.5px] font-medium text-[var(--color-fg-subtle)]", rowPaddingClass)}>
        <span>{t("dictation.customization.colWord")}</span>
        <div className="flex justify-end pr-1">
          <HelpLabel content={t("dictation.customization.weightHelp")}>
            {t("dictation.customization.colWeight")}
          </HelpLabel>
        </div>
        <span aria-hidden />
      </div>

      <div className={cn("min-h-0 flex-1 overflow-y-auto divide-y divide-[var(--color-line)]", scrollClassName)}>
        {hotwords.map((hotword, index) => (
          <div
            key={index}
            className={cn(
              TABLE_GRID,
              "group h-10 transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-row-hover)]",
              rowPaddingClass,
            )}
          >
            <HotwordTextInput
              value={hotword.text}
              placeholder={t("dictation.customization.hotwordPlaceholder")}
              ariaLabel={t("dictation.customization.hotwordAria", { index: index + 1 })}
              onCommit={(text) => ctrl.updateHotword(index, { text })}
            />
            <div className="flex justify-end">
              <NumberInput
                value={hotword.weight}
                min={MIN_HOTWORD_WEIGHT}
                max={MAX_HOTWORD_WEIGHT}
                aria-label={t("dictation.customization.hotwordWeightAria", { index: index + 1 })}
                onValueChange={(weight) => ctrl.updateHotword(index, { weight })}
                className="w-[4.5rem]"
                inputClassName="ui-inline-field text-right"
                size="sm"
              />
            </div>
            <div className="flex justify-end">
              {/* 删除只在悬停或键盘聚焦这一行时出现，几十个热词不会排出一整列垃圾桶。 */}
              <IconButton
                size="sm"
                variant="dangerText"
                className="shrink-0 opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100"
                label={t("dictation.customization.deleteHotwordAria", { word: hotword.text || index + 1 })}
                onClick={() => ctrl.removeHotword(index)}
              >
                <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              </IconButton>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

function ClearCloudConfirmModal({ ctrl }: { ctrl: HotwordsController }) {
  const t = useT();
  return (
    <Modal
      open={ctrl.clearConfirmOpen}
      onClose={() => !ctrl.busy && ctrl.setClearConfirmOpen(false)}
      title={t("dictation.customization.clearCloudTitle")}
      showCloseButton={false}
      className="max-w-[430px]"
      footer={
        <>
          <Button size="sm" autoFocus disabled={ctrl.busy} onClick={() => ctrl.setClearConfirmOpen(false)}>
            {t("dictation.common.cancel")}
          </Button>
          <Button
            size="sm"
            variant="danger"
            disabled={ctrl.busy}
            onClick={async () => {
              await ctrl.run(
                t("dictation.customization.clearCloudDone"),
                (error) => t("dictation.customization.clearCloudFailed", { error }),
                ctrl.clearProviders,
              );
              ctrl.setClearConfirmOpen(false);
            }}
          >
            {ctrl.busy ? t("dictation.customization.clearing") : t("dictation.customization.clearCloudAction")}
          </Button>
        </>
      }
    >
      <p className="text-sm leading-relaxed text-[var(--color-fg-subtle)]">
        {t("dictation.customization.clearCloudConfirm")}
      </p>
    </Modal>
  );
}

export function HotwordsTab() {
  const { t, locale } = useI18n();
  const ctrl = useHotwordsController();

  return (
    <>
      <InspectorHeader
        title={t("dictation.customization.hotwordsTitle")}
        right={
          <>
            <SyncStatus state={ctrl.syncState} message={ctrl.syncMessage} />
            <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">
              {ctrl.prefs.hotwords.length} / {MAX_HOTWORDS}
            </span>
          </>
        }
      />
      <InspectorBody>
        <div className="flex flex-col gap-3">
          <PersonaProposalBanner />
          <HotwordsAddBar ctrl={ctrl} />
          <div className="border-y border-[var(--color-line)]">
            <HotwordsTable ctrl={ctrl} rowPaddingClass="px-2" scrollClassName="max-h-[26rem]" />
          </div>
        </div>

        {ctrl.targets.length > 0 && (
          <Group
            title={t("dictation.customization.providerSyncTitle")}
            description={t("dictation.customization.providerSyncDesc")}
          >
            <Row
              label={t("dictation.customization.cloudVocab")}
              hint={t("dictation.customization.cloudVocabHint")}
            >
              <Select
                className="w-36"
                value={ctrl.pullProviderId}
                aria-label={t("dictation.customization.cloudProviderAria")}
                onChange={(event) => ctrl.setPullProviderId(event.target.value)}
              >
                {ctrl.targets.map((profile) => (
                  <option key={profile.id} value={profile.id}>
                    {localizeProviderName(profile.id, profile.displayName, locale)}
                  </option>
                ))}
              </Select>
              <Button
                size="sm"
                variant="text"
                disabled={ctrl.busy || !ctrl.pullProviderId}
                onClick={() =>
                  void ctrl.run(
                    t("dictation.customization.pullDone"),
                    (error) => t("dictation.customization.pullFailed", { error }),
                    () => ctrl.pullFromProvider(ctrl.pullProviderId),
                  )
                }
              >
                <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                <span>{t("dictation.customization.fetch")}</span>
              </Button>
              <Button
                size="sm"
                variant="dangerText"
                disabled={ctrl.busy}
                onClick={() => ctrl.setClearConfirmOpen(true)}
              >
                {t("dictation.customization.clear")}
              </Button>
            </Row>
            {ctrl.syncResults.length > 0 && (
              <ul className="flex flex-col gap-1 py-2 text-xs">
                {ctrl.syncResults.map((result) => (
                  <li
                    key={result.providerId}
                    className={result.ok ? "text-[var(--color-fg-subtle)]" : "text-[var(--color-err)]"}
                  >
                    {t("dictation.customization.syncResultLine", {
                      provider: localizeProviderName(result.providerId, result.displayName, locale),
                      message: result.message,
                    })}
                  </li>
                ))}
              </ul>
            )}
          </Group>
        )}

        <ClearCloudConfirmModal ctrl={ctrl} />
      </InspectorBody>
    </>
  );
}

/** 简易模式「语音输入」复用的通栏工作台热词弹窗：上添加、中独立滚动表、下云端操作与完成。 */
export function HotwordsModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const { t, locale } = useI18n();
  const ctrl = useHotwordsController();
  const singleTarget = ctrl.targets.length === 1 ? ctrl.targets[0] : null;

  return (
    <>
      <Modal
        open={open}
        onClose={onClose}
        padded={false}
        title={
          <span className="inline-flex items-center gap-2.5">
            <span>{t("dictation.customization.hotwordsModalTitle")}</span>
            <span className="text-xs font-normal tabular-nums text-[var(--color-fg-subtle)]">
              {ctrl.prefs.hotwords.length} / {MAX_HOTWORDS}
            </span>
            <SyncStatus state={ctrl.syncState} message={ctrl.syncMessage} />
          </span>
        }
        className="h-[70vh] max-h-[600px] max-w-[600px]"
        bodyClassName="flex flex-col overflow-hidden"
        footer={
          <>
            {ctrl.targets.length > 0 && (
              <div className="mr-auto flex min-w-0 items-center gap-1.5">
                {singleTarget ? (
                  <span className="text-xs text-[var(--color-fg-subtle)]">
                    {localizeProviderName(singleTarget.id, singleTarget.displayName, locale)}
                  </span>
                ) : (
                  <Select
                    size="sm"
                    className="w-32"
                    value={ctrl.pullProviderId}
                    aria-label={t("dictation.customization.cloudProviderAria")}
                    onChange={(event) => ctrl.setPullProviderId(event.target.value)}
                  >
                    {ctrl.targets.map((profile) => (
                      <option key={profile.id} value={profile.id}>
                        {localizeProviderName(profile.id, profile.displayName, locale)}
                      </option>
                    ))}
                  </Select>
                )}
                <Tooltip content={t("dictation.customization.fetchCloudTooltip")}>
                  <Button
                    size="sm"
                    variant="text"
                    disabled={ctrl.busy || !ctrl.pullProviderId}
                    onClick={() =>
                      void ctrl.run(
                        t("dictation.customization.pullDone"),
                        (error) => t("dictation.customization.pullFailed", { error }),
                        () => ctrl.pullFromProvider(ctrl.pullProviderId),
                      )
                    }
                  >
                    <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                    <span>{t("dictation.customization.fetchCloud")}</span>
                  </Button>
                </Tooltip>
                <Tooltip content={t("dictation.customization.clearCloudTooltip")}>
                  <Button
                    size="sm"
                    variant="dangerText"
                    disabled={ctrl.busy}
                    onClick={() => ctrl.setClearConfirmOpen(true)}
                  >
                    {t("dictation.customization.clearCloudShort")}
                  </Button>
                </Tooltip>
              </div>
            )}
            <Button size="sm" variant="primary" onClick={onClose}>
              {t("dictation.common.done")}
            </Button>
          </>
        }
      >
        <div className="shrink-0 border-b border-[var(--color-line)] px-5 py-3">
          <HotwordsAddBar ctrl={ctrl} />
        </div>
        <HotwordsTable ctrl={ctrl} rowPaddingClass="px-5" />
      </Modal>
      <ClearCloudConfirmModal ctrl={ctrl} />
    </>
  );
}

/** 简洁模式「个性设定」双 Tab 弹窗：去权重数字、去模板占位符，一站管理常用词与个人背景。 */
export function PersonaModal({
  open,
  onClose,
  initialTab = "words",
}: {
  open: boolean;
  onClose: () => void;
  initialTab?: "words" | "background";
}) {
  const t = useT();
  const ctrl = useHotwordsController();
  const patch = useCustomizationStore((state) => state.patch);
  const [tab, setTab] = useState<"words" | "background">(initialTab);
  useEffect(() => {
    if (open) setTab(initialTab);
  }, [initialTab, open]);
  const backgroundField = useImeSafeDraft(ctrl.prefs.contextTemplate, (contextTemplate) => {
    void patch({ contextTemplate }).catch((error) =>
      notify(t("dictation.customization.saveBackgroundFailed", { error: String(error) }), "err"),
    );
  });

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={t("dictation.customization.personaTitle")}
      padded={false}
      className="h-[66vh] max-h-[560px] max-w-[540px]"
      bodyClassName="flex flex-col overflow-hidden"
      footer={
        <Button size="sm" variant="primary" onClick={onClose}>
          {t("dictation.common.done")}
        </Button>
      }
    >
      <div className="shrink-0 border-b border-[var(--color-line)] px-5 py-3 space-y-3">
        <PersonaProposalBanner open={open} />
        <Tabs<"words" | "background">
          variant="view"
          ariaLabel={t("dictation.customization.personaTabsAria")}
          tabs={[
            { key: "words", label: t("dictation.customization.personaTabWords") },
            { key: "background", label: t("dictation.customization.personaTabBackground") },
          ]}
          active={tab}
          onChange={setTab}
          className="w-full grid grid-cols-2"
        />
      </div>

      {tab === "words" ? (
        <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-5 py-4">
          <HotwordsAddBar ctrl={ctrl} />
          {ctrl.prefs.hotwords.length === 0 ? (
            <p className="py-8 text-center text-xs text-[var(--color-fg-subtle)]">
              {t("dictation.customization.personaEmptyWords")}
            </p>
          ) : (
            <div className="flex flex-wrap gap-2">
              {ctrl.prefs.hotwords.map((item, index) => (
                <span
                  key={`${item.text}-${index}`}
                  className="inline-flex max-w-full items-center gap-1 rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-surface)] px-2.5 py-1 text-xs text-[var(--color-fg)]"
                >
                  <span className="truncate">{item.text}</span>
                  <button
                    type="button"
                    aria-label={t("dictation.customization.deleteItemAria", { word: item.text })}
                    onClick={() => ctrl.removeHotword(index)}
                    className="grid h-4 w-4 flex-none cursor-pointer place-items-center rounded-[var(--radius-xs)] text-[var(--color-fg-faint)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"
                  >
                    <X className="h-3 w-3" strokeWidth={1.75} aria-hidden />
                  </button>
                </span>
              ))}
            </div>
          )}
          <p className="mt-auto pt-2 text-xs text-[var(--color-fg-subtle)]">
            {t("dictation.customization.personaWordsFooter")}
          </p>
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-5 py-4">
          <p className="text-xs leading-relaxed text-[var(--color-fg-muted)]">
            {t("dictation.customization.personaBackgroundDesc")}
          </p>
          <Textarea
            rows={7}
            spellCheck={false}
            aria-label={t("dictation.customization.personaTabBackground")}
            maxLength={MAX_CONTEXT_CHARS}
            placeholder={t("dictation.customization.personaBackgroundPlaceholder")}
            value={backgroundField.value}
            onChange={backgroundField.onChange}
            onCompositionStart={backgroundField.onCompositionStart}
            onCompositionEnd={backgroundField.onCompositionEnd}
            onBlur={backgroundField.onBlur}
          />
          <div className="flex items-center justify-between text-xs text-[var(--color-fg-subtle)]">
            <span>{t("dictation.customization.personaBackgroundEmptyHint")}</span>
            <span className="tabular-nums">
              {backgroundField.value.length} / {MAX_CONTEXT_CHARS}
            </span>
          </div>
        </div>
      )}
    </Modal>
  );
}

const SYNC_TONE: Record<SyncState, string> = {
  idle: "",
  pending: "text-[var(--color-fg-subtle)]",
  syncing: "text-[var(--color-fg-subtle)]",
  done: "text-[var(--color-fg-subtle)]",
  error: "text-[var(--color-err)]",
};

function SyncStatus({ state, message }: { state: SyncState; message: string }) {
  if (state === "idle" || !message) return null;
  return (
    <span className={`text-xs font-normal ${SYNC_TONE[state]}`} role="status">
      {message}
    </span>
  );
}

export function ContextTab() {
  const t = useT();
  const prefs = useCustomizationStore((state) => state.prefs);
  const patch = useCustomizationStore((state) => state.patch);
  const preview = renderContextPreview(prefs);
  const templateField = useImeSafeDraft(prefs.contextTemplate, (contextTemplate) => {
    void patch({ contextTemplate }).catch((error) =>
      notify(t("dictation.customization.saveBackgroundFailed", { error: String(error) }), "err"),
    );
  });

  const insertHotwordsVariable = () => {
    const template = prefs.contextTemplate;
    void patch({
      contextTemplate: template ? `${template}${HOTWORDS_PLACEHOLDER}` : HOTWORDS_PLACEHOLDER,
    });
  };

  return (
    <>
    <InspectorHeader title={t("dictation.customization.contextTitle")} />
    <InspectorBody>
      <Group
        title={t("dictation.customization.contextTemplateTitle")}
        description={t("dictation.customization.contextTemplateDesc")}
        right={<Button size="sm" variant="text" onClick={insertHotwordsVariable}>{t("dictation.customization.insertHotwords")}</Button>}
      >
        <div className="py-3">
          <Textarea
            rows={8}
            spellCheck={false}
            aria-label={t("dictation.customization.contextTemplateAria")}
            placeholder={t("dictation.customization.contextTemplatePlaceholder", { placeholder: HOTWORDS_PLACEHOLDER })}
            value={templateField.value}
            onChange={templateField.onChange}
            onCompositionStart={templateField.onCompositionStart}
            onCompositionEnd={templateField.onCompositionEnd}
            onBlur={templateField.onBlur}
          />
        </div>
      </Group>

      <Group
        title={t("dictation.customization.previewTitle")}
        description={t("dictation.customization.previewDesc", { max: MAX_CONTEXT_CHARS })}
        right={
          <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">
            {t("dictation.customization.previewCount", { count: preview.length, max: MAX_CONTEXT_CHARS })}
          </span>
        }
      >
        <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-words py-3 text-xs text-[var(--color-fg-muted)]">
          {preview || t("dictation.customization.previewEmpty")}
        </pre>
      </Group>
    </InspectorBody>
    </>
  );
}
