import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { Field } from "@/components/ui/Field";
import { Input, Select } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { ProviderIcon } from "@/components/ui/ProviderIcon";
import { SecretInput } from "@/components/ui/SecretInput";
import { recommendedLlmModels } from "@/features/models/recommendedLlmModels";
import { LLM_PROVIDER_PRESETS as PRESETS } from "@/features/models/llmPresets";
import { ApiKeyLink } from "@/features/settings/apiKeyLinks";
import { useT } from "@/i18n";
import { useProviderStore } from "@/store/useProviderStore";


export function AddProviderModal({ open, onClose, onAdded, onOpenPlugins }: {
  open: boolean;
  onClose: () => void;
  onAdded: (providerId: string) => void;
  onOpenPlugins?: () => void;
}) {
  const t = useT();
  const add = useProviderStore((state) => state.addLlmProvider);
  const [adapter, setAdapter] = useState<string>(PRESETS[0].adapter);
  const [apiKey, setApiKey] = useState("");
  const [endpoint, setEndpoint] = useState("");
  const [error, setError] = useState("");
  const [adding, setAdding] = useState(false);
  const preset = PRESETS.find((item) => item.adapter === adapter) ?? PRESETS[0];
  const endpointValid = adapter !== "custom" || /^https?:\/\//.test(endpoint.trim());

  const close = () => {
    setApiKey("");
    setEndpoint("");
    setError("");
    onClose();
  };

  const submit = async () => {
    setAdding(true);
    try {
      const model = "model" in preset ? preset.model : (recommendedLlmModels(`llm:${adapter}`)[0]?.id ?? "");
      const profile = await add({ adapter, displayName: preset.name, model, apiKey: apiKey.trim(), endpoint });
      close();
      onAdded(profile.id);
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
          <Button size="sm" variant="primary" onClick={() => void submit()} disabled={adding || !apiKey.trim() || !endpointValid}>
            {adding ? t("models.addProvider.adding") : t("models.addProvider.add")}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-4">
        <Field label={t("models.addProvider.service")}>
          <Select
            value={adapter}
            renderOptionIcon={(value) => <ProviderIcon provider={{ adapter: value }} className="h-4 w-4" />}
            onChange={(event) => { setAdapter(event.target.value); setEndpoint(""); setError(""); }}
          >
            {PRESETS.map((item) => <option key={item.adapter} value={item.adapter}>{item.name}</option>)}
          </Select>
        </Field>
        {adapter === "custom" && (
          <Field label={t("models.addProvider.endpoint")} hint={t("models.addProvider.endpointHint")}>
            <Input value={endpoint} placeholder="https://example.com/v1/" onChange={(event) => setEndpoint(event.target.value)} />
          </Field>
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
        {error && <p role="alert" className="text-xs text-[var(--color-err)]">{error}</p>}
        {onOpenPlugins && (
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
