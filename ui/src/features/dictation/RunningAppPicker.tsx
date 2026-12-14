import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FolderOpen, RefreshCw } from "lucide-react";
import { Field } from "@/components/ui/Field";
import { IconButton } from "@/components/ui/IconButton";
import { Select } from "@/components/ui/Input";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { isMacOS, isWindows } from "@/lib/platform";
import { CMD, cmd } from "@/lib/tauri";
import type { RunningApp } from "@/store/useDictPrefs";

const supportsApplicationBrowse = isWindows || isMacOS;

function processKey(processName: string) {
  return processName.trim().toLowerCase();
}

function errorDetail(error: unknown, fallback: string) {
  return error instanceof Error ? error.message : String(error || fallback);
}

export interface RunningAppSelection {
  processName: string;
  appName: string;
  windowTitle: string | null;
  source: "running" | "file";
}

export function RunningAppPicker({
  value,
  onSelect,
  onClear,
  label,
  hint,
  placeholder,
  disabled = false,
  className,
}: {
  value: string;
  onSelect: (selection: RunningAppSelection) => void | Promise<void>;
  onClear?: () => void | Promise<void>;
  label?: React.ReactNode;
  hint?: React.ReactNode;
  placeholder?: string;
  disabled?: boolean;
  className?: string;
}) {
  const t = useT();
  const resolvedLabel = label ?? t("dictation.runningApp.label");
  const resolvedPlaceholder = placeholder ?? t("dictation.runningApp.placeholder");
  const controlId = useId();
  const [runningApps, setRunningApps] = useState<RunningApp[]>([]);
  const [loading, setLoading] = useState(false);
  const [picking, setPicking] = useState(false);
  const [message, setMessage] = useState("");
  const pickingRef = useRef(false);

  const loadRunningApps = useCallback(async () => {
    setLoading(true);
    setMessage("");
    try {
      setRunningApps(await cmd<RunningApp[]>(CMD.listRunningApps));
    } catch (error) {
      setMessage(t("dictation.runningApp.loadFailed", { error: errorDetail(error, t("dictation.common.unknownError")) }));
    } finally {
      setLoading(false);
    }
  }, [t]);

  useEffect(() => {
    void loadRunningApps();
  }, [loadRunningApps]);

  const uniqueRunningApps = useMemo(() => {
    const seen = new Set<string>();
    return runningApps.filter((app) => {
      const key = processKey(app.processName);
      if (!key || seen.has(key)) return false;
      seen.add(key);
      return true;
    });
  }, [runningApps]);

  const selectedRunningApp = uniqueRunningApps.find(
    (app) => processKey(app.processName) === processKey(value),
  );
  const selectedValue = selectedRunningApp?.processName ?? value;

  const commitSelection = async (selection: RunningAppSelection) => {
    setMessage("");
    try {
      await onSelect(selection);
    } catch (error) {
      setMessage(t("dictation.runningApp.updateFailed", { error: errorDetail(error, t("dictation.common.unknownError")) }));
    }
  };

  const clearSelection = async () => {
    if (!onClear) return;
    setMessage("");
    try {
      await onClear();
    } catch (error) {
      setMessage(t("dictation.runningApp.updateFailed", { error: errorDetail(error, t("dictation.common.unknownError")) }));
    }
  };

  const browseApplication = async () => {
    if (pickingRef.current) return;
    pickingRef.current = true;
    setPicking(true);
    setMessage("");
    try {
      const selected = await open({
        multiple: false,
        directory: false,
        filters: isMacOS
          ? [{ name: t("dictation.runningApp.filterMac"), extensions: ["app"] }]
          : [{ name: t("dictation.runningApp.filterWin"), extensions: ["exe"] }],
      });
      if (typeof selected !== "string") return;
      const identity = await cmd<RunningApp>(CMD.resolveApplicationIdentity, { path: selected });
      await commitSelection({
        processName: identity.processName,
        appName: identity.appName,
        windowTitle: null,
        source: "file",
      });
    } catch (error) {
      setMessage(t("dictation.runningApp.pickFailed", { error: errorDetail(error, t("dictation.common.unknownError")) }));
    } finally {
      pickingRef.current = false;
      setPicking(false);
    }
  };

  return (
    <div className={cn("flex flex-col gap-1.5", className)}>
      <Field
        label={resolvedLabel}
        controlId={controlId}
        hint={hint}
        actions={(
          <>
            {supportsApplicationBrowse && (
              <IconButton
                label={isMacOS ? t("dictation.runningApp.browseMac") : t("dictation.runningApp.browseWin")}
                variant="ghost"
                disabled={disabled || picking}
                onClick={() => void browseApplication()}
              >
                <FolderOpen className="h-4 w-4" strokeWidth={1.8} aria-hidden />
              </IconButton>
            )}
            <IconButton
              label={t("dictation.runningApp.refresh")}
              variant="ghost"
              disabled={disabled || loading}
              onClick={() => void loadRunningApps()}
            >
              <RefreshCw
                className={cn("h-4 w-4", loading && "animate-spin")}
                strokeWidth={1.8}
                aria-hidden
              />
            </IconButton>
          </>
        )}
      >
        <Select
          id={controlId}
          searchable
          searchPlaceholder={t("dictation.runningApp.searchPlaceholder")}
          value={selectedValue}
          disabled={disabled}
          onChange={(event) => {
            if (!event.target.value) {
              void clearSelection();
              return;
            }
            const app = uniqueRunningApps.find(
              (candidate) => processKey(candidate.processName) === processKey(event.target.value),
            );
            if (!app) return;
            void commitSelection({
              processName: app.processName,
              appName: app.appName,
              windowTitle: app.windowTitle,
              source: "running",
            });
          }}
        >
          <option value="">{loading && uniqueRunningApps.length === 0 ? t("dictation.runningApp.loading") : resolvedPlaceholder}</option>
          {value && !selectedRunningApp && (
            <option value={value}>{t("dictation.runningApp.notRunning", { value })}</option>
          )}
          {uniqueRunningApps.map((app) => (
            <option key={processKey(app.processName)} value={app.processName}>
              {app.windowTitle ? `${app.appName} — ${app.windowTitle}` : app.appName}
            </option>
          ))}
        </Select>
      </Field>
      {message && <p role="alert" className="text-xs text-[var(--color-err)]">{message}</p>}
    </div>
  );
}
