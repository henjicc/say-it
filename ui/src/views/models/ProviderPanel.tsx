import { useEffect, useRef, useState } from "react";
import { Plus, RefreshCw, Search, Trash2 } from "lucide-react";
import { notify } from "@/store/useToastStore";
import { isImeComposing } from "@/lib/ime";
import { InspectorBody, InspectorHeader } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Collapse } from "@/components/ui/Collapse";
import { CheckField } from "@/components/ui/Field";
import { Group, Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Input, Select } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { ProviderIcon } from "@/components/ui/ProviderIcon";
import { RangeInput } from "@/components/ui/RangeInput";
import { SecretInput } from "@/components/ui/SecretInput";
import { Tabs } from "@/components/ui/Tabs";
import { Switch } from "@/components/ui/Switch";
import { Tooltip } from "@/components/ui/Tooltip";
import { useConfirm } from "@/components/ui/useConfirm";
import {
  asrModelBaseLabel,
  asrModelMode,
  asrModelModeLabel,
  currentCatalog,
  catalogModelPrice,
  useModelCatalogRevision,
  type AsrModelMode,
} from "@/features/asr/modelRegistry";
import { llmPrice, thinkingLevel, type ThinkingLevel } from "@/features/models/llmModelOptions";
import { type ModelPrice } from "@/features/models/pricing";
import { adapterOf } from "@/features/models/recommendedLlmModels";
import { translationPrice } from "@/features/models/usage";
import { ApiKeyLink, providerApiKeyUrl } from "@/features/settings/apiKeyLinks";
import {
  llmModelShownByDefault,
  llmModelsFromProfile,
  manualLlmModel,
} from "@/features/models/llmModelOptions";
import {
  acpReasoningMetaForModel,
  acpSnapshotOf,
  formatCliArgs,
  isAcpProvider,
  isModelVisible,
  modelVisibilityPatch,
  parseCliArgs,
  providerReady,
} from "@/features/models/providerModels";
import { isPresetLlmModel, llmModelLabel } from "@/features/models/recommendedLlmModels";
import { enqueueProviderTask, useProviderConfigQueue } from "@/features/models/providerConfigQueue";
import { TRANSLATION_MODEL_OPTIONS, TRANSLATION_PROVIDER_ID } from "@/features/translation/models";
import { formatLocaleDateTime, formatLocaleNumber, useT, type MessageKey } from "@/i18n";
import { localizeModelLabel, localizeProviderFieldLabel, localizeProviderName } from "@/i18n/catalog";
import { CMD, cmd } from "@/lib/tauri";
import {
  useProviderStore,
  type AcpConfigOptionChoice,
  type LlmModelConfig,
  type LlmReasoningEffort,
  type ProviderProfile,
} from "@/store/useProviderStore";

type ConfigField = NonNullable<ProviderProfile["configFields"]>[number];

const PLUGIN_ACTION_KEYS: Record<string, MessageKey> = {
  openLogin: "models.provider.action.openLogin",
  syncSession: "models.provider.action.syncSession",
  clearSession: "models.provider.action.clearSession",
  diagnose: "models.provider.action.diagnose",
};

function ErrorLine({ text }: { text: string }) {
  return text ? <p role="alert" className="py-3 text-xs text-[var(--color-err)]">{text}</p> : null;
}

/** ACP 本地 Agent 连接状态、登录入口、后台常驻与高级启动命令配置。 */
function AcpConnectionGroup({ profile, simple = false }: { profile: ProviderProfile; simple?: boolean }) {
  const t = useT();
  const probeAcp = useProviderStore((state) => state.probeAcpProvider);
  const launchLogin = useProviderStore((state) => state.launchAcpLogin);
  const setKeepLoaded = useProviderStore((state) => state.setKeepLoaded);
  const queue = useProviderConfigQueue(profile.id);
  const snapshot = acpSnapshotOf(profile);
  const [probing, setProbing] = useState(false);
  const [loggingIn, setLoggingIn] = useState(false);
  const [error, setError] = useState("");
  const [command, setCommand] = useState(() => String(profile.config?.command ?? ""));
  const [argsText, setArgsText] = useState(() => formatCliArgs(profile.config?.args));
  const isCustom = profile.kind === "acp:custom";
  const isClaude = profile.kind === "acp:claude";

  useEffect(() => {
    setCommand(String(profile.config?.command ?? ""));
    setArgsText(formatCliArgs(profile.config?.args));
  }, [profile.id, profile.config?.command, profile.config?.args]);

  const handleProbe = async () => {
    setProbing(true);
    setError("");
    try {
      const updated = await enqueueProviderTask(profile.id, () => probeAcp(profile.id));
      const next = acpSnapshotOf(updated);
      if (next?.ready) {
        notify(t("models.acp.probeSuccess"));
      } else if (next?.authRequired) {
        notify(t("models.acp.probeNeedLogin"), "info");
      } else if (next?.lastError) {
        setError(next.lastError);
      }
    } catch (reason) {
      setError(t("models.acp.probeFailed", { reason: String(reason) }));
    } finally {
      setProbing(false);
    }
  };

  const handleLogin = async () => {
    setLoggingIn(true);
    setError("");
    try {
      const message = await enqueueProviderTask(profile.id, () => launchLogin(profile.id));
      notify(message || t("models.acp.loginLaunched"));
    } catch (reason) {
      setError(t("models.acp.loginFailed", { reason: String(reason) }));
    } finally {
      setLoggingIn(false);
    }
  };

  const persistAdvanced = async (nextCommand: string, nextArgsText: string) => {
    const trimmedCommand = nextCommand.trim();
    const args = parseCliArgs(nextArgsText);
    const prevCommand = String(profile.config?.command ?? "").trim();
    const prevArgs = Array.isArray(profile.config?.args)
      ? profile.config.args.map((item) => String(item)).filter(Boolean)
      : [];
    if (
      trimmedCommand === prevCommand
      && args.length === prevArgs.length
      && args.every((item, idx) => item === prevArgs[idx])
    ) {
      return;
    }
    setError("");
    try {
      await queue(() => ({
        command: trimmedCommand,
        args,
      }));
    } catch (reason) {
      setError(t("models.common.autoSaveFailed", { reason: String(reason) }));
    }
  };

  const statusText = snapshot?.ready
    ? t("models.acp.statusReady", {
        agent: [snapshot.agentTitle || snapshot.agentName, snapshot.agentVersion].filter(Boolean).join(" ") || profile.displayName,
      })
    : snapshot?.authRequired
      ? t("models.acp.statusAuthRequired")
      : t("models.acp.statusNotReady");

  const statusHint = snapshot?.ready
    ? undefined
    : (snapshot?.lastError || snapshot?.authHint || t("models.acp.statusNotReadyHint"));

  const runtimeSummary = snapshot?.detectedRuntime || t("models.acp.runtimeAuto");

  return (
    <Group title={t("models.acp.connectionGroupTitle")}>
      <Row
        label={t("models.acp.connectionStatusLabel")}
        hint={statusHint}
      >
        <span
          className={`text-xs font-medium ${
            snapshot?.ready
              ? "text-[var(--color-ok)]"
              : snapshot?.authRequired
                ? "text-[var(--color-warn)]"
                : "text-[var(--color-fg-subtle)]"
          }`}
        >
          {statusText}
        </span>
        {!isCustom && (
          <Button size="sm" variant="text" disabled={loggingIn} onClick={() => void handleLogin()}>
            {loggingIn ? t("models.acp.openingLogin") : t("models.acp.loginButton")}
          </Button>
        )}
        <Button size="sm" disabled={probing} onClick={() => void handleProbe()}>
          <RefreshCw className={`h-3.5 w-3.5 ${probing ? "animate-spin" : ""}`} aria-hidden />
          {probing ? t("models.acp.probing") : t("models.acp.probeButton")}
        </Button>
      </Row>
      {!simple && (
        <Row label={t("models.acp.runtimeLabel")}>
          <div className="flex flex-wrap items-center justify-end gap-1.5">
            <Tooltip content={runtimeSummary}>
              <span className="max-w-[260px] truncate text-xs text-[var(--color-fg-muted)]">
                {runtimeSummary}
              </span>
            </Tooltip>
            {snapshot?.supportsImage && (
              <span className="rounded-[var(--radius-xs)] border border-[var(--color-line)] px-1.5 py-0.5 text-[11px] text-[var(--color-fg-subtle)]">
                {t("models.acp.capVision")}
              </span>
            )}
            <span className="rounded-[var(--radius-xs)] border border-[var(--color-line)] px-1.5 py-0.5 text-[11px] text-[var(--color-fg-subtle)]">
              {t("models.acp.capAcp")}
            </span>
          </div>
        </Row>
      )}
      <Row label={t("models.acp.keepLoadedLabel")} hint={t("models.acp.keepLoadedHint")}>
        <Switch
          checked={Boolean(profile.keepLoaded)}
          onChange={(checked) => {
            setError("");
            void setKeepLoaded(profile.id, checked).catch((reason) =>
              setError(t("models.common.saveFailed", { reason: String(reason) })),
            );
          }}
          label={t("models.acp.keepLoadedLabel")}
        />
      </Row>
      {!simple && (
        <Collapse
          title={t("models.acp.advancedTitle")}
          className="rounded-none border-x-0 bg-transparent"
          headerClassName="min-h-[var(--row-h)] px-0 py-2.5 text-[13px]"
          bodyClassName="px-0 py-0"
        >
          <Row label={t("models.acp.commandLabel")} hint={t("models.acp.commandOverrideHint")} controlId={`acp-cmd-${profile.id}`}>
            <div className={ROW_CONTROL_W}>
              <Input
                id={`acp-cmd-${profile.id}`}
                value={command}
                placeholder={t("models.acp.commandDefaultPlaceholder")}
                onChange={(event) => setCommand(event.target.value)}
                onBlur={() => void persistAdvanced(command, argsText)}
              />
            </div>
          </Row>
          <Row label={t("models.acp.argsLabel")} controlId={`acp-args-${profile.id}`}>
            <div className={ROW_CONTROL_W}>
              <Input
                id={`acp-args-${profile.id}`}
                value={argsText}
                placeholder={t("models.acp.argsDefaultPlaceholder")}
                onChange={(event) => setArgsText(event.target.value)}
                onBlur={() => void persistAdvanced(command, argsText)}
              />
            </div>
          </Row>
        </Collapse>
      )}
      {isClaude && (
        <p className="py-2 text-xs leading-relaxed text-[var(--color-warn)]">
          {t("models.acp.complianceClaude")}
        </p>
      )}
      <ErrorLine text={error} />
    </Group>
  );
}

/** 密钥与连接设置：停止输入或失焦后自动保存，密钥保存后立即清掉页面里的明文。 */
function CredentialsGroup({ profile }: { profile: ProviderProfile }) {
  const t = useT();
  const { confirm, dialog } = useConfirm();
  const loadProviders = useProviderStore((state) => state.load);
  const renameProvider = useProviderStore((state) => state.renameProvider);
  const queue = useProviderConfigQueue(profile.id);
  const isCustomLlm = profile.kind === "llm:custom";
  const [nameDraft, setNameDraft] = useState(profile.displayName);
  const nameDraftRef = useRef(nameDraft);
  const nameDirtyRef = useRef(false);
  const nameTimerRef = useRef<number | null>(null);
  const savedDisplayNameRef = useRef(profile.displayName);
  savedDisplayNameRef.current = profile.displayName;
  const endpointField: ConfigField = {
    key: "endpoint",
    label: t("models.provider.endpoint"),
    fieldType: "text",
    secret: false,
  };
  const fields = [
    ...(profile.configFields ?? []).filter((field) => field.key !== "model"),
    ...(profile.kind === "llm:custom" ? [endpointField] : []),
  ];
  const [draft, setDraft] = useState<Record<string, unknown>>(() => ({ ...(profile.config ?? {}) }));
  const [error, setError] = useState("");
  const draftRef = useRef(draft);
  const timersRef = useRef(new Map<string, number>());
  const configuredSecrets = profile.status?.configuredSecrets ?? [];

  useEffect(() => {
    if (nameDirtyRef.current) return;
    nameDraftRef.current = profile.displayName;
    setNameDraft(profile.displayName);
  }, [profile.displayName]);

  useEffect(() => () => {
    for (const timer of timersRef.current.values()) window.clearTimeout(timer);
    if (nameTimerRef.current !== null) window.clearTimeout(nameTimerRef.current);
    draftRef.current = {};
  }, []);

  const persistDisplayName = async (rawValue: string, restoreCurrentOnEmpty: boolean) => {
    const trimmed = rawValue.trim();
    if (!trimmed) {
      if (restoreCurrentOnEmpty) {
        const current = savedDisplayNameRef.current;
        nameDirtyRef.current = false;
        nameDraftRef.current = current;
        setNameDraft(current);
        setError("");
      }
      return;
    }
    if (trimmed === savedDisplayNameRef.current) {
      if (nameDraftRef.current === rawValue) {
        nameDirtyRef.current = false;
        if (rawValue !== trimmed) {
          nameDraftRef.current = trimmed;
          setNameDraft(trimmed);
        }
      }
      return;
    }
    try {
      await enqueueProviderTask(profile.id, () => renameProvider(profile.id, trimmed));
      if (nameDraftRef.current === rawValue) {
        nameDirtyRef.current = false;
        if (rawValue !== trimmed) {
          nameDraftRef.current = trimmed;
          setNameDraft(trimmed);
        }
      }
      setError("");
    } catch (reason) {
      setError(t("models.common.autoSaveFailed", { reason: String(reason) }));
    }
  };

  const updateDisplayName = (value: string, immediate = false) => {
    nameDirtyRef.current = true;
    nameDraftRef.current = value;
    setNameDraft(value);
    if (nameTimerRef.current !== null) {
      window.clearTimeout(nameTimerRef.current);
      nameTimerRef.current = null;
    }
    if (immediate) {
      void persistDisplayName(value, true);
      return;
    }
    nameTimerRef.current = window.setTimeout(() => {
      nameTimerRef.current = null;
      void persistDisplayName(nameDraftRef.current, false);
    }, 500);
  };

  const persist = async (field: ConfigField, rawValue: unknown) => {
    if (field.secret && (typeof rawValue !== "string" || !rawValue.trim())) return;
    const value = field.fieldType === "number" && rawValue !== "" ? Number(rawValue) : typeof rawValue === "string" ? rawValue.trim() : rawValue;
    try {
      await queue(() => ({ [field.key]: value }));
      setError("");
      if (field.secret && draftRef.current[field.key] === rawValue) {
        draftRef.current = { ...draftRef.current, [field.key]: "" };
        setDraft(draftRef.current);
      }
    } catch (reason) {
      setError(t("models.common.autoSaveFailed", { reason: String(reason) }));
    }
  };

  const update = (field: ConfigField, value: unknown, immediate = false) => {
    draftRef.current = { ...draftRef.current, [field.key]: value };
    setDraft(draftRef.current);
    const previous = timersRef.current.get(field.key);
    if (previous !== undefined) window.clearTimeout(previous);
    timersRef.current.delete(field.key);
    if (immediate) {
      void persist(field, value);
      return;
    }
    timersRef.current.set(field.key, window.setTimeout(() => {
      timersRef.current.delete(field.key);
      void persist(field, draftRef.current[field.key]);
    }, 500));
  };

  const actionLabel = (action: string) => (PLUGIN_ACTION_KEYS[action] ? t(PLUGIN_ACTION_KEYS[action]) : action);

  const runAction = async (action: string) => {
    if (
      ["openLogin", "syncSession", "clearSession"].includes(action)
      && !(await confirm({
        title: t("models.provider.confirmActionTitle"),
        message: t("models.provider.confirmActionMessage", { action: actionLabel(action) }),
        confirmLabel: t("models.common.continue"),
        danger: action === "clearSession",
      }))
    ) {
      return;
    }
    try {
      const result = await cmd<Record<string, unknown>>(CMD.runProviderPluginAction, { providerId: profile.id, action });
      await loadProviders();
      notify(String(result.message || result.status || t("models.provider.actionDone")));
    } catch (reason) {
      setError(t("models.provider.actionFailed", { reason: String(reason) }));
    }
  };

  // 只有 JavaScript 插件有可执行的操作；内置供应商的操作标记另有用途。
  const actions = profile.kind.startsWith("plugin:") ? (profile.actions ?? []).filter((action) => action in PLUGIN_ACTION_KEYS) : [];
  if (!fields.length && !actions.length) return null;

  return (
    <Group>
      {isCustomLlm && (
        <Row label={t("models.provider.displayName")} controlId={`provider-${profile.id}-displayName`}>
          <div className={ROW_CONTROL_W}>
            <Input
              id={`provider-${profile.id}-displayName`}
              value={nameDraft}
              maxLength={80}
              placeholder={t("models.provider.displayNamePlaceholder")}
              onChange={(event) => updateDisplayName(event.target.value)}
              onBlur={() => updateDisplayName(nameDraftRef.current, true)}
            />
          </div>
        </Row>
      )}
      {fields.map((field, index) => {
        const controlId = `provider-${profile.id}-${field.key}`;
        const fieldLabel = localizeProviderFieldLabel(profile.id, field.key, field.label);
        const keyUrl = providerApiKeyUrl(profile, field.key, index);
        const link = keyUrl
          ? (
            <ApiKeyLink
              url={keyUrl}
              label={t("models.provider.getKey")}
              ariaLabel={t("models.provider.getKeyAria", { label: fieldLabel })}
              onError={(reason) => setError(t("models.common.openKeyPageFailed", { reason }))}
            />
          )
          : undefined;
        const hasSecret = configuredSecrets.includes(field.key);
        if (field.fieldType === "boolean") {
          return (
            <Row key={field.key} label={fieldLabel} labelAside={link}>
              <Switch checked={Boolean(draft[field.key])} onChange={(value) => update(field, value, true)} label={fieldLabel} />
            </Row>
          );
        }
        return (
          <Row key={field.key} label={fieldLabel} controlId={controlId} labelAside={link}>
            <div className={ROW_CONTROL_W}>
              {field.secret ? (
                <SecretInput
                  id={controlId}
                  draftValue={String(draft[field.key] ?? "")}
                  hasStoredValue={hasSecret}
                  placeholder={hasSecret ? t("models.provider.secretSavedPlaceholder") : t("models.provider.secretPastePlaceholder", { label: fieldLabel })}
                  onDraftChange={(value) => update(field, value)}
                  onBlur={() => update(field, draftRef.current[field.key] ?? "", true)}
                />
              ) : (
                <Input
                  id={controlId}
                  type={field.fieldType === "number" ? "number" : "text"}
                  value={String(draft[field.key] ?? "")}
                  placeholder={field.key === "endpoint" ? "https://example.com/v1/" : ""}
                  onChange={(event) => update(field, event.target.value)}
                  onBlur={() => update(field, draftRef.current[field.key] ?? "", true)}
                />
              )}
            </div>
          </Row>
        );
      })}
      {actions.length > 0 && (
        <div className="flex flex-wrap gap-2 py-3">
          {actions.map((action) => (
            <Button key={action} size="sm" onClick={() => void runAction(action)}>{actionLabel(action)}</Button>
          ))}
        </div>
      )}
      <ErrorLine text={error} />
      {dialog}
    </Group>
  );
}

const THINKING_CHOICE_KEYS: { key: ThinkingLevel; labelKey: MessageKey }[] = [
  { key: "zero", labelKey: "models.provider.thinkingNone" },
  { key: "low", labelKey: "models.provider.thinkingLow" },
  { key: "high", labelKey: "models.provider.thinkingHigh" },
];

const ACP_THINKING_LABEL_KEYS: Record<string, MessageKey> = {
  none: "models.provider.thinkingNone",
  off: "models.provider.thinkingNone",
  zero: "models.provider.thinkingNone",
  disabled: "models.provider.thinkingNone",
  minimal: "models.provider.thinkingMinimal",
  low: "models.provider.thinkingLow",
  medium: "models.provider.thinkingMedium",
  med: "models.provider.thinkingMedium",
  high: "models.provider.thinkingHigh",
  xhigh: "models.provider.thinkingXHigh",
  extra: "models.provider.thinkingXHigh",
  extra_high: "models.provider.thinkingXHigh",
  max: "models.provider.thinkingMax",
};

function acpThinkingOptionLabel(option: AcpConfigOptionChoice, t: ReturnType<typeof useT>): string {
  const key = ACP_THINKING_LABEL_KEYS[option.value.trim().toLowerCase()];
  return key ? t(key) : option.label;
}

/** 模型名称或 ID 包含搜索词；搜索词为空时都算匹配。 */
function matchesQuery(query: string, ...texts: string[]): boolean {
  const normalized = query.trim().toLocaleLowerCase();
  return !normalized || texts.some((text) => text.toLocaleLowerCase().includes(normalized));
}

interface CatalogModelRow {
  id: string;
  label: string;
  shownByDefault: boolean;
  mode?: AsrModelMode;
  price?: ModelPrice;
}

/** 与模型选择面板一致：参考价和识别方式放在名称右侧，不写进名称。 */
function ModelMeta({ price, mode }: { price?: ModelPrice; mode?: AsrModelMode }) {
  const t = useT();
  return (
    <>
      {price && (
        <span
          className="text-xs tabular-nums text-[var(--color-fg-subtle)]"
          aria-label={price.perMillionTokens ? t("models.price.perMillionTokensAria", { price: price.text }) : undefined}
        >
          {price.text}
        </span>
      )}
      {mode && (
        <span className="rounded-[var(--radius-xs)] border border-[var(--color-line)] px-1.5 py-0.5 text-[11px] text-[var(--color-fg-subtle)]">
          {asrModelModeLabel(mode)}
        </span>
      )}
    </>
  );
}

type ModelCategory = "all" | "asr" | "translation" | "liveInterpret" | "llm";
type CatalogModalFilter = "hidden" | "all" | AsrModelMode;
type LlmModalFilter = "hidden" | "all";

/** 识别、翻译、同声传译模型：主列表展示模型及开关，识别类未显示项收进分组标题栏右侧「添加模型」弹窗。 */
function ModelSwitchGroup({ title, capability, profile, models, query }: {
  title: string;
  capability: "asr" | "translation" | "liveInterpret";
  profile: ProviderProfile;
  models: CatalogModelRow[];
  query: string;
}) {
  const t = useT();
  const queue = useProviderConfigQueue(profile.id);
  const [error, setError] = useState("");
  const [pickerOpen, setPickerOpen] = useState(false);
  const [modalQuery, setModalQuery] = useState("");
  const [modalFilter, setModalFilter] = useState<CatalogModalFilter>("hidden");
  const ready = providerReady(profile, capability === "liveInterpret" ? undefined : capability);
  const providerName = localizeProviderName(profile.id, profile.displayName);
  const isShown = (model: CatalogModelRow) => isModelVisible(profile, model.id, model.shownByDefault);
  const allShown = models.filter(isShown);
  const allHidden = models.filter((model) => !isShown(model));
  const searching = Boolean(query.trim());
  const canManageMore = capability === "asr" && (allHidden.length > 0 || models.length > 1);
  const rows = searching
    ? models.filter((model) => matchesQuery(query, model.label, model.id))
    : (canManageMore ? allShown : models);

  if (!models.length || (searching && !rows.length)) return null;

  const toggle = (model: CatalogModelRow, visible: boolean, allowUndo = false) => {
    setError("");
    queue((latest) => modelVisibilityPatch(latest, model.id, visible))
      .then(() => {
        if (!visible && allowUndo && capability === "asr") {
          notify(t("models.provider.hiddenToast", { label: model.label }), "info", {
            label: t("models.common.undo"),
            onClick: () => toggle(model, true, false),
          });
        }
      })
      .catch((reason) => setError(t("models.common.saveFailed", { reason: String(reason) })));
  };

  const openPicker = () => {
    setModalQuery("");
    setModalFilter(allHidden.length > 0 ? "hidden" : "all");
    setPickerOpen(true);
  };

  const hasBothModes = models.some((model) => model.mode === "realtime")
    && models.some((model) => model.mode === "nonRealtime");
  const modalTabs: Array<{ key: CatalogModalFilter; label: string }> = [
    { key: "hidden", label: t("models.provider.hiddenTab", { count: allHidden.length }) },
    { key: "all", label: t("models.provider.allTab", { count: models.length }) },
    ...(hasBothModes
      ? [
          { key: "realtime" as const, label: t("models.mode.realtime") },
          { key: "nonRealtime" as const, label: t("models.mode.nonRealtime") },
        ]
      : []),
  ];
  const modalRows = models.filter((model) => {
    if (modalFilter === "hidden" && isShown(model)) return false;
    if ((modalFilter === "realtime" || modalFilter === "nonRealtime") && model.mode !== modalFilter) return false;
    return matchesQuery(modalQuery, model.label, model.id);
  });

  return (
    <Group
      title={title}
      right={(
        <>
          {rows.some((model) => model.price?.perMillionTokens) && (
            <span className="text-xs text-[var(--color-fg-subtle)]">{t("models.price.perMillionTokens")}</span>
          )}
          {canManageMore && (
            <Button size="sm" variant="link" disabled={!ready} onClick={openPicker}>
              <Plus className="h-3.5 w-3.5" aria-hidden />
              {allHidden.length > 0 ? t("models.provider.addModelCount", { count: allHidden.length }) : t("models.provider.addModel")}
            </Button>
          )}
        </>
      )}
    >
      {rows.map((model) => {
        const visible = isShown(model);
        return (
          <Row
            key={model.id}
            label={(
              <span className="flex items-center gap-2">
                <span>{model.label}</span>
                {!visible && (
                  <span className="rounded-[var(--radius-xs)] bg-[var(--color-surface-hover)] px-1.5 py-0.5 text-[11px] text-[var(--color-fg-subtle)]">
                    {t("models.provider.hiddenBadge")}
                  </span>
                )}
              </span>
            )}
            disabled={!ready}
          >
            <ModelMeta price={model.price} mode={model.mode} />
            <Switch
              checked={visible}
              disabled={!ready}
              onChange={(next) => toggle(model, next, !searching)}
              label={t("models.provider.showInUsageAria", { label: model.label })}
            />
          </Row>
        );
      })}
      {!rows.length && !searching && (
        <Row label={ready ? t("models.provider.noAsrEnabled") : t("models.provider.enterKeyToEnable")} disabled />
      )}
      <ErrorLine text={error} />
      {canManageMore && (
        <Modal
          open={pickerOpen}
          onClose={() => setPickerOpen(false)}
          title={t("models.provider.addAsrTitle", { provider: providerName })}
          padded={false}
          className="max-w-xl"
          footer={(
            <>
              <span className="mr-auto text-xs text-[var(--color-fg-subtle)]">{t("models.provider.addAsrFooterHint")}</span>
              <Button size="sm" variant="primary" onClick={() => setPickerOpen(false)}>{t("models.common.done")}</Button>
            </>
          )}
        >
          <div className="flex flex-wrap items-center gap-2 border-b border-[var(--color-line)] px-5 py-3">
            <div className="relative min-w-[180px] flex-1">
              <Search className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--color-fg-faint)]" aria-hidden />
              <Input
                value={modalQuery}
                autoFocus
                aria-label={t("models.provider.searchAddAsrAria")}
                placeholder={t("models.provider.searchAddAsrPlaceholder")}
                onChange={(event) => setModalQuery(event.target.value)}
                className="pl-8"
              />
            </div>
            <Tabs<CatalogModalFilter>
              variant="view"
              ariaLabel={t("models.provider.filterAsrAria")}
              tabs={modalTabs}
              active={modalFilter}
              onChange={setModalFilter}
            />
          </div>
          <div className="flex flex-col gap-0.5 px-5 py-2.5">
            {modalRows.map((model) => {
              const visible = isShown(model);
              return (
                <Row
                  key={model.id}
                  label={(
                    <span className="flex min-w-0 flex-col">
                      <span className="truncate">{model.label}</span>
                      {model.label !== model.id && (
                        <span className="truncate font-mono text-[11px] text-[var(--color-fg-faint)]">{model.id}</span>
                      )}
                    </span>
                  )}
                >
                  <ModelMeta price={model.price} mode={model.mode} />
                  <Switch
                    checked={visible}
                    onChange={(next) => toggle(model, next, false)}
                    label={t("models.provider.showInUsageAria", { label: model.label })}
                  />
                </Row>
              );
            })}
            {!modalRows.length && (
              <p className="py-8 text-center text-xs text-[var(--color-fg-subtle)]">
                {modalFilter === "hidden" && !modalQuery.trim() ? t("models.provider.allAsrEnabled") : t("models.provider.noMatchingAsr")}
              </p>
            )}
          </div>
        </Modal>
      )}
    </Group>
  );
}

/** 大模型列表：主列表展示已启用项，未显示模型与手动添加统一收进标题栏右侧「添加模型」弹窗。 */
function LlmModelsGroup({ profile, query }: { profile: ProviderProfile; query: string }) {
  const t = useT();
  const refreshModels = useProviderStore((state) => state.refreshLlmModels);
  const defaults = useProviderStore((state) => state.defaults);
  const queue = useProviderConfigQueue(profile.id);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState("");
  const [pickerOpen, setPickerOpen] = useState(false);
  const [modalQuery, setModalQuery] = useState("");
  const [modalFilter, setModalFilter] = useState<LlmModalFilter>("hidden");
  const autoRefreshStartedRef = useRef(Boolean(profile.config?.modelListAttemptedAt));
  const ready = providerReady(profile, "llm");
  const isPlugin = profile.kind.startsWith("plugin:");
  const isAcp = isAcpProvider(profile);
  const providerName = localizeProviderName(profile.id, profile.displayName);
  const models = llmModelsFromProfile(profile);
  const isShown = (model: LlmModelConfig) => isModelVisible(profile, model.name, llmModelShownByDefault(profile, model));
  const allShown = models.filter(isShown);
  const allHidden = models.filter((model) => !isShown(model));
  const searching = Boolean(query.trim());
  const rows = searching
    ? models.filter((model) => matchesQuery(query, llmModelLabel(profile, model.name), model.name))
    : allShown;

  const formatTimestamp = (value: unknown): string =>
    typeof value === "number" && Number.isFinite(value) ? formatLocaleDateTime(new Date(value)) : t("models.provider.notFetchedYet");

  const refresh = async () => {
    setRefreshing(true);
    setError("");
    try {
      await enqueueProviderTask(profile.id, () => refreshModels(profile.id));
    } catch (reason) {
      setError(t("models.provider.fetchModelsFailed", { reason: String(reason) }));
    } finally {
      setRefreshing(false);
    }
  };

  // 第一次填好密钥后自动取一次模型列表；自定义接口要等地址填好；ACP 已在添加或检测时探测，不重复触发。
  useEffect(() => {
    if (autoRefreshStartedRef.current || !ready || isPlugin || isAcp) return;
    if (profile.kind === "llm:custom" && !/^https?:\/\//.test(String(profile.config?.endpoint ?? ""))) return;
    autoRefreshStartedRef.current = true;
    void refresh();
  }, [ready, profile.config?.endpoint]);

  const saveModels = (build: (current: LlmModelConfig[]) => LlmModelConfig[], extra?: (latest: ProviderProfile) => Record<string, unknown>) => {
    setError("");
    return queue((latest) => ({ models: build(llmModelsFromProfile(latest)), ...extra?.(latest) }))
      .catch((reason) => setError(t("models.common.saveFailed", { reason: String(reason) })));
  };

  const toggle = (name: string, show: boolean, allowUndo = false) => {
    setError("");
    const label = llmModelLabel(profile, name);
    queue((latest) => modelVisibilityPatch(latest, name, show))
      .then(() => {
        if (!show && allowUndo) {
          notify(t("models.provider.hiddenToast", { label }), "info", {
            label: t("models.common.undo"),
            onClick: () => toggle(name, true, false),
          });
        }
      })
      .catch((reason) => setError(t("models.common.saveFailed", { reason: String(reason) })));
  };

  const addManual = async (rawName: string) => {
    const name = rawName.trim();
    if (!name) return;
    await saveModels(
      (current) => current.some((model) => model.name === name) ? current : [...current, manualLlmModel(name)],
      (latest) => modelVisibilityPatch(latest, name, true),
    );
    setModalQuery("");
  };

  const removeManual = (name: string) => {
    if (defaults.llm === profile.id && String(profile.config?.model ?? "") === name) {
      setError(t("models.provider.cannotDeleteDefaultLlm"));
      return;
    }
    void saveModels((current) => current.filter((model) => model.name !== name));
  };

  // 思考程度存在模型上，所有用这个模型的功能共用，所以只在这里设。派欧云不可配置；ACP 精确按各模型自身声明的思考档位渲染。
  const cloudThinkingConfigurable = !isAcp && adapterOf(profile.kind) !== "ppio";
  const setThinking = (name: string, reasoningEffort: LlmReasoningEffort) =>
    void saveModels((current) => current.map((item) => item.name === name ? { ...item, reasoningEffort } : item));

  const openPicker = () => {
    setModalQuery("");
    setModalFilter(allHidden.length > 0 ? "hidden" : "all");
    setPickerOpen(true);
  };

  const trimmedModalQuery = modalQuery.trim();
  const exactExists = Boolean(trimmedModalQuery) && models.some((model) =>
    model.name.toLocaleLowerCase() === trimmedModalQuery.toLocaleLowerCase()
    || llmModelLabel(profile, model.name).toLocaleLowerCase() === trimmedModalQuery.toLocaleLowerCase(),
  );
  const modalRows = models.filter((model) => {
    if (modalFilter === "hidden" && isShown(model)) return false;
    return matchesQuery(modalQuery, llmModelLabel(profile, model.name), model.name);
  });

  const [manualBefore, manualAfter = ""] = t("models.provider.manualAddPrompt").split("{query}");

  const renderRow = (model: LlmModelConfig, shown: boolean) => {
    const label = llmModelLabel(profile, model.name);
    // 预设目录里的模型不提供删除：用显示开关隐藏即可，随时可从「添加模型」加回。
    const userAdded = model.source === "manual" && !isPresetLlmModel(profile, model.name);
    const acpReasoning = isAcp ? acpReasoningMetaForModel(profile, model.name) : null;
    const acpOptions = acpReasoning?.options ?? [];
    const acpValue = acpOptions.find((opt) => opt.value.toLowerCase() === String(model.reasoningEffort || "").toLowerCase())?.value
      ?? acpOptions.find((opt) => opt.value === acpReasoning?.defaultValue)?.value
      ?? acpOptions[0]?.value
      ?? "";
    return (
      <Row
        key={model.name}
        label={(
          <span className="flex items-center gap-2">
            <span>{label}</span>
            {userAdded && <span className="text-xs text-[var(--color-fg-faint)]">{t("models.provider.manualBadge")}</span>}
            {!shown && (
              <span className="rounded-[var(--radius-xs)] bg-[var(--color-surface-hover)] px-1.5 py-0.5 text-[11px] text-[var(--color-fg-subtle)]">
                {t("models.provider.hiddenBadge")}
              </span>
            )}
          </span>
        )}
        disabled={!ready}
        message={shown && model.availability === "missing" && <span className="text-[var(--color-warn)]">{t("models.provider.missingFromRemote")}</span>}
      >
        <ModelMeta price={isAcp ? undefined : llmPrice(adapterOf(profile.kind), model.name)} />
        {shown && isAcp && acpOptions.length > 0 && (
          <Select
            className="w-28"
            aria-label={t("models.provider.thinkingAria", { label })}
            disabled={!ready}
            value={acpValue}
            onChange={(event) => setThinking(model.name, event.target.value)}
          >
            {acpOptions.map((choice) => (
              <option key={choice.value} value={choice.value}>
                {acpThinkingOptionLabel(choice, t)}
              </option>
            ))}
          </Select>
        )}
        {shown && cloudThinkingConfigurable && (
          <Select
            className="w-28"
            aria-label={t("models.provider.thinkingAria", { label })}
            disabled={!ready}
            value={thinkingLevel(model.reasoningEffort)}
            onChange={(event) => setThinking(model.name, event.target.value as ThinkingLevel)}
          >
            {THINKING_CHOICE_KEYS.map((choice) => <option key={choice.key} value={choice.key}>{t(choice.labelKey)}</option>)}
          </Select>
        )}
        {userAdded && !isPlugin && (
          <IconButton size="sm" variant="dangerText" label={t("models.provider.deleteManualAria", { label })} onClick={() => removeManual(model.name)}>
            <Trash2 className="h-3.5 w-3.5" aria-hidden />
          </IconButton>
        )}
        <Switch checked={shown} disabled={!ready} onChange={(show) => toggle(model.name, show, !searching)} label={t("models.provider.showInUsageAria", { label })} />
      </Row>
    );
  };

  return (
    <Group
      title={t("models.provider.llmGroupTitle")}
      right={!isPlugin && (
        <>
          <span className="text-xs text-[var(--color-fg-subtle)]">
            {isAcp
              ? formatTimestamp(profile.config?.modelsFetchedAt)
              : t("models.provider.updatedAt", {
                  pricing: t("models.price.perMillionTokens"),
                  time: formatTimestamp(profile.config?.modelsFetchedAt),
                })}
          </span>
          <Button size="sm" variant="text" disabled={!ready || refreshing} onClick={() => void refresh()}>
            <RefreshCw className={`h-3.5 w-3.5 ${refreshing ? "animate-spin" : ""}`} aria-hidden />
            {refreshing ? t("models.provider.fetching") : t("models.provider.refresh")}
          </Button>
          <Button size="sm" variant="link" disabled={!ready} onClick={openPicker}>
            <Plus className="h-3.5 w-3.5" aria-hidden />
            {allHidden.length > 0 ? t("models.provider.addModelCount", { count: allHidden.length }) : t("models.provider.addModel")}
          </Button>
        </>
      )}
    >
      {rows.map((model) => renderRow(model, isShown(model)))}
      {!models.length && (
        <Row
          label={ready ? t("models.provider.noLlmModels") : (isAcp ? t("models.acp.connectToFetchModels") : t("models.provider.enterKeyToFetch"))}
          disabled
        />
      )}
      {models.length > 0 && !rows.length && (
        <Row label={searching ? t("models.provider.noMatchingModels") : t("models.provider.noLlmEnabled")} disabled />
      )}
      <ErrorLine text={error} />
      {!isPlugin && (
        <Modal
          open={pickerOpen}
          onClose={() => setPickerOpen(false)}
          title={t("models.provider.addLlmTitle", { provider: providerName })}
          padded={false}
          className="max-w-xl"
          footer={(
            <>
              {!isAcp && (
                <span className="mr-auto text-xs text-[var(--color-fg-subtle)]">{t("models.price.perMillionTokens")}</span>
              )}
              <Button size="sm" variant="primary" onClick={() => setPickerOpen(false)}>{t("models.common.done")}</Button>
            </>
          )}
        >
          <div className="flex flex-col gap-2.5 border-b border-[var(--color-line)] px-5 py-3">
            <div className="flex flex-wrap items-center gap-2">
              <div className="relative min-w-[180px] flex-1">
                <Search className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--color-fg-faint)]" aria-hidden />
                <Input
                  value={modalQuery}
                  autoFocus
                  aria-label={t("models.provider.searchOrEnterModelIdAria")}
                  placeholder={t("models.provider.searchOrEnterModelIdPlaceholder")}
                  onChange={(event) => setModalQuery(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && !isImeComposing(event) && trimmedModalQuery && !exactExists) {
                      event.preventDefault();
                      void addManual(trimmedModalQuery);
                    }
                  }}
                  className="pl-8"
                />
              </div>
              <Tabs<LlmModalFilter>
                variant="view"
                ariaLabel={t("models.provider.filterLlmAria")}
                tabs={[
                  { key: "hidden", label: t("models.provider.hiddenTab", { count: allHidden.length }) },
                  { key: "all", label: t("models.provider.allTab", { count: models.length }) },
                ]}
                active={modalFilter}
                onChange={setModalFilter}
              />
            </div>
            {trimmedModalQuery && !exactExists && (
              <div className="flex items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-bg)] px-3 py-2 text-xs">
                <span className="min-w-0 truncate text-[var(--color-fg)]">
                  {manualBefore}
                  <span className="font-mono font-medium">{trimmedModalQuery}</span>
                  {manualAfter}
                </span>
                <Button size="sm" variant="link" onClick={() => void addManual(trimmedModalQuery)}>
                  {t("models.provider.addAndEnable")}
                </Button>
              </div>
            )}
          </div>
          <div className="flex flex-col gap-0.5 px-5 py-2.5">
            {modalRows.map((model) => {
              const label = llmModelLabel(profile, model.name);
              const visible = isShown(model);
              return (
                <Row
                  key={model.name}
                  label={(
                    <span className="flex min-w-0 flex-col">
                      <span className="truncate">{label}</span>
                      {label !== model.name && (
                        <span className="truncate font-mono text-[11px] text-[var(--color-fg-faint)]">{model.name}</span>
                      )}
                    </span>
                  )}
                >
                  <ModelMeta price={isAcp ? undefined : llmPrice(adapterOf(profile.kind), model.name)} />
                  <Switch
                    checked={visible}
                    onChange={(next) => toggle(model.name, next, false)}
                    label={t("models.provider.showInUsageAria", { label })}
                  />
                </Row>
              );
            })}
            {!modalRows.length && (
              <p className="py-8 text-center text-xs text-[var(--color-fg-subtle)]">
                {modalFilter === "hidden" && !trimmedModalQuery ? t("models.provider.allLlmEnabled") : t("models.provider.noMatchingModels")}
              </p>
            )}
          </div>
        </Modal>
      )}
    </Group>
  );
}

interface BailianAdvancedConfig {
  languageHints: string[];
  semanticPunctuationEnabled: boolean;
  maxSentenceSilence: number;
  multiThresholdModeEnabled: boolean;
  heartbeat: boolean;
  speechNoiseThreshold: string;
}

function bailianAdvancedConfig(config: Record<string, unknown> | undefined): BailianAdvancedConfig {
  return {
    languageHints: Array.isArray(config?.languageHints) ? config.languageHints as string[] : [],
    semanticPunctuationEnabled: Boolean(config?.semanticPunctuationEnabled),
    maxSentenceSilence: Number(config?.maxSentenceSilence ?? 1300),
    multiThresholdModeEnabled: Boolean(config?.multiThresholdModeEnabled),
    heartbeat: Boolean(config?.heartbeat),
    speechNoiseThreshold: config?.speechNoiseThreshold === null || config?.speechNoiseThreshold === undefined
      ? ""
      : String(config.speechNoiseThreshold),
  };
}

/** 百炼实时识别的高级参数。 */
function BailianAdvancedSettings({ profile }: { profile: ProviderProfile }) {
  const t = useT();
  const queue = useProviderConfigQueue(profile.id);
  const [advanced, setAdvanced] = useState(() => bailianAdvancedConfig(profile.config));
  const [error, setError] = useState("");
  const advancedRef = useRef(advanced);
  const timerRef = useRef<number | null>(null);

  useEffect(() => () => {
    if (timerRef.current !== null) window.clearTimeout(timerRef.current);
  }, []);

  const persist = async (value: BailianAdvancedConfig) => {
    const threshold = value.speechNoiseThreshold.trim();
    try {
      await queue(() => ({
        languageHints: value.languageHints,
        semanticPunctuationEnabled: value.semanticPunctuationEnabled,
        maxSentenceSilence: value.maxSentenceSilence,
        multiThresholdModeEnabled: value.multiThresholdModeEnabled,
        heartbeat: value.heartbeat,
        speechNoiseThreshold: threshold === "" ? null : Number(threshold),
      }));
      setError("");
    } catch (reason) {
      setError(t("models.common.autoSaveFailed", { reason: String(reason) }));
    }
  };

  const update = (patch: Partial<BailianAdvancedConfig>, immediate = false) => {
    advancedRef.current = { ...advancedRef.current, ...patch };
    setAdvanced(advancedRef.current);
    if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    timerRef.current = null;
    if (immediate) {
      void persist(advancedRef.current);
      return;
    }
    timerRef.current = window.setTimeout(() => {
      timerRef.current = null;
      void persist(advancedRef.current);
    }, 500);
  };

  const toggleLanguageHint = (lang: string) => {
    const hints = advancedRef.current.languageHints;
    update({ languageHints: hints.includes(lang) ? hints.filter((value) => value !== lang) : [...hints, lang] }, true);
  };

  return (
    <Collapse
      title={t("models.provider.bailianAdvancedTitle")}
      className="rounded-none border-x-0 bg-transparent"
      headerClassName="min-h-[var(--row-h)] px-0 py-2.5 text-[13px]"
      bodyClassName="px-0 py-0 [&>*+*]:border-t [&>*+*]:border-[var(--color-line-soft)]"
    >
      <Row label={t("models.provider.languageHints")}>
        {[
          { value: "zh", label: t("models.provider.langZh") },
          { value: "en", label: t("models.provider.langEn") },
          { value: "ja", label: t("models.provider.langJa") },
        ].map((lang) => (
          <CheckField key={lang.value} checked={advanced.languageHints.includes(lang.value)} onChange={() => toggleLanguageHint(lang.value)}>
            {lang.label}
          </CheckField>
        ))}
      </Row>
      <Row label={t("models.provider.semanticPunctuation")} hint={t("models.provider.semanticPunctuationHint")}>
        <Switch checked={advanced.semanticPunctuationEnabled} onChange={(value) => update({ semanticPunctuationEnabled: value }, true)} label={t("models.provider.semanticPunctuation")} />
      </Row>
      <Row label={t("models.provider.maxSentenceSilence")}>
        <RangeInput
          className="w-40"
          ariaLabel={t("models.provider.maxSentenceSilence")}
          min={200}
          max={6000}
          step={100}
          value={advanced.maxSentenceSilence}
          onChange={(value) => update({ maxSentenceSilence: value })}
        />
        <span className="w-16 text-right text-xs tabular-nums text-[var(--color-fg-muted)]">
          {formatLocaleNumber(advanced.maxSentenceSilence, { maximumFractionDigits: 0 })} ms
        </span>
      </Row>
      <Row
        label={t("models.provider.multiThreshold")}
        hint={t("models.provider.multiThresholdHint")}
        disabled={advanced.semanticPunctuationEnabled}
      >
        <Switch
          checked={advanced.multiThresholdModeEnabled}
          onChange={(value) => update({ multiThresholdModeEnabled: value }, true)}
          disabled={advanced.semanticPunctuationEnabled}
          label={t("models.provider.multiThreshold")}
        />
      </Row>
      <Row label={t("models.provider.heartbeat")} hint={t("models.provider.heartbeatHint")}>
        <Switch checked={advanced.heartbeat} onChange={(value) => update({ heartbeat: value }, true)} label={t("models.provider.heartbeat")} />
      </Row>
      <Row label={t("models.provider.noiseThreshold")} hint={t("models.provider.noiseThresholdHint")} controlId="bailian-speech-noise-threshold">
        <Input
          id="bailian-speech-noise-threshold"
          className="w-32"
          type="number"
          min={-1}
          max={1}
          step={0.1}
          value={advanced.speechNoiseThreshold}
          onChange={(event) => update({ speechNoiseThreshold: event.target.value })}
          onBlur={() => update({ speechNoiseThreshold: advancedRef.current.speechNoiseThreshold }, true)}
        />
      </Row>
      <ErrorLine text={error} />
    </Collapse>
  );
}

/** 一个供应商的全部配置：密钥与设置，以及它提供的识别、翻译、大模型及其显示开关。 */
export function ProviderPanel({ profile, simple = false }: { profile: ProviderProfile; simple?: boolean }) {
  const t = useT();
  useModelCatalogRevision();
  const { confirm, dialog } = useConfirm();
  const removeLlmProvider = useProviderStore((state) => state.removeLlmProvider);
  const [error, setError] = useState("");
  const providerName = localizeProviderName(profile.id, profile.displayName);
  const catalog = currentCatalog().models.filter(
    (model) => model.providerId === profile.id || model.credentialProviderId === profile.id,
  );
  const asrModels = catalog
    .filter((model) => asrModelMode(model))
    .map((model) => ({
      id: model.id,
      label: asrModelBaseLabel(model),
      shownByDefault: model.shownByDefault ?? true,
      mode: asrModelMode(model),
      price: catalogModelPrice(model),
    }));
  const translationModels = [
    ...(profile.id === TRANSLATION_PROVIDER_ID
      ? TRANSLATION_MODEL_OPTIONS.map((option) => ({
          id: option.value,
          label: localizeModelLabel(option.value, option.label),
          shownByDefault: true,
          price: translationPrice(option.value),
        }))
      : []),
    ...catalog
      .filter((model) => model.category === "translation")
      .map((model) => ({
        id: model.id,
        label: localizeModelLabel(model.id, model.label),
        shownByDefault: model.shownByDefault ?? true,
        price: catalogModelPrice(model),
      })),
  ];
  const liveInterpretModels = catalog
    .filter((model) => model.category === "liveInterpret")
    .map((model) => ({
      id: model.id,
      label: localizeModelLabel(model.id, model.label),
      shownByDefault: model.shownByDefault ?? true,
      price: catalogModelPrice(model),
    }));
  const isAcp = isAcpProvider(profile);
  const removable = (profile.kind.startsWith("llm:") && profile.id !== "llm-groq") || isAcp;
  const hasLlm = profile.capabilities.includes("llm");
  const llmModels = hasLlm ? llmModelsFromProfile(profile) : [];
  const [category, setCategory] = useState<ModelCategory>("all");
  const [query, setQuery] = useState("");
  const categories = [
    {
      key: "asr" as const,
      label: t("models.provider.categoryAsr"),
      total: asrModels.length,
      shown: asrModels.filter((model) => isModelVisible(profile, model.id, model.shownByDefault)).length,
    },
    {
      key: "translation" as const,
      label: t("models.provider.categoryTranslation"),
      total: translationModels.length,
      shown: translationModels.filter((model) => isModelVisible(profile, model.id, model.shownByDefault)).length,
    },
    {
      key: "liveInterpret" as const,
      label: t("models.provider.categoryLiveInterpret"),
      total: liveInterpretModels.length,
      shown: liveInterpretModels.filter((model) => isModelVisible(profile, model.id, model.shownByDefault)).length,
    },
    {
      key: "llm" as const,
      label: t("models.provider.categoryLlm"),
      total: llmModels.length,
      shown: llmModels.filter((model) => isModelVisible(profile, model.name, llmModelShownByDefault(profile, model))).length,
    },
  ].filter((item) => item.total > 0 || (item.key === "llm" && hasLlm));
  const showCategory = (key: ModelCategory) => category === "all" || category === key;

  const remove = async () => {
    if (!(await confirm({
      title: t("models.provider.removeTitle"),
      message: t("models.provider.removeMessage", { name: providerName }),
      confirmLabel: t("models.common.delete"),
      danger: true,
    }))) {
      return;
    }
    try {
      await removeLlmProvider(profile.id);
    } catch (reason) {
      setError(t("models.provider.removeFailed", { reason: String(reason) }));
    }
  };

  return (
    <>
      <InspectorHeader
        title={(
          <span className="inline-flex items-center gap-2.5">
            <ProviderIcon provider={profile} className="h-5 w-5" />
            <span>{providerName}</span>
          </span>
        )}
        right={removable && (
          <IconButton
            size="sm"
            variant="dangerText"
            label={t("models.provider.removeAria")}
            onClick={() => void remove()}
          >
            <Trash2 className="h-4 w-4" strokeWidth={1.75} aria-hidden />
          </IconButton>
        )}
      />
      <InspectorBody>
        {error && <p role="alert" className="text-xs text-[var(--color-err)]">{error}</p>}
        {isAcp ? <AcpConnectionGroup key={profile.id} profile={profile} simple={simple} /> : <CredentialsGroup key={profile.id} profile={profile} />}
        {categories.length > 0 && (
          <div className="flex items-center gap-2">
            {categories.length > 1 && (
              <Tabs<ModelCategory>
                variant="view"
                ariaLabel={t("models.provider.filterByCategoryAria")}
                tabs={[{ key: "all", label: t("models.common.all") }, ...categories.map((item) => ({ key: item.key, label: `${item.label} ${item.shown}` }))]}
                active={category}
                onChange={setCategory}
              />
            )}
            <div className="relative min-w-0 flex-1">
              <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-[var(--color-fg-faint)]" aria-hidden />
              <Input
                value={query}
                aria-label={t("models.provider.searchModels")}
                placeholder={t("models.provider.searchModels")}
                onChange={(event) => setQuery(event.target.value)}
                className="pl-9"
              />
            </div>
          </div>
        )}
        {showCategory("asr") && asrModels.length > 0 && (
          <ModelSwitchGroup title={t("models.provider.asrModelsTitle")} capability="asr" profile={profile} models={asrModels} query={query} />
        )}
        {showCategory("translation") && translationModels.length > 0 && (
          <ModelSwitchGroup title={t("models.provider.translationModelsTitle")} capability="translation" profile={profile} models={translationModels} query={query} />
        )}
        {showCategory("liveInterpret") && liveInterpretModels.length > 0 && (
          <ModelSwitchGroup title={t("models.provider.liveInterpretModelsTitle")} capability="liveInterpret" profile={profile} models={liveInterpretModels} query={query} />
        )}
        {hasLlm && showCategory("llm") && <LlmModelsGroup profile={profile} query={query} />}
        {profile.kind === "sdk:bailian" && <BailianAdvancedSettings profile={profile} />}
      </InspectorBody>
      {dialog}
    </>
  );
}
