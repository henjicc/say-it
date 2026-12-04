import { useEffect, useState } from "react";
import { Check, Copy, Sparkles } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, Reveal, Row, SubRows } from "@/components/ui/Group";
import { Switch } from "@/components/ui/Switch";
import { copyText } from "@/lib/clipboard";
import { CMD, cmd, type McpStatus, type PersonaProposal } from "@/lib/tauri";
import { DEFAULT_HOTWORD_WEIGHT, MAX_HOTWORDS, useCustomizationStore } from "@/store/useCustomizationStore";
import { useDictPrefs } from "@/store/useDictPrefs";
import { notify, notifyError } from "@/store/useToastStore";

const ANALYSIS_PROMPT =
  "请使用 sayit MCP 工具：先调用 get_recent_dictations（读取我最近 30 天的听写记录）和 get_persona_settings（读取当前个性设定），分析我的高频专有名词、行业/工作背景以及常见口误/听错词，然后调用 propose_persona_update 为我生成一份精炼的「常用词 + 个人背景 + 自动替换规则」优化建议。";

/** 设置页（简洁与专业模式共用）：本地 stdio MCP 接入开关、一键复制配置 JSON 与分析提示词。 */
export function McpIntegrationSection() {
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
      notify(next ? "已开启外部 AI 连接（MCP）" : "已关闭外部 AI 连接（MCP）");
    } catch (error) {
      notifyError(`保存 MCP 状态失败：${String(error)}`);
    } finally {
      setSaving(false);
    }
  };

  const copyConfig = () => {
    if (!status?.configJson) return;
    copyText(status.configJson);
    notify("已复制 MCP 配置 JSON");
  };

  const copyPrompt = () => {
    copyText(ANALYSIS_PROMPT);
    notify("已复制分析提示词，粘贴给外部 AI 即可生成个性设定建议");
  };

  return (
    <Group title="外部 AI 连接（MCP）">
      <Row
        label="启用本地 MCP 服务"
        hint="允许 Claude Code、Cursor、Antigravity 等外部 AI 通过本地 stdio 读取近期听写习惯并提交「个性设定」优化建议，不会直接覆盖你的配置。"
        message={
          status?.enabled && !status.binaryReady ? (
            <span role="status" className="text-[var(--color-warn)]">
              尚未检测到 sayit-mcp 可执行文件，开发环境下运行 cargo build --bin sayit-mcp 后即可使用。
            </span>
          ) : status?.pendingProposal ? (
            <span role="status" className="text-[var(--color-accent-text)]">
              收到一条外部 AI 的个性设定建议，请打开「个性设定」或「词库」查看并应用。
            </span>
          ) : undefined
        }
      >
        <Switch
          checked={Boolean(status?.enabled)}
          disabled={saving || !status}
          label="启用本地 MCP 服务"
          onChange={(value) => void toggleEnabled(value)}
        />
      </Row>
      <Reveal open={Boolean(status?.enabled)}>
        <SubRows>
          <Row
            label="客户端配置"
            hint="复制到 Claude Desktop、Cursor、Antigravity 或 Claude Code 的 mcpServers 配置中即可连接。"
          >
            <Button size="sm" variant="text" onClick={copyConfig}>
              <Copy className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>复制配置 JSON</span>
            </Button>
          </Row>
          <Row
            label="一键分析提示词"
            hint="连上后把这段提示词发给外部 AI，它会自动分析你的历史听写并生成个性设定建议。"
          >
            <Button size="sm" variant="text" onClick={copyPrompt}>
              <Sparkles className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>复制提示词</span>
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
      notify("已应用外部 AI 的个性设定建议");
    } catch (error) {
      notifyError(`应用建议失败：${String(error)}`);
    } finally {
      setApplying(false);
    }
  };

  const dismissProposal = async () => {
    try {
      await cmd(CMD.dismissPersonaProposal);
      setProposal(null);
    } catch (error) {
      notifyError(`忽略建议失败：${String(error)}`);
    }
  };

  return (
    <div
      role="region"
      aria-label="外部 AI 个性设定建议"
      className={`rounded-[var(--radius-md)] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)] px-4 py-3 text-xs space-y-2 ${className}`}
    >
      <div className="flex items-start justify-between gap-3">
        <div className="space-y-1 min-w-0">
          <div className="flex items-center gap-1.5 font-semibold text-[var(--color-accent-text)]">
            <Sparkles className="h-3.5 w-3.5 flex-none" strokeWidth={1.75} aria-hidden />
            <span>收到外部 AI 的个性设定建议</span>
          </div>
          <p className="text-[var(--color-fg)] leading-relaxed">{proposal.summary}</p>
        </div>
        <div className="flex flex-none items-center gap-1.5">
          <Button size="sm" variant="text" disabled={applying} onClick={() => void dismissProposal()}>
            忽略
          </Button>
          <Button size="sm" variant="primary" disabled={applying} onClick={() => void applyProposal()}>
            <Check className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
            <span>应用建议</span>
          </Button>
        </div>
      </div>

      <div className="space-y-1 text-[var(--color-fg-muted)]">
        {proposal.addHotwords.length > 0 && (
          <p>
            <span className="font-medium text-[var(--color-fg)]">新增常用词：</span>
            {proposal.addHotwords.join("、")}
          </p>
        )}
        {proposal.contextTemplate && (
          <p>
            <span className="font-medium text-[var(--color-fg)]">更新个人背景：</span>
            {proposal.contextTemplate}
          </p>
        )}
        {proposal.addReplaceRules.length > 0 && (
          <p>
            <span className="font-medium text-[var(--color-fg)]">新增自动替换：</span>
            {proposal.addReplaceRules.map((r) => `${r.find} → ${r.replacement}`).join("；")}
          </p>
        )}
      </div>
    </div>
  );
}
