import { useEffect, useState } from "react";
import { Check, Copy, Sparkles } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, Reveal, Row, SubRows } from "@/components/ui/Group";
import { Switch } from "@/components/ui/Switch";
import { useT } from "@/i18n";
import { copyText } from "@/lib/clipboard";
import { CMD, cmd, type McpStatus, type PersonaProposal } from "@/lib/tauri";
import { DEFAULT_HOTWORD_WEIGHT, MAX_HOTWORDS, useCustomizationStore } from "@/store/useCustomizationStore";
import { useDictPrefs } from "@/store/useDictPrefs";
import { notify, notifyError } from "@/store/useToastStore";

/** 设置页（简洁与专业模式共用）：本地 stdio MCP 接入开关、一键复制配置 JSON 与分析提示词。 */
export function McpIntegrationSection() {
  const t = useT();
  const [status, setStatus] = useState<McpStatus | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let active = true;
    void cmd<McpStatus>(CMD.getMcpStatus)
      .then((res) => {
        if (active) setStatus(res);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, []);

  const toggleEnabled = async (next: boolean) => {
    setSaving(true);
    try {
      const updated = await cmd<McpStatus>(CMD.setMcpEnabled, { enabled: next });
      setStatus(updated);
      notify(next ? t("settings.mcp.enabledToast") : t("settings.mcp.disabledToast"));
    } catch (error) {
      notifyError(t("settings.mcp.saveFailed", { error: String(error) }));
    } finally {
      setSaving(false);
    }
  };

  const copyConfig = () => {
    if (!status?.configJson) return;
    copyText(status.configJson);
    notify(t("settings.mcp.configCopied"));
  };

  const copyPrompt = () => {
    copyText(t("settings.mcp.analysisPrompt"));
    notify(t("settings.mcp.promptCopied"));
  };

  return (
    <Group title={t("settings.mcp.groupTitle")}>
      <Row
        label={t("settings.mcp.enableLabel")}
        hint={t("settings.mcp.enableHint")}
        message={
          status?.enabled && !status.binaryReady ? (
            <span role="status" className="text-[var(--color-warn)]">
              {t("settings.mcp.binaryMissing")}
            </span>
          ) : status?.pendingProposal ? (
            <span role="status" className="text-[var(--color-accent-text)]">
              {t("settings.mcp.pendingProposalNotice")}
            </span>
          ) : undefined
        }
      >
        <Switch
          checked={Boolean(status?.enabled)}
          disabled={saving || !status}
          label={t("settings.mcp.enableLabel")}
          onChange={(value) => void toggleEnabled(value)}
        />
      </Row>
      <Reveal open={Boolean(status?.enabled)}>
        <SubRows>
          <Row
            label={t("settings.mcp.clientConfig")}
            hint={t("settings.mcp.clientConfigHint")}
          >
            <Button size="sm" variant="text" onClick={copyConfig}>
              <Copy className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>{t("settings.mcp.copyConfig")}</span>
            </Button>
          </Row>
          <Row
            label={t("settings.mcp.promptLabel")}
            hint={t("settings.mcp.promptHint")}
          >
            <Button size="sm" variant="text" onClick={copyPrompt}>
              <Sparkles className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>{t("settings.mcp.copyPrompt")}</span>
            </Button>
          </Row>
        </SubRows>
      </Reveal>
    </Group>
  );
}

/** 展示外部 AI（MCP）提交的个性设定更新建议，供用户预览后一键应用或忽略。 */
export function PersonaProposalBanner({
  open = true,
  className = "",
}: {
  open?: boolean;
  className?: string;
}) {
  const t = useT();
  const [proposal, setProposal] = useState<PersonaProposal | null>(null);
  const [applying, setApplying] = useState(false);

  useEffect(() => {
    if (!open) return;
    let active = true;
    void cmd<PersonaProposal | null>(CMD.getPersonaProposal)
      .then((res) => {
        if (active) setProposal(res);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [open]);

  if (!proposal) return null;

  const applyProposal = async () => {
    setApplying(true);
    try {
      const customStore = useCustomizationStore.getState();
      if (proposal.addHotwords.length > 0 || proposal.contextTemplate) {
        await customStore.patch((current) => {
          const existingLower = new Set(current.hotwords.map((h) => h.text.trim().toLowerCase()));
          const added = proposal.addHotwords
            .map((w) => w.trim())
            .filter((w) => w.length > 0 && !existingLower.has(w.toLowerCase()))
            .map((text) => ({ text, weight: DEFAULT_HOTWORD_WEIGHT }));
          const mergedHotwords = [...added, ...current.hotwords].slice(0, MAX_HOTWORDS);
          return {
            hotwords: mergedHotwords,
            ...(proposal.contextTemplate ? { contextTemplate: proposal.contextTemplate } : {}),
          };
        });
      }
      if (proposal.addReplaceRules.length > 0) {
        await useDictPrefs.getState().patch((current) => {
          const existingFinds = new Set(
            current.localRules
              .filter((r) => r.mode === "find")
              .map((r) => (r.find ?? "").trim().toLowerCase()),
          );
          const addedRules = proposal.addReplaceRules
            .filter((r) => !existingFinds.has(r.find.trim().toLowerCase()))
            .map((r) => ({
              id: crypto.randomUUID(),
              enabled: true,
              name: "",
              pattern: "",
              flags: "gi",
              replacement: r.replacement,
              mode: "find" as const,
              find: r.find,
            }));
          return {
            localRulesEnabled: true,
            localRules: [...current.localRules, ...addedRules],
          };
        });
      }
      await cmd(CMD.dismissPersonaProposal);
      setProposal(null);
      notify(t("settings.mcp.proposalApplied"));
    } catch (error) {
      notifyError(t("settings.mcp.proposalApplyFailed", { error: String(error) }));
    } finally {
      setApplying(false);
    }
  };

  const dismissProposal = async () => {
    try {
      await cmd(CMD.dismissPersonaProposal);
      setProposal(null);
    } catch (error) {
      notifyError(t("settings.mcp.proposalDismissFailed", { error: String(error) }));
    }
  };

  return (
    <div
      role="region"
      aria-label={t("settings.mcp.proposalAriaLabel")}
      className={`rounded-[var(--radius-md)] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)] px-4 py-3 text-xs space-y-2 ${className}`}
    >
      <div className="flex items-start justify-between gap-3">
        <div className="space-y-1 min-w-0">
          <div className="flex items-center gap-1.5 font-semibold text-[var(--color-accent-text)]">
            <Sparkles className="h-3.5 w-3.5 flex-none" strokeWidth={1.75} aria-hidden />
            <span>{t("settings.mcp.proposalTitle")}</span>
          </div>
          <p className="text-[var(--color-fg)] leading-relaxed">{proposal.summary}</p>
        </div>
        <div className="flex flex-none items-center gap-1.5">
          <Button size="sm" variant="text" disabled={applying} onClick={() => void dismissProposal()}>
            {t("settings.mcp.proposalDismiss")}
          </Button>
          <Button size="sm" variant="primary" disabled={applying} onClick={() => void applyProposal()}>
            <Check className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
            <span>{t("settings.mcp.proposalApply")}</span>
          </Button>
        </div>
      </div>

      <div className="space-y-1 text-[var(--color-fg-muted)]">
        {proposal.addHotwords.length > 0 && (
          <p>
            <span className="font-medium text-[var(--color-fg)]">{t("settings.mcp.proposalHotwords")}</span>
            {proposal.addHotwords.join(t("settings.mcp.proposalHotwordsSep"))}
          </p>
        )}
        {proposal.contextTemplate && (
          <p>
            <span className="font-medium text-[var(--color-fg)]">{t("settings.mcp.proposalContext")}</span>
            {proposal.contextTemplate}
          </p>
        )}
        {proposal.addReplaceRules.length > 0 && (
          <p>
            <span className="font-medium text-[var(--color-fg)]">{t("settings.mcp.proposalRules")}</span>
            {proposal.addReplaceRules.map((r) => `${r.find} → ${r.replacement}`).join(t("settings.mcp.proposalRulesSep"))}
          </p>
        )}
      </div>
    </div>
  );
}
