import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { Group } from "@/components/ui/Group";
import { Textarea } from "@/components/ui/Input";
import { useT } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";
import { ACTIVE_APP_CONTEXT_PLACEHOLDER, useDictPrefs } from "@/store/useDictPrefs";

/** 用当前的智能模型和模板试跑一段口述原文；只显示结果，不输入到别的软件，也不进历史。 */
export function SmartPreviewPanel() {
  const t = useT();
  const prefs = useDictPrefs((state) => state.prefs);
  const template = prefs.smartTemplates.find((item) => item.id === prefs.smartTemplateId) ?? prefs.smartTemplates[0];
  const [input, setInput] = useState(() => t("developer.smartPreview.sampleInput"));
  const [context, setContext] = useState(() => t("developer.smartPreview.sampleContext"));
  const [output, setOutput] = useState("");
  const [running, setRunning] = useState(false);
  const [message, setMessage] = useState("");
  const usesContext = Boolean(template?.prompt.includes(ACTIVE_APP_CONTEXT_PLACEHOLDER));

  const run = async () => {
    if (!template) return;
    setRunning(true);
    setMessage("");
    try {
      setOutput(await cmd<string>(CMD.previewSmartText, {
        text: input,
        prompt: template.prompt,
        providerId: prefs.smartLlmProviderId,
        model: prefs.smartLlmModel,
        activeAppContext: usesContext ? context : undefined,
      }));
    } catch (error) {
      setMessage(t("developer.smartPreview.runFailed", { error: String(error) }));
    } finally {
      setRunning(false);
    }
  };

  return (
    <Group
      title={t("developer.smartPreview.title")}
      right={<Button size="sm" variant="primary" disabled={running || !template} onClick={() => void run()}>{running ? t("developer.smartPreview.running") : t("developer.smartPreview.run")}</Button>}
    >
      <p className="px-3.5 pt-3 text-xs text-[var(--color-fg-muted)]">{t("developer.smartPreview.description", { template: template?.name ?? "" })}</p>
      <label className="flex flex-col gap-2 p-3.5">
        <span className="text-xs text-[var(--color-fg-subtle)]">{t("developer.smartPreview.inputLabel")}</span>
        <Textarea rows={4} value={input} onChange={(event) => setInput(event.target.value)} />
      </label>
      {usesContext && (
        <label className="flex flex-col gap-2 p-3.5">
          <span className="text-xs text-[var(--color-fg-subtle)]">{t("developer.smartPreview.contextLabel")}</span>
          <Textarea rows={4} value={context} onChange={(event) => setContext(event.target.value)} />
        </label>
      )}
      <label className="flex flex-col gap-2 p-3.5">
        <span className="text-xs text-[var(--color-fg-subtle)]">{t("developer.smartPreview.outputLabel")}</span>
        <Textarea rows={4} readOnly value={output} />
      </label>
      {message && <p role="alert" className="px-3.5 pb-3 text-xs text-[var(--color-err)]">{message}</p>}
    </Group>
  );
}
