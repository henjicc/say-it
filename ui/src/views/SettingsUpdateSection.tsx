import { useEffect } from "react";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { Pill } from "@/components/ui/Pill";
import { Switch } from "@/components/ui/Switch";
import { Tabs } from "@/components/ui/Tabs";
import { useT } from "@/i18n";
import type { UpdaterChannel } from "@/lib/tauri";
import { isMacOS } from "@/lib/platform";
import { formatBytes, formatUpdateSource, useAvailableUpdates, useUpdaterStore } from "@/store/useUpdaterStore";

export function SettingsUpdateSection() {
  const t = useT();
  const snapshot = useUpdaterStore((s) => s.snapshot);
  const actionError = useUpdaterStore((s) => s.actionError);
  const catalogCheckError = useUpdaterStore((s) => s.catalogCheckError);
  const busyAction = useUpdaterStore((s) => s.busyAction);
  const refresh = useUpdaterStore((s) => s.refresh);
  const checkForUpdates = useUpdaterStore((s) => s.checkForUpdates);
  const cancelDownload = useUpdaterStore((s) => s.cancelDownload);
  const installUpdate = useUpdaterStore((s) => s.installUpdate);
  const setAutoCheck = useUpdaterStore((s) => s.setAutoCheck);
  const setChannel = useUpdaterStore((s) => s.setChannel);
  const openModal = useUpdaterStore((s) => s.openModal);
  const { appUpdate, modelUpdates, pluginUpdates } = useAvailableUpdates();
  const extraUpdatesCount = modelUpdates.length + pluginUpdates.length;
  const extraUpdatesText = [
    modelUpdates.length > 0
      ? t(modelUpdates.length === 1 ? "settings.update.localModelCountOne" : "settings.update.localModelCountOther", { count: modelUpdates.length })
      : "",
    pluginUpdates.length > 0
      ? t(pluginUpdates.length === 1 ? "settings.update.pluginCountOne" : "settings.update.pluginCountOther", { count: pluginUpdates.length })
      : "",
  ].filter(Boolean).join(t("settings.update.andSep"));

  useEffect(() => {
    if (!snapshot) void refresh();
  }, [refresh, snapshot]);

  const phase = snapshot?.phase ?? "idle";
  const checking = phase === "checking";
  const downloading = phase === "downloading";
  const verifying = phase === "verifying";
  const ready = phase === "ready";
  const activeAvailable = (downloading || verifying || ready) ? (snapshot?.available ?? null) : appUpdate;
  const totalBytes = snapshot?.totalBytes || activeAvailable?.sizeBytes || 0;
  const percent = totalBytes > 0
    ? Math.min(100, Math.round(((snapshot?.downloadedBytes ?? 0) / totalBytes) * 100))
    : 0;
  const errorText = actionError || snapshot?.error || catalogCheckError || "";
  const sourceLabel = formatUpdateSource(snapshot?.source);

  const statusMessage = errorText
    ? <span role="alert" className="text-[var(--color-err)]">{errorText}</span>
    : ready && activeAvailable
      ? t("settings.update.readyMessage", { version: activeAvailable.version })
      : activeAvailable && phase === "available"
        ? extraUpdatesCount > 0
          ? t("settings.update.availableWithExtras", { version: activeAvailable.version, extras: extraUpdatesText })
          : t("settings.update.availableSingle", { version: activeAvailable.version, size: formatBytes(activeAvailable.sizeBytes) })
        : extraUpdatesCount > 0
          ? phase === "upToDate"
            ? t("settings.update.appLatestWithExtras", { extras: extraUpdatesText })
            : t("settings.update.extrasOnly", { extras: extraUpdatesText })
          : phase === "upToDate"
            ? sourceLabel
              ? t("settings.update.allUpToDateWithSource", { source: sourceLabel })
              : t("settings.update.allUpToDate")
            : undefined;

  return (
    <Group title={t("settings.update.title")}>
      <Row
        label={t("settings.update.currentVersion")}
        message={statusMessage}
      >
        <span className="inline-flex items-center gap-1.5 text-[13px] tabular-nums text-[var(--color-fg-muted)]">
          <span>{snapshot ? `v${snapshot.currentVersion}` : t("settings.update.loading")}</span>
          {snapshot?.currentVersion.includes("-") && (
            <Pill className="px-1.5 py-px text-[11px]">{t("settings.update.betaBadge")}</Pill>
          )}
        </span>
        {downloading ? (
          <>
            <Button size="sm" onClick={openModal}>
              {t("settings.update.downloadingPercent", { percent })}
            </Button>
            <Button size="sm" variant="text" onClick={() => void cancelDownload()}>
              {t("settings.update.cancel")}
            </Button>
          </>
        ) : verifying ? (
          <Button size="sm" disabled>
            {t("settings.update.verifying")}
          </Button>
        ) : ready && activeAvailable ? (
          <>
            <Button size="sm" onClick={openModal}>
              {t("settings.update.viewNotes")}
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={busyAction === "installing"}
              onClick={() => void installUpdate()}
            >
              {isMacOS ? t("settings.update.openInstaller") : t("settings.update.installNow")}
            </Button>
          </>
        ) : activeAvailable ? (
          <Button size="sm" variant="primary" onClick={openModal}>
            {extraUpdatesCount > 0 ? t("settings.update.viewUpdates") : t("settings.update.viewVersion", { version: activeAvailable.version })}
          </Button>
        ) : extraUpdatesCount > 0 ? (
          <Button size="sm" variant="primary" onClick={openModal}>
            {modelUpdates.length > 0 && pluginUpdates.length > 0
              ? t("settings.update.viewExtraCount", { count: extraUpdatesCount })
              : pluginUpdates.length > 0
                ? t(pluginUpdates.length === 1 ? "settings.update.viewPluginUpdatesOne" : "settings.update.viewPluginUpdatesOther", { count: pluginUpdates.length })
                : t(modelUpdates.length === 1 ? "settings.update.viewModelUpdatesOne" : "settings.update.viewModelUpdatesOther", { count: modelUpdates.length })}
          </Button>
        ) : (
          <Button size="sm" disabled={checking} onClick={() => void checkForUpdates(true)}>
            {checking ? t("settings.update.checking") : t("settings.update.checkNow")}
          </Button>
        )}
      </Row>

      {(downloading || verifying) && (
        <div className="flex items-center gap-3 py-2">
          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--color-surface-strong)]">
            <div
              className="h-full rounded-full bg-[var(--color-accent)] transition-[width] duration-150"
              style={{ width: `${verifying ? 100 : percent}%` }}
            />
          </div>
          <span className="shrink-0 text-xs tabular-nums text-[var(--color-fg-subtle)]">
            {verifying
              ? t("settings.update.verifyingShort")
              : `${formatBytes(snapshot?.downloadedBytes ?? 0)} / ${formatBytes(totalBytes)}`}
          </span>
        </div>
      )}

      <Row
        label={t("settings.update.channel")}
        disabled={checking || downloading || verifying}
        hint={t("settings.update.channelHint")}
      >
        <Tabs<UpdaterChannel>
          variant="view"
          ariaLabel={t("settings.update.channel")}
          tabs={[
            { key: "stable", label: t("settings.update.channelStable"), disabled: checking || downloading || verifying },
            { key: "beta", label: t("settings.update.channelBeta"), disabled: checking || downloading || verifying },
          ]}
          active={snapshot?.effectiveChannel ?? "stable"}
          onChange={(channel) => void setChannel(channel)}
        />
      </Row>

      <Row
        label={t("settings.update.autoCheck")}
        hint={t("settings.update.autoCheckHint")}
      >
        <Switch
          checked={snapshot?.autoCheck ?? true}
          label={t("settings.update.autoCheck")}
          onChange={(checked) => void setAutoCheck(checked)}
        />
      </Row>
    </Group>
  );
}
