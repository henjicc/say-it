import { useEffect, useState } from "react";
import { X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Input } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { RunningAppPicker } from "@/features/dictation/RunningAppPicker";
import { useDictPrefs, type AutoIntentAction } from "@/store/useDictPrefs";

interface IntentOption {
  key: AutoIntentAction;
  label: string;
  hint: string;
}

const INTENT_OPTIONS: readonly IntentOption[] = [
  {
    key: "edit",
    label: "选区改写",
    hint: "选中文本后，按口述要求改写、精简、加标点或换语气。",
  },
  {
    key: "translate",
    label: "翻译",
    hint: "翻译选中的句子或段落，或直接说“翻译成英文…”翻译口述内容。",
  },
  {
    key: "define",
    label: "查词",
    hint: "选中单词、缩写或短语时，在独立窗口显示词典释义。",
  },
  {
    key: "ask",
    label: "智能助手",
    hint: "默认关闭。开启后，提问或焦点不可输入时会自动转给智能助手；关闭后仅通过专属快捷键唤起。",
  },
];

function normalizeAppEntry(raw: string): string {
  return raw.trim().toLowerCase();
}

export function AutoIntentConfigModal({
  open,
  onClose,
  simple = false,
}: {
  open: boolean;
  onClose: () => void;
  simple?: boolean;
}) {
  const disabled = useDictPrefs((state) => state.prefs.smartAutoIntentDisabled);
  const blockedApps = useDictPrefs((state) => state.prefs.smartAutoIntentBlockedApps);
  const patch = useDictPrefs((state) => state.patch);
  const [draftApp, setDraftApp] = useState("");

  useEffect(() => {
    if (!open) setDraftApp("");
  }, [open]);

  const toggleAction = (action: AutoIntentAction, enabled: boolean) => {
    void patch((current) => {
      const next = enabled
        ? current.smartAutoIntentDisabled.filter((item) => item !== action)
        : Array.from(new Set([...current.smartAutoIntentDisabled, action]));
      return { smartAutoIntentDisabled: next };
    });
  };

  const addBlockedApp = (raw: string) => {
    const entry = normalizeAppEntry(raw);
    if (!entry) return;
    void patch((current) => ({
      smartAutoIntentBlockedApps: Array.from(
        new Set([...current.smartAutoIntentBlockedApps, entry]),
      ).slice(0, 100),
    }));
  };

  const removeBlockedApp = (target: string) => {
    void patch((current) => ({
      smartAutoIntentBlockedApps: current.smartAutoIntentBlockedApps.filter(
        (item) => item !== target,
      ),
    }));
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={simple ? "自动识别触发范围" : "自动识别意图配置"}
      className="max-w-lg"
      footer={(
        <Button size="sm" variant="primary" onClick={onClose}>
          完成
        </Button>
      )}
    >
      <div className="flex flex-col gap-6">
        <Group
          title="允许自动触发"
          description="关闭某项后，语音输入快捷键不会自动触发它，仍可通过「助手」中的专属快捷键使用。"
        >
          {INTENT_OPTIONS.map((option) => {
            const enabled = !disabled.includes(option.key);
            return (
              <Row
                key={option.key}
                label={option.label}
                hint={option.hint}
                controlId={`auto-intent-action-${option.key}`}
              >
                <Switch
                  id={`auto-intent-action-${option.key}`}
                  label={option.label}
                  checked={enabled}
                  onChange={(checked) => toggleAction(option.key, checked)}
                />
              </Row>
            );
          })}
        </Group>

        {!simple && (
          <Group
            title="忽略软件名单"
            description="在这些软件里使用语音输入时，跳过自动意图识别，只做听写与润色。"
          >
            <div className="flex flex-col gap-3 py-1">
              <RunningAppPicker
                label="从运行中或本地软件添加"
                placeholder="选择要忽略的软件…"
                value=""
                onSelect={(selection) => {
                  addBlockedApp(selection.processName || selection.appName);
                }}
              />
              <div className="flex items-center gap-2">
                <Input
                  size="sm"
                  className="min-w-0 flex-1"
                  aria-label="手动输入忽略软件名"
                  placeholder="也可输入进程名或应用名（如 WindowsTerminal.exe）"
                  value={draftApp}
                  onChange={(event) => setDraftApp(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && draftApp.trim()) {
                      event.preventDefault();
                      addBlockedApp(draftApp);
                      setDraftApp("");
                    }
                  }}
                />
                <Button
                  size="sm"
                  variant="ghost"
                  className="shrink-0 whitespace-nowrap"
                  disabled={!draftApp.trim()}
                  onClick={() => {
                    addBlockedApp(draftApp);
                    setDraftApp("");
                  }}
                >
                  添加
                </Button>
              </div>
              {blockedApps.length === 0 ? (
                <p className="py-1 text-xs text-[var(--color-fg-subtle)]">
                  暂无忽略软件。
                </p>
              ) : (
                <ul className="flex flex-col" aria-label="已忽略软件列表">
                  {blockedApps.map((app) => (
                    <li
                      key={app}
                      className="flex min-h-[34px] items-center justify-between gap-2 rounded-[var(--radius-sm)] px-2 text-[13px] text-[var(--color-fg)] hover:bg-[var(--color-row-hover)]"
                    >
                      <span className="truncate select-text">{app}</span>
                      <IconButton
                        label={`移除 ${app}`}
                        onClick={() => removeBlockedApp(app)}
                      >
                        <X className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                      </IconButton>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </Group>
        )}
      </div>
    </Modal>
  );
}
