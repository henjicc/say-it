import { useCallback, useEffect, useMemo, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useI18n } from "@/i18n";
import { localizeSceneAppLabel } from "@/i18n/catalog";
import { FolderOpen, GripVertical, Plus, RefreshCw, RotateCcw, Search, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Input } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { cn } from "@/lib/cn";
import { isImeComposing } from "@/lib/ime";
import { isMacOS, isWindows } from "@/lib/platform";
import { CMD, cmd } from "@/lib/tauri";
import {
  normalizeSceneAppKey,
  useDictPrefs,
  type RunningApp,
  type SceneGroup,
} from "@/store/useDictPrefs";

export interface DefaultSceneApp {
  key: string;
  label: string;
  group: SceneGroup;
  aliases: string[];
}

type ManagedSceneGroup = "dev" | "chat";

interface SceneAppItem {
  key: string;
  label: string;
  group: SceneGroup;
  builtinGroup?: SceneGroup;
  aliases: string[];
}

const supportsAppBrowse = isWindows || isMacOS;

let cachedDefaultApps: DefaultSceneApp[] | null = null;

function matchBuiltin(apps: DefaultSceneApp[], rawName: string): DefaultSceneApp | undefined {
  const key = normalizeSceneAppKey(rawName);
  if (!key) return undefined;
  return apps.find((item) => item.key === key || item.aliases.includes(key));
}

function runningAppKey(defaults: DefaultSceneApp[], app: RunningApp): { key: string; label: string } {
  const byApp = matchBuiltin(defaults, app.appName);
  if (byApp) return { key: byApp.key, label: byApp.label };
  const byProc = matchBuiltin(defaults, app.processName);
  if (byProc) return { key: byProc.key, label: byProc.label };
  const raw = app.appName.trim() || app.processName.trim();
  const key = normalizeSceneAppKey(raw);
  const label = app.appName.trim() || app.processName.replace(/\.exe$/i, "").trim() || key;
  return { key, label };
}

export function SceneAppsModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const { t, locale } = useI18n();
  const groupLabel = useMemo<Record<SceneGroup, string>>(() => ({
    dev: t("dictation.sceneGroup.dev"),
    chat: t("dictation.sceneGroup.chat"),
    general: t("dictation.sceneGroup.general"),
  }), [t]);

  const managedColumns = useMemo<{ key: ManagedSceneGroup; label: string; other: ManagedSceneGroup; otherLabel: string }[]>(() => [
    { key: "dev", label: groupLabel.dev, other: "chat", otherLabel: groupLabel.chat },
    { key: "chat", label: groupLabel.chat, other: "dev", otherLabel: groupLabel.dev },
  ], [groupLabel]);

  const allGroups = useMemo<{ key: SceneGroup; label: string }[]>(() => [
    { key: "dev", label: groupLabel.dev },
    { key: "chat", label: groupLabel.chat },
    { key: "general", label: groupLabel.general },
  ], [groupLabel]);

  const overrides = useDictPrefs((state) => state.prefs.smartSceneAppOverrides);
  const patch = useDictPrefs((state) => state.patch);
  const [defaultApps, setDefaultApps] = useState<DefaultSceneApp[]>(() => cachedDefaultApps ?? []);
  const [runningApps, setRunningApps] = useState<RunningApp[]>([]);
  const [loadingRunning, setLoadingRunning] = useState(false);
  const [search, setSearch] = useState("");
  const [draftByCol, setDraftByCol] = useState<Record<ManagedSceneGroup, string>>({
    dev: "",
    chat: "",
  });
  const [dragKey, setDragKey] = useState("");
  const [dropCol, setDropCol] = useState<ManagedSceneGroup | null>(null);
  const [pickerKey, setPickerKey] = useState("");
  const [error, setError] = useState("");

  const loadRunning = useCallback(async () => {
    setLoadingRunning(true);
    setError("");
    try {
      const list = await cmd<RunningApp[]>(CMD.listRunningApps);
      setRunningApps(list);
    } catch (reason) {
      setError(t("dictation.sceneApps.loadRunningFailed", { error: String(reason) }));
    } finally {
      setLoadingRunning(false);
    }
  }, [t]);

  useEffect(() => {
    if (!open) {
      setPickerKey("");
      setDragKey("");
      setDropCol(null);
      setError("");
      return;
    }
    void loadRunning();
    if (cachedDefaultApps) {
      setDefaultApps(cachedDefaultApps);
      return;
    }
    void cmd<DefaultSceneApp[]>(CMD.getDefaultSceneApps)
      .then((list) => {
        cachedDefaultApps = list;
        setDefaultApps(list);
      })
      .catch((reason) => setError(t("dictation.sceneApps.loadDefaultsFailed", { error: String(reason) })));
  }, [open, loadRunning, t]);

  const items = useMemo<SceneAppItem[]>(() => {
    const map = new Map<string, SceneAppItem>();
    for (const entry of defaultApps) {
      const override = overrides[entry.key];
      map.set(entry.key, {
        key: entry.key,
        label: entry.label,
        group: override ?? entry.group,
        builtinGroup: entry.group,
        aliases: entry.aliases,
      });
    }
    for (const [key, group] of Object.entries(overrides)) {
      if (map.has(key)) continue;
      map.set(key, {
        key,
        label: key,
        group,
        aliases: [key],
      });
    }
    return Array.from(map.values());
  }, [defaultApps, overrides]);

  const uniqueRunning = useMemo(() => {
    const seen = new Set<string>();
    const result: { key: string; label: string; group: SceneGroup }[] = [];
    for (const app of runningApps) {
      const resolved = runningAppKey(defaultApps, app);
      if (!resolved.key || seen.has(resolved.key)) continue;
      seen.add(resolved.key);
      const matched = items.find((item) => item.key === resolved.key);
      result.push({
        key: resolved.key,
        label: matched?.label ?? resolved.label,
        group: matched?.group ?? "general",
      });
    }
    return result;
  }, [defaultApps, items, runningApps]);

  const assignGroup = useCallback(async (rawKey: string, target: SceneGroup) => {
    const matched = matchBuiltin(defaultApps, rawKey);
    const key = matched?.key ?? normalizeSceneAppKey(rawKey);
    if (!key) return;
    setError("");
    const next = { ...useDictPrefs.getState().prefs.smartSceneAppOverrides };
    // 移回「通用」：非内置开发/聊天项直接删掉覆盖即可兜底通用；内置开发/聊天项写入 general 覆盖。
    if (target === "general" && (!matched || matched.group === "general")) {
      delete next[key];
    } else if (matched && matched.group === target) {
      delete next[key];
    } else {
      next[key] = target;
    }
    try {
      await patch({ smartSceneAppOverrides: next });
    } catch (reason) {
      setError(t("dictation.common.saveFailed", { error: String(reason) }));
    }
  }, [defaultApps, patch, t]);

  const resetAll = async () => {
    setError("");
    try {
      await patch({ smartSceneAppOverrides: {} });
    } catch (reason) {
      setError(t("dictation.sceneApps.resetFailed", { error: String(reason) }));
    }
  };

  const pickLocalApp = async () => {
    setError("");
    try {
      const selected = await openDialog({
        multiple: false,
        directory: false,
        filters: isMacOS
          ? [{ name: t("dictation.runningApp.filterMac"), extensions: ["app"] }]
          : [{ name: t("dictation.runningApp.filterWin"), extensions: ["exe"] }],
      });
      if (typeof selected !== "string") return;
      const identity = await cmd<RunningApp>(CMD.resolveApplicationIdentity, { path: selected });
      const resolved = runningAppKey(defaultApps, identity);
      if (!resolved.key) return;
      await assignGroup(resolved.key, "dev");
      setPickerKey(resolved.key);
    } catch (reason) {
      setError(t("dictation.sceneApps.pickFailed", { error: String(reason) }));
    }
  };

  const addManual = (group: ManagedSceneGroup) => {
    const raw = draftByCol[group].trim();
    if (!raw) return;
    void assignGroup(raw, group);
    setDraftByCol((current) => ({ ...current, [group]: "" }));
  };

  const query = search.trim().toLowerCase();
  const hasOverrides = Object.keys(overrides).length > 0;

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={t("dictation.sceneApps.title")}
      padded={false}
      className="h-[80vh] w-[80vw] max-w-[820px]"
      bodyClassName="flex flex-col overflow-hidden"
    >
      {/* 顶部工具栏 */}
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[var(--color-line)] px-5 py-3">
        <div className="relative w-56">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--color-fg-faint)]" strokeWidth={1.8} aria-hidden />
          <Input
            size="sm"
            value={search}
            placeholder={t("dictation.sceneApps.searchPlaceholder")}
            aria-label={t("dictation.sceneApps.searchAria")}
            className="pl-8"
            onChange={(event) => setSearch(event.target.value)}
          />
        </div>
        <div className="flex items-center gap-1.5">
          {supportsAppBrowse && (
            <Button size="sm" onClick={() => void pickLocalApp()}>
              <FolderOpen className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              {t("dictation.sceneApps.pickApp")}
            </Button>
          )}
          <IconButton
            size="sm"
            label={t("dictation.sceneApps.refreshRunning")}
            disabled={loadingRunning}
            onClick={() => void loadRunning()}
          >
            <RefreshCw className={cn("h-3.5 w-3.5", loadingRunning && "animate-spin")} strokeWidth={1.8} aria-hidden />
          </IconButton>
          {hasOverrides && (
            <Button variant="text" size="sm" onClick={() => void resetAll()}>
              <RotateCcw className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              {t("dictation.sceneApps.resetDefaults")}
            </Button>
          )}
        </div>
      </div>

      {/* 正在运行的软件快速归类条 */}
      {uniqueRunning.length > 0 && (
        <div className="shrink-0 border-b border-[var(--color-line)] bg-[var(--color-bg-content)]/60 px-5 py-2.5">
          <div className="mb-1.5 text-xs text-[var(--color-fg-subtle)]">{t("dictation.sceneApps.runningHeading")}</div>
          <div className="flex flex-wrap gap-1.5">
            {uniqueRunning.map((app) => {
              const expanded = pickerKey === app.key;
              const displayLabel = localizeSceneAppLabel(app.key, app.label, locale);
              return (
                <div key={app.key} className="relative flex items-center">
                  <button
                    type="button"
                    draggable
                    onDragStart={(event) => {
                      setDragKey(app.key);
                      event.dataTransfer.effectAllowed = "move";
                      event.dataTransfer.setData("text/plain", app.key);
                    }}
                    onDragEnd={() => {
                      setDragKey("");
                      setDropCol(null);
                    }}
                    onClick={() => setPickerKey(expanded ? "" : app.key)}
                    className={cn(
                      "inline-flex cursor-grab items-center gap-1.5 rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-surface)] px-2.5 py-1 text-xs text-[var(--color-fg)] transition-colors hover:border-[var(--color-accent)] active:cursor-grabbing",
                      expanded && "border-[var(--color-accent)] bg-[var(--accent-soft)]",
                    )}
                  >
                    <span>{displayLabel}</span>
                    <span className="text-[11px] text-[var(--color-fg-subtle)]">{groupLabel[app.group]}</span>
                  </button>
                  {expanded && (
                    <div className="ml-1 inline-flex items-center gap-0.5 rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] p-0.5 shadow-[var(--shadow-sm)]">
                      {allGroups.map((group) => (
                        <button
                          key={group.key}
                          type="button"
                          onClick={() => {
                            void assignGroup(app.key, group.key);
                            setPickerKey("");
                          }}
                          className={cn(
                            "rounded-[var(--radius-sm)] px-2 py-0.5 text-[11px] transition-colors",
                            app.group === group.key
                              ? "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)]"
                              : "text-[var(--color-fg-muted)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
                          )}
                        >
                          {group.label}
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}

      {error && (
        <div role="alert" className="shrink-0 border-b border-[var(--color-line)] px-5 py-2 text-xs text-[var(--color-err)]">
          {error}
        </div>
      )}

      {/* 两列拖拽归类（开发 | 聊天）；未命中的软件均自动归入通用 */}
      <div className="grid min-h-0 flex-1 grid-cols-2 gap-4 overflow-hidden px-5 py-4">
        {managedColumns.map((col) => {
          const list = items.filter((item) => {
            if (item.group !== col.key) return false;
            if (!query) return true;
            const localizedLabel = localizeSceneAppLabel(item.key, item.label, locale);
            return (
              item.label.toLowerCase().includes(query)
              || localizedLabel.toLowerCase().includes(query)
              || item.key.includes(query)
              || item.aliases.some((alias) => alias.includes(query))
            );
          });
          const isDropTarget = dropCol === col.key;
          return (
            <div
              key={col.key}
              onDragOver={(event) => {
                event.preventDefault();
                if (dropCol !== col.key) setDropCol(col.key);
              }}
              onDragLeave={(event) => {
                if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
                  setDropCol((current) => (current === col.key ? null : current));
                }
              }}
              onDrop={(event) => {
                event.preventDefault();
                const key = event.dataTransfer.getData("text/plain") || dragKey;
                setDragKey("");
                setDropCol(null);
                if (key) void assignGroup(key, col.key);
              }}
              className={cn(
                "flex min-h-0 flex-col rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-bg-content)]/70 transition-colors",
                isDropTarget && "border-[var(--color-accent)] bg-[var(--accent-soft)]",
              )}
            >
              <div className="flex shrink-0 items-center justify-between border-b border-[var(--color-line)] px-3.5 py-2.5">
                <div className="flex items-center gap-2">
                  <span className="text-[13px] font-medium text-[var(--color-fg)]">{col.label}</span>
                  <span className="text-xs tabular-nums text-[var(--color-fg-faint)]">{list.length}</span>
                </div>
              </div>

              <div className="min-h-0 flex-1 space-y-1 overflow-y-auto p-2.5">
                {list.length === 0 ? (
                  <div className="py-10 text-center text-xs text-[var(--color-fg-faint)]">
                    {query ? t("dictation.sceneApps.noMatch") : t("dictation.sceneApps.emptyColumn")}
                  </div>
                ) : (
                  list.map((item) => {
                    const isModified = !item.builtinGroup || item.builtinGroup !== item.group;
                    const displayLabel = localizeSceneAppLabel(item.key, item.label, locale);
                    return (
                      <div
                        key={item.key}
                        draggable
                        onDragStart={(event) => {
                          setDragKey(item.key);
                          event.dataTransfer.effectAllowed = "move";
                          event.dataTransfer.setData("text/plain", item.key);
                        }}
                        onDragEnd={() => {
                          setDragKey("");
                          setDropCol(null);
                        }}
                        title={item.key}
                        className="group flex cursor-grab items-center gap-2 rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-surface)] px-2.5 py-1.5 text-xs transition-colors hover:border-[var(--color-line-strong)] active:cursor-grabbing"
                      >
                        <GripVertical className="h-3.5 w-3.5 shrink-0 text-[var(--color-fg-faint)]" strokeWidth={1.8} aria-hidden />
                        <span className="min-w-0 flex-1 truncate text-[var(--color-fg)]">{displayLabel}</span>
                        {isModified && (
                          <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--color-accent)]" title={t("dictation.sceneApps.customizedTitle")} />
                        )}
                        <div className="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity focus-within:opacity-100 group-hover:opacity-100">
                          <button
                            type="button"
                            title={t("dictation.sceneApps.moveToGroup", { group: col.otherLabel })}
                            onClick={() => void assignGroup(item.key, col.other)}
                            className="rounded px-1.5 py-0.5 text-[11px] text-[var(--color-fg-subtle)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"
                          >
                            {col.otherLabel}
                          </button>
                          <IconButton
                            size="sm"
                            variant="dangerText"
                            label={t("dictation.sceneApps.removeFromGroupAria", { app: displayLabel, group: col.label })}
                            title={t("dictation.sceneApps.removeFromGroupTitle")}
                            onClick={() => void assignGroup(item.key, "general")}
                          >
                            <X className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                          </IconButton>
                        </div>
                      </div>
                    );
                  })
                )}
              </div>

              <div className="flex shrink-0 items-center gap-1.5 border-t border-[var(--color-line)] p-2.5">
                <Input
                  size="sm"
                  value={draftByCol[col.key]}
                  placeholder={t("dictation.sceneApps.addAppPlaceholder")}
                  aria-label={t("dictation.sceneApps.addToGroupAria", { group: col.label })}
                  onChange={(event) => setDraftByCol((current) => ({ ...current, [col.key]: event.target.value }))}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && !isImeComposing(event)) {
                      event.preventDefault();
                      addManual(col.key);
                    }
                  }}
                />
                <IconButton
                  size="sm"
                  label={t("dictation.sceneApps.addToGroupButton", { group: col.label })}
                  disabled={!draftByCol[col.key].trim()}
                  onClick={() => addManual(col.key)}
                >
                  <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                </IconButton>
              </div>
            </div>
          );
        })}
      </div>

      <div className="shrink-0 border-t border-[var(--color-line)] px-5 py-2 text-xs text-[var(--color-fg-subtle)]">
        {t("dictation.sceneApps.footerNote")}
      </div>
    </Modal>
  );
}
