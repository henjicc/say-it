import { useEffect, useMemo, useState } from "react";
import { useT } from "@/i18n";
import { X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Input } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { isImeComposing } from "@/lib/ime";
import { RunningAppPicker } from "@/features/dictation/RunningAppPicker";
import { useDictPrefs, type AutoIntentAction } from "@/store/useDictPrefs";

interface IntentOption {
  key: AutoIntentAction;
  label: string;
  hint: string;
}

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
  const t = useT();
  const disabled = useDictPrefs((state) => state.prefs.smartAutoIntentDisabled);
  const blockedApps = useDictPrefs((state) => state.prefs.smartAutoIntentBlockedApps);
  const patch = useDictPrefs((state) => state.patch);
  const [draftApp, setDraftApp] = useState("");

  const intentOptions = useMemo<readonly IntentOption[]>(() => [
    {
      key: "edit",
      label: t("dictation.autoIntent.action.edit"),
      hint: t("dictation.autoIntent.action.editHint"),
    },
    {
      key: "translate",
      label: t("dictation.autoIntent.action.translate"),
      hint: t("dictation.autoIntent.action.translateHint"),
    },
    {
      key: "define",
      label: t("dictation.autoIntent.action.define"),
      hint: t("dictation.autoIntent.action.defineHint"),
    },
    {
      key: "ask",
      label: t("dictation.autoIntent.action.ask"),
      hint: t("dictation.autoIntent.action.askHint"),
    },
  ], [t]);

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
      title={simple ? t("dictation.autoIntent.titleSimple") : t("dictation.autoIntent.title")}
      className="max-w-lg"
      footer={(
        <Button size="sm" variant="primary" onClick={onClose}>
          {t("dictation.common.done")}
        </Button>
      )}
    >
      <div className="flex flex-col gap-6">
        <Group
          title={t("dictation.autoIntent.allowGroupTitle")}
          description={t("dictation.autoIntent.allowGroupDesc")}
        >
          {intentOptions.map((option) => {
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
            title={t("dictation.autoIntent.blockedGroupTitle")}
            description={t("dictation.autoIntent.blockedGroupDesc")}
          >
            <div className="flex flex-col gap-3 py-1">
              <RunningAppPicker
                label={t("dictation.autoIntent.pickerLabel")}
                placeholder={t("dictation.autoIntent.pickerPlaceholder")}
                value=""
                onSelect={(selection) => {
                  addBlockedApp(selection.processName || selection.appName);
                }}
              />
              <div className="flex items-center gap-2">
                <Input
                  size="sm"
                  className="min-w-0 flex-1"
                  aria-label={t("dictation.autoIntent.manualInputAria")}
                  placeholder={t("dictation.autoIntent.manualInputPlaceholder")}
                  value={draftApp}
                  onChange={(event) => setDraftApp(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && !isImeComposing(event) && draftApp.trim()) {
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
                  {t("dictation.common.add")}
                </Button>
              </div>
              {blockedApps.length === 0 ? (
                <p className="py-1 text-xs text-[var(--color-fg-subtle)]">
                  {t("dictation.autoIntent.emptyBlocked")}
                </p>
              ) : (
                <ul className="flex flex-col" aria-label={t("dictation.autoIntent.blockedListAria")}>
                  {blockedApps.map((app) => (
                    <li
                      key={app}
                      className="flex min-h-[34px] items-center justify-between gap-2 rounded-[var(--radius-sm)] px-2 text-[13px] text-[var(--color-fg)] hover:bg-[var(--color-row-hover)]"
                    >
                      <span className="truncate select-text">{app}</span>
                      <IconButton
                        label={t("dictation.autoIntent.removeBlockedAria", { app })}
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
