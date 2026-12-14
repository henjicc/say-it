import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { Switch } from "@/components/ui/Switch";
import { useT } from "@/i18n";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { setQueryData, useCachedQuery } from "@/hooks/useCachedQuery";
import { dataRootQuery, startupSettingsQuery, type StartupStatus } from "@/features/app/pageQueries";

import {
  CMD,
  EVT,
  cmd,
  type DataRootMigrationEvent,
  type DataRootStatus,
} from "@/lib/tauri";

export { dataRootQuery, startupSettingsQuery };

export function DataRootSection() {
  const t = useT();
  const { data: status, error: statusError, refresh } = useCachedQuery(dataRootQuery);
  const setStatus = (next: DataRootStatus) => setQueryData(dataRootQuery, next);
  const [migrating, setMigrating] = useState(false);
  const [progress, setProgress] = useState<DataRootMigrationEvent | null>(null);
  const [message, setMessage] = useState("");
  const [messageTone, setMessageTone] = useState<"info" | "error">("info");

  useEffect(() => {
    if (!statusError) return;
    setMessage(t("settings.dataRoot.loadFailed", { error: String(statusError) }));
    setMessageTone("error");
  }, [statusError, t]);

  useTauriEvent<DataRootMigrationEvent>(
    EVT.dataRootMigration,
    (payload) => {
      if (payload.phase === "copying") setProgress(payload);
    },
    migrating,
  );

  const migrateTo = async (target: string) => {
    setMigrating(true);
    setProgress(null);
    setMessage("");
    try {
      const next = await cmd<DataRootStatus>(CMD.migrateDataRoot, { target });
      setStatus(next);
      setMessage(next.restartRequired ? t("settings.dataRoot.migratedRestart") : t("settings.dataRoot.migratedDone"));
      setMessageTone("info");
    } catch (e) {
      setMessage(t("settings.dataRoot.migrateFailed", { error: String(e) }));
      setMessageTone("error");
      void refresh();
    } finally {
      setMigrating(false);
      setProgress(null);
    }
  };

  const pickAndMigrate = async () => {
    const picked = await open({ directory: true, multiple: false, title: t("settings.dataRoot.pickTitle") });
    if (typeof picked !== "string" || !picked) return;
    await migrateTo(picked);
  };

  const percent =
    progress && progress.totalBytes > 0
      ? Math.min(100, Math.round((progress.copiedBytes / progress.totalBytes) * 100))
      : null;

  return (
    <Group title={t("settings.dataRoot.title")}>
      <Row
        label={t("settings.dataRoot.storageLocation")}
        hint={t("settings.dataRoot.storageLocationHint")}
        message={
          <>
            <span className="block break-all font-mono">{status ? status.configuredRoot : t("settings.dataRoot.loading")}</span>
            {status?.restartRequired && (
              <span className="mt-1.5 block leading-relaxed text-[var(--color-warn)]">
                {t("settings.dataRoot.restartRequiredNotice")}
              </span>
            )}
          </>
        }
      >
        {/* 上一次迁移尚未重启生效时禁止再迁：此时进程仍在旧根目录，而旧目录的数据
            已经被搬空，再迁一次会把指针指向一个空目录，重启后数据"消失"。
            后端 migrate_blocking 也有同样的校验，这里只是提前把入口关掉。 */}
        <Button size="sm" disabled={migrating || !status || status.restartRequired} onClick={() => void pickAndMigrate()}>
          {migrating ? t("settings.dataRoot.migrating") : t("settings.dataRoot.changeLocation")}
        </Button>
        {status?.isCustom && (
          <Button size="sm" disabled={migrating || status.restartRequired} onClick={() => void migrateTo(status.defaultRoot)}>
            {t("settings.dataRoot.restoreDefault")}
          </Button>
        )}
        {status?.restartRequired && (
          <Button variant="primary" size="sm" disabled={migrating} onClick={() => void cmd(CMD.restartApp)}>
            {t("settings.dataRoot.restartNow")}
          </Button>
        )}
      </Row>
      {(migrating || message) && (
        <div className="flex flex-col gap-2 py-3">
          {migrating && (
            <div className="flex items-center gap-3">
              <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--color-surface-strong)]">
                <div
                  className="h-full rounded-full bg-[var(--color-accent)] transition-[width] duration-150"
                  style={{ width: `${percent ?? 0}%` }}
                />
              </div>
              <span className="shrink-0 text-xs tabular-nums text-[var(--color-fg-subtle)]">
                {progress ? t("settings.dataRoot.filesProgress", { copied: progress.copiedFiles, total: progress.totalFiles }) : t("settings.dataRoot.preparing")}
              </span>
            </div>
          )}
          {message && (
            <p role="status" className={`text-xs ${messageTone === "error" ? "text-[var(--color-err)]" : "text-[var(--color-fg-subtle)]"}`}>
              {message}
            </p>
          )}
        </div>
      )}
    </Group>
  );
}

/** 读取并保存开机自启与静默启动；设置页与简单模式共用。 */
export function useStartupSettings() {
  const t = useT();
  const { data, error, refresh } = useCachedQuery(startupSettingsQuery);
  const startup = data ?? {};
  const setStartup = (next: StartupStatus) => setQueryData(startupSettingsQuery, next);
  const [saveMsg, setStartupMsg] = useState("");
  const startupMsg = saveMsg || (error && t("settings.startup.loadFailed", { error: String(error) }));

  const saveStartup = async (next: StartupStatus) => {
    const previous = startup;
    setStartup(next);
    setStartupMsg("");
    try {
      const status = await cmd<StartupStatus>(CMD.setStartupSettings, {
        autostart: next.autostart,
        silentStart: next.silentStart,
      });
      setStartup(status);
    } catch (e) {
      setStartup(previous);
      setStartupMsg(t("settings.startup.saveFailed", { error: String(e) }));
      void refresh();
    }
  };

  return { startup, startupMsg, saveStartup };
}

export function SettingsStartupPanel() {
  const t = useT();
  const { startup, startupMsg, saveStartup } = useStartupSettings();
  return (
    <InspectorBody>
      <Group title={t("settings.startup.groupTitle")}>
        <Row label={t("settings.startup.autostart")} hint={t("settings.startup.autostartHint")}>
          <Switch
            checked={!!startup.autostart}
            label={t("settings.startup.autostart")}
            onChange={(v) =>
              saveStartup({ autostart: v, silentStart: startup.silentStart })
            }
          />
        </Row>
        <Row
          label={t("settings.startup.silentStart")}
          hint={t("settings.startup.silentStartHint")}
          disabled={!startup.autostart}
        >
          <Switch
            checked={!!startup.silentStart}
            disabled={!startup.autostart}
            label={t("settings.startup.silentStart")}
            onChange={(v) =>
              saveStartup({ autostart: startup.autostart, silentStart: v })
            }
          />
        </Row>
        {startupMsg && <p role="status" className="py-3 text-xs text-[var(--color-fg-subtle)]">{startupMsg}</p>}
      </Group>
      <DataRootSection />
    </InspectorBody>
  );
}
