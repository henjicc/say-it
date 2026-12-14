import { useEffect, useRef, useState } from "react";
import { Copy } from "lucide-react";
import { useT } from "@/i18n";
import { notify } from "@/store/useToastStore";
import { Button } from "@/components/ui/Button";
import { Group, Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { Input, Select } from "@/components/ui/Input";
import { SecretInput } from "@/components/ui/SecretInput";
import { CMD, cmd } from "@/lib/tauri";
import { setQueryData, useCachedQuery, type Query } from "@/hooks/useCachedQuery";
import { useSubtitleStore } from "@/store/useSubtitleStore";
import { InputAffixButton } from "@/components/ui/InputAffixButton";

interface ObsOverlayStatus {
  ready: boolean;
  connected: boolean;
  url: string;
  installed: boolean;
  sourceName?: string;
  error?: string;
}

interface ObsConnectionStatus {
  obsVersion: string;
  websocketVersion: string;
  browserSourceAvailable: boolean;
  scenes: { name: string }[];
  canvasWidth: number;
  canvasHeight: number;
}

const defaultStatus: ObsOverlayStatus = { ready: false, connected: false, url: "", installed: false };

const overlayStatusQuery: Query<ObsOverlayStatus> = {
  key: "obsOverlayStatus",
  load: () => cmd<ObsOverlayStatus>(CMD.getObsOverlayStatus),
};

const connectionSettingsQuery: Query<{ host: string; port: number; hasPassword: boolean }> = {
  key: "obsConnectionSettings",
  load: () => cmd(CMD.getObsConnectionSettings),
};

interface SpoutSubtitleStatus {
  supported: boolean;
  active: boolean;
  senderName: string;
  width: number;
  height: number;
  error?: string;
}

const defaultSpoutStatus: SpoutSubtitleStatus = {
  supported: true,
  active: false,
  senderName: "SayIt Live Captions",
  width: 0,
  height: 0,
};

export function SpoutOutputPanel() {
  const t = useT();
  const [status, setStatus] = useState<SpoutSubtitleStatus>(defaultSpoutStatus);
  const [refreshing, setRefreshing] = useState(false);

  const loadStatus = async () => {
    setRefreshing(true);
    try {
      const next = await cmd<SpoutSubtitleStatus>(CMD.getSpoutSubtitleStatus);
      setStatus(next);
    } catch (reason) {
      setStatus((prev) => ({ ...prev, active: false, error: String(reason) }));
    } finally {
      setRefreshing(false);
    }
  };

  useEffect(() => {
    void loadStatus();
    const timer = window.setInterval(() => {
      void cmd<SpoutSubtitleStatus>(CMD.getSpoutSubtitleStatus)
        .then(setStatus)
        .catch(() => undefined);
    }, 1500);
    return () => window.clearInterval(timer);
  }, []);

  const copySenderName = async () => {
    try {
      await navigator.clipboard.writeText(status.senderName);
      notify(t("subtitles.spout.copiedSender"));
    } catch {
      notify(t("subtitles.spout.copySenderFailed"), "err");
    }
  };

  const statusText = status.error
    ? t("subtitles.spout.status.failed")
    : status.active
      ? status.width > 0 && status.height > 0
        ? t("subtitles.spout.status.readySize", { width: status.width, height: status.height })
        : t("subtitles.spout.status.ready")
      : t("subtitles.spout.status.initializing");

  return (
    <Group
      title={t("subtitles.spout.title")}
      description={t("subtitles.spout.description")}
      right={
        <Button size="sm" variant="text" onClick={() => void loadStatus()} disabled={refreshing}>
          {t("subtitles.spout.refreshStatus")}
        </Button>
      }
    >
      <Row label={t("subtitles.spout.senderName")}>
        <div className="relative w-64">
          <Input className="pr-11" aria-label={t("subtitles.spout.senderNameAria")} readOnly value={status.senderName} />
          <InputAffixButton label={t("subtitles.spout.copySenderName")} onClick={copySenderName}>
            <Copy className="h-4 w-4" strokeWidth={1.8} aria-hidden />
          </InputAffixButton>
        </div>
      </Row>
      <Row
        label={t("subtitles.spout.senderStatus")}
        hint={t("subtitles.spout.senderStatusHint")}
        message={status.error}
      >
        <span
          className={
            status.error
              ? "text-[13px] text-[var(--color-err)]"
              : status.active
                ? "text-[13px] text-[var(--color-ok)]"
                : "text-[13px] text-[var(--color-fg-subtle)]"
          }
        >
          {statusText}
        </span>
      </Row>
    </Group>
  );
}

export function ObsOverlayPanel() {
  const t = useT();
  const overlayQuery = useCachedQuery(overlayStatusQuery);
  const overlay = overlayQuery.data ?? defaultStatus;
  const setOverlay = (next: ObsOverlayStatus) => setQueryData(overlayStatusQuery, next);
  const saved = useCachedQuery(connectionSettingsQuery);
  const [host, setHost] = useState(saved.data?.host || "127.0.0.1");
  const [port, setPort] = useState(String(saved.data?.port || 4455));
  const [password, setPassword] = useState("");
  const [hasSavedPassword, setHasSavedPassword] = useState(saved.data?.hasPassword ?? false);
  const [passwordDirty, setPasswordDirty] = useState(false);
  const [connection, setConnection] = useState<ObsConnectionStatus | null>(null);
  const [sceneName, setSceneName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const subtitlePrefs = useSubtitleStore((state) => state.prefs);

  const connectionArgs = () => ({
    host: host.trim(),
    port: Math.max(1, Math.min(65535, Number(port) || 4455)),
    ...(passwordDirty ? { password } : {}),
  });

  // 连接、安装或移除成功后后端已保存这组连接设置，下次打开直接显示它。
  const commitSavedPassword = () => {
    const hasPassword = passwordDirty ? !!password : hasSavedPassword;
    setQueryData(connectionSettingsQuery, { host: connectionArgs().host, port: connectionArgs().port, hasPassword });
    if (passwordDirty) setHasSavedPassword(!!password);
    setPassword("");
    setPasswordDirty(false);
  };

  useEffect(() => {
    if (overlayQuery.error) setError(t("subtitles.obs.loadStatusFailed", { error: String(overlayQuery.error) }));
    else if (overlay.error) setError(overlay.error);
  }, [overlayQuery.error, overlay.error, t]);

  // 第一次读到保存的连接设置时填进输入框；之后的后台刷新不覆盖正在编辑的内容。
  const filled = useRef(Boolean(saved.data));
  useEffect(() => {
    if (saved.error) setError(t("subtitles.obs.loadSettingsFailed", { error: String(saved.error) }));
    if (!saved.data || filled.current) return;
    filled.current = true;
    setHost(saved.data.host || "127.0.0.1");
    setPort(String(saved.data.port || 4455));
    setHasSavedPassword(saved.data.hasPassword);
  }, [saved.data, saved.error, t]);

  const connect = async () => {
    setBusy(true);
    setError("");
    try {
      const status = await cmd<ObsConnectionStatus>(CMD.connectObs, {
        request: connectionArgs(),
      });
      setConnection(status);
      commitSavedPassword();
      setSceneName((current) => current || status.scenes[0]?.name || "");
      if (!status.browserSourceAvailable) {
        setError(t("subtitles.obs.noBrowserSource"));
      } else {
        notify(t("subtitles.obs.connected", { version: status.obsVersion }));
      }
    } catch (reason) {
      setConnection(null);
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  const install = async () => {
    if (!sceneName) {
      setError(t("subtitles.obs.selectSceneFirst"));
      return;
    }
    setBusy(true);
    setError("");
    try {
      const canvasWidth = connection?.canvasWidth || 1920;
      const canvasHeight = connection?.canvasHeight || 1080;
      const fontSize = canvasHeight * (subtitlePrefs.fontSizePercent / 100) * 1.8;
      const effectiveLines = subtitlePrefs.mode === "replace" ? 1 : subtitlePrefs.lineCount;
      const translationRows =
        subtitlePrefs.translationEnabled && subtitlePrefs.translationLayout === "bilingual"
          ? 2
          : 1;
      const sourceWidth = Math.round(canvasWidth * (subtitlePrefs.widthPercent / 100));
      const sourceHeight = Math.ceil(
        fontSize * 1.38 * effectiveLines * translationRows + 20 * translationRows + (translationRows > 1 ? 10 : 0),
      );
      const next = await cmd<ObsOverlayStatus>(CMD.installObsOverlay, {
        request: {
          ...connectionArgs(),
          sceneName,
          sourceWidth,
          sourceHeight,
        },
      });
      setOverlay(next);
      commitSavedPassword();
      notify(t("subtitles.obs.installedNotice"));
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  const uninstall = async () => {
    setBusy(true);
    setError("");
    try {
      const next = await cmd<ObsOverlayStatus>(CMD.uninstallObsOverlay, {
        request: connectionArgs(),
      });
      setOverlay(next);
      commitSavedPassword();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  const copyUrl = async () => {
    try {
      await navigator.clipboard.writeText(overlay.url);
      notify(t("subtitles.obs.copied"));
    } catch {
      setError(t("subtitles.obs.copyUrlFailed"));
    }
  };

  return (
    <>
      <Group title={t("subtitles.obs.serviceTitle")} description={t("subtitles.obs.serviceDescription")}>
        <Row label={t("subtitles.obs.sourceUrl")} message={!overlay.ready && !overlay.error && t("subtitles.obs.serviceStarting")}>
          <div className="relative w-64">
            <Input className="pr-11" aria-label={t("subtitles.obs.sourceUrl")} readOnly value={overlay.url} placeholder={t("subtitles.obs.serviceStartingPlaceholder")} />
            <InputAffixButton label={t("subtitles.obs.copySourceUrl")} onClick={copyUrl} disabled={!overlay.url}>
              <Copy className="h-4 w-4" strokeWidth={1.8} aria-hidden />
            </InputAffixButton>
          </div>
        </Row>
      </Group>

      <Group
        title={t("subtitles.obs.connectTitle")}
        description={t("subtitles.obs.connectDescription")}
        right={<Button size="sm" variant="text" onClick={connect} disabled={busy}>{t("subtitles.obs.connectButton")}</Button>}
      >
        <Row label={t("subtitles.obs.host")}>
          <Input className={ROW_CONTROL_W} aria-label={t("subtitles.obs.hostAria")} value={host} onChange={(event) => setHost(event.target.value)} placeholder="127.0.0.1" disabled={busy} />
        </Row>
        <Row label={t("subtitles.obs.port")}>
          <Input className="w-32" aria-label={t("subtitles.obs.portAria")} value={port} inputMode="numeric" onChange={(event) => setPort(event.target.value)} placeholder="4455" disabled={busy} />
        </Row>
        <Row label={t("subtitles.obs.password")}>
          <div className={ROW_CONTROL_W}>
            <SecretInput
              aria-label={t("subtitles.obs.passwordAria")}
              draftValue={password}
              hasStoredValue={hasSavedPassword}
              onDraftChange={(value) => {
                setPassword(value);
                setPasswordDirty(true);
              }}
              placeholder={hasSavedPassword ? t("subtitles.obs.passwordPlaceholderSaved") : t("subtitles.obs.passwordPlaceholderEmpty")}
              disabled={busy}
            />
          </div>
        </Row>
        <Row label={t("subtitles.obs.scene")}>
          <Select className={ROW_CONTROL_W} aria-label={t("subtitles.obs.scene")} value={sceneName} onChange={(event) => setSceneName(event.target.value)} disabled={busy || !connection?.browserSourceAvailable}>
            {!connection?.scenes.length && <option value="">{t("subtitles.obs.connectFirst")}</option>}
            {connection?.scenes.map((scene) => <option key={scene.name} value={scene.name}>{scene.name}</option>)}
          </Select>
        </Row>
        <Row label={t("subtitles.obs.source")}>
          <Button size="sm" variant="danger" onClick={uninstall} disabled={busy || !overlay.installed}>{t("subtitles.obs.uninstall")}</Button>
          <Button size="sm" variant="primary" onClick={install} disabled={busy || !connection?.browserSourceAvailable || !overlay.ready}>
            {overlay.installed ? t("subtitles.obs.update") : t("subtitles.obs.install")}
          </Button>
        </Row>
      </Group>

      {error && <p role="alert" className="whitespace-pre-line px-0.5 text-xs text-[var(--color-err)]">{error}</p>}
    </>
  );
}
