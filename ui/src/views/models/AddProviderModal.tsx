import { useEffect, useState } from "react";
import { Button } from "@/components/ui/Button";
import { Field } from "@/components/ui/Field";
import { Input, Select } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { ProviderIcon } from "@/components/ui/ProviderIcon";
import { SecretInput } from "@/components/ui/SecretInput";
import { Tabs } from "@/components/ui/Tabs";
import { parseCliArgs } from "@/features/models/providerModels";
import { recommendedLlmModels } from "@/features/models/recommendedLlmModels";
import { LLM_PROVIDER_PRESETS as PRESETS } from "@/features/models/llmPresets";
import { ApiKeyLink } from "@/features/settings/apiKeyLinks";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { useProviderStore, type AcpPresetStatus } from "@/store/useProviderStore";

type ProviderKindTab = "cloud" | "agent";

const FALLBACK_ACP_PRESETS: AcpPresetStatus[] = [
  { id: "codex", name: "Codex", detected: false, runtimeLabel: "", missingHint: "", needsNode: true, complianceWarning: false, complianceNote: "" },
  { id: "antigravity", name: "Antigravity", detected: false, runtimeLabel: "", missingHint: "", needsNode: false, complianceWarning: false, complianceNote: "" },
  { id: "claude", name: "Claude Code", detected: false, runtimeLabel: "", missingHint: "", needsNode: true, complianceWarning: true, complianceNote: "" },
  { id: "custom", name: "Custom Agent", detected: true, runtimeLabel: "", missingHint: "", needsNode: false, complianceWarning: false, complianceNote: "" },
];

export function AddProviderModal({ open, onClose, onAdded, onOpenPlugins }: {
  open: boolean;
  onClose: () => void;
  onAdded: (providerId: string) => void;
  onOpenPlugins?: () => void;
}) {
  const t = useT();
  const add = useProviderStore((state) => state.addLlmProvider);
  const addAcp = useProviderStore((state) => state.addAcpProvider);
  const detectAcpPresets = useProviderStore((state) => state.detectAcpPresets);
  const [tab, setTab] = useState<ProviderKindTab>("cloud");
  const [adapter, setAdapter] = useState<string>(PRESETS[0].adapter);
  const [customLlmName, setCustomLlmName] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [endpoint, setEndpoint] = useState("");
  const [acpPresets, setAcpPresets] = useState<AcpPresetStatus[]>(FALLBACK_ACP_PRESETS);
  const [acpLoaded, setAcpLoaded] = useState(false);
  const [acpPresetId, setAcpPresetId] = useState<string>("codex");
  const [customName, setCustomName] = useState("");
  const [customCommand, setCustomCommand] = useState("");
  const [customArgs, setCustomArgs] = useState("");
  const [error, setError] = useState("");
  const [adding, setAdding] = useState(false);

  const preset = PRESETS.find((item) => item.adapter === adapter) ?? PRESETS[0];
  const endpointValid = adapter !== "custom" || /^https?:\/\//.test(endpoint.trim());
  const selectedAcp = acpPresets.find((item) => item.id === acpPresetId) ?? acpPresets[0];
  const acpValid = acpPresetId !== "custom" || Boolean(customCommand.trim());
  const canSubmit = tab === "cloud" ? Boolean(apiKey.trim()) && endpointValid : acpValid;

  useEffect(() => {
    if (!open) return;
    let alive = true;
    void detectAcpPresets()
      .then((list) => {
        if (alive && Array.isArray(list) && list.length > 0) setAcpPresets(list);
      })
      .catch(() => { /* 检测失败保留预设列表 */ })
      .finally(() => {
        if (alive) setAcpLoaded(true);
      });
    return () => { alive = false; };
  }, [open, detectAcpPresets]);

  const close = () => {
    setCustomLlmName("");
    setApiKey("");
    setEndpoint("");
    setCustomName("");
    setCustomCommand("");
    setCustomArgs("");
    setError("");
    onClose();
  };

  const submit = async () => {
    setAdding(true);
    setError("");
    try {
      if (tab === "cloud") {
        const model = "model" in preset ? preset.model : (recommendedLlmModels(`llm:${adapter}`)[0]?.id ?? "");
        const displayName = adapter === "custom" ? (customLlmName.trim() || preset.name) : preset.name;
        const profile = await add({ adapter, displayName, model, apiKey: apiKey.trim(), endpoint });
        close();
        onAdded(profile.id);
      } else {
        const args = parseCliArgs(customArgs);
        const profile = await addAcp({
          preset: acpPresetId,
          displayName: acpPresetId === "custom" ? customName.trim() : selectedAcp?.name,
          command: acpPresetId === "custom" ? customCommand.trim() : undefined,
          args: acpPresetId === "custom" ? args : undefined,
          keepLoaded: true,
        });
        close();
        onAdded(profile.id);
      }
    } catch (reason) {
      setError(t("models.addProvider.addFailed", { reason: String(reason) }));
    } finally {
      setAdding(false);
    }
  };

  const [moreBefore, moreAfter = ""] = t("models.addProvider.moreProvidersHint").split("{link}");

  return (
    <Modal
      open={open}
      onClose={close}
      title={t("models.addProvider.title")}
      ariaLabel={t("models.addProvider.title")}
      className="max-w-xl"
      footer={
        <>
          <Button size="sm" onClick={close} disabled={adding}>{t("models.common.cancel")}</Button>
          <Button size="sm" variant="primary" onClick={() => void submit()} disabled={adding || !canSubmit}>
            {adding
              ? (tab === "agent" ? t("models.addProvider.connectingAgent") : t("models.addProvider.adding"))
              : (tab === "agent" ? t("models.addProvider.addAgent") : t("models.addProvider.add"))}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-4">
        <Tabs<ProviderKindTab>
          variant="view"
          ariaLabel={t("models.addProvider.kindTabsAria")}
          tabs={[
            { key: "cloud", label: t("models.addProvider.tabCloud") },
            { key: "agent", label: t("models.addProvider.tabAgent") },
          ]}
          active={tab}
          onChange={(next) => { setTab(next); setError(""); }}
        />

        {tab === "cloud" ? (
          <>
            <Field label={t("models.addProvider.service")}>
              <Select
                value={adapter}
                renderOptionIcon={(value) => <ProviderIcon provider={{ adapter: value }} className="h-4 w-4" />}
                onChange={(event) => { setAdapter(event.target.value); setCustomLlmName(""); setEndpoint(""); setError(""); }}
              >
                {PRESETS.map((item) => <option key={item.adapter} value={item.adapter}>{item.name}</option>)}
              </Select>
            </Field>
            {adapter === "custom" && (
              <>
                <Field label={t("models.addProvider.customName")} controlId="new-llm-custom-name">
                  <Input
                    id="new-llm-custom-name"
                    value={customLlmName}
                    maxLength={80}
                    placeholder={t("models.addProvider.customNamePlaceholder")}
                    onChange={(event) => setCustomLlmName(event.target.value)}
                  />
                </Field>
                <Field label={t("models.addProvider.endpoint")} hint={t("models.addProvider.endpointHint")}>
                  <Input value={endpoint} placeholder="https://example.com/v1/" onChange={(event) => setEndpoint(event.target.value)} />
                </Field>
              </>
            )}
            <Field
              label={t("models.addProvider.apiKey")}
              controlId="new-llm-api-key"
              actions={preset.apiKeyUrl && (
                <ApiKeyLink
                  url={preset.apiKeyUrl}
                  label={t("models.addProvider.getApiKey", { name: preset.name })}
                  onError={(reason) => setError(t("models.common.openKeyPageFailed", { reason }))}
                />
              )}
            >
              <SecretInput
                id="new-llm-api-key"
                required
                autoComplete="new-password"
                draftValue={apiKey}
                hasStoredValue={false}
                onDraftChange={setApiKey}
              />
            </Field>
          </>
        ) : (
          <div className="flex flex-col gap-3">
            <div role="radiogroup" aria-label={t("models.addProvider.selectAgentAria")} className="flex flex-col gap-1.5">
              {acpPresets.map((item) => {
                const active = item.id === acpPresetId;
                const displayName = item.id === "custom" ? t("models.acp.customName") : item.name;
                const subtitle = item.id === "custom"
                  ? t("models.acp.customHint")
                  : acpLoaded && !item.detected
                    ? (item.missingHint || t("models.acp.notDetected"))
                    : "";
                return (
                  <button
                    key={item.id}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    onClick={() => { setAcpPresetId(item.id); setError(""); }}
                    className={cn(
                      "flex w-full items-center justify-between gap-3 rounded-[var(--radius-md)] border px-3 py-2.5 text-left transition-colors duration-[var(--dur-fast)]",
                      active
                        ? "border-[var(--color-accent)] bg-[color-mix(in_srgb,var(--color-accent)_8%,transparent)]"
                        : "border-[var(--color-line)] hover:bg-[var(--color-surface-hover)]",
                    )}
                  >
                    <span className="flex min-w-0 items-center gap-2.5">
                      <ProviderIcon provider={{ kind: `acp:${item.id}` }} className="h-5 w-5" />
                      <span className="min-w-0">
                        <span className="block truncate text-[13px] font-medium text-[var(--color-fg)]">{displayName}</span>
                        {subtitle && (
                          <span className="block truncate text-[11px] text-[var(--color-fg-subtle)]">
                            {subtitle}
                          </span>
                        )}
                      </span>
                    </span>
                    {item.id !== "custom" && acpLoaded && (
                      <span
                        className={cn(
                          "shrink-0 rounded-[var(--radius-xs)] px-1.5 py-0.5 text-[11px]",
                          item.detected
                            ? "bg-[color-mix(in_srgb,var(--color-ok)_12%,transparent)] text-[var(--color-ok)]"
                            : "bg-[var(--color-surface-2)] text-[var(--color-fg-subtle)]",
                        )}
                      >
                        {item.detected ? t("models.acp.statusDetected") : t("models.acp.statusMissing")}
                      </span>
                    )}
                  </button>
                );
              })}
            </div>

            {selectedAcp?.complianceWarning && selectedAcp.complianceNote && (
              <p className="text-xs leading-relaxed text-[var(--color-warn)]">
                {selectedAcp.complianceNote}
              </p>
            )}

            {acpPresetId === "custom" && (
              <div className="flex flex-col gap-3 pt-1">
                <Field label={t("models.acp.customNameLabel")}>
                  <Input
                    value={customName}
                    placeholder={t("models.acp.customNamePlaceholder")}
                    onChange={(event) => setCustomName(event.target.value)}
                  />
                </Field>
                <Field label={t("models.acp.commandLabel")} hint={t("models.acp.commandHint")}>
                  <Input
                    value={customCommand}
                    placeholder="npx"
                    onChange={(event) => setCustomCommand(event.target.value)}
                  />
                </Field>
                <Field label={t("models.acp.argsLabel")}>
                  <Input
                    value={customArgs}
                    placeholder="@example/my-agent-acp --acp"
                    onChange={(event) => setCustomArgs(event.target.value)}
                  />
                </Field>
              </div>
            )}
          </div>
        )}

        {error && <p role="alert" className="text-xs text-[var(--color-err)]">{error}</p>}
        {tab === "cloud" && onOpenPlugins && (
          <p className="text-xs text-[var(--color-fg-subtle)]">
            {moreBefore}
            <button
              type="button"
              onClick={onOpenPlugins}
              className="cursor-pointer font-medium text-[var(--color-accent-text)] underline-offset-2 hover:underline"
            >
              {t("models.addProvider.pluginsLink")}
            </button>
            {moreAfter}
          </p>
        )}
      </div>
    </Modal>
  );
}
