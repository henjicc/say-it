import { useEffect, useRef, useState } from "react";
import { Copy } from "lucide-react";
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
      notify("已复制发送端名称");
    } catch {
      notify("复制失败，请手动复制下方发送端名称", "err");
    }
  };

  const statusText = status.error
    ? "初始化失败"
    : status.active
      ? status.width > 0 && status.height > 0
        ? `已就绪 · ${status.width} × ${status.height}`
        : "已就绪"
      : "正在初始化…";

  return (
    <Group
      title="Spout2 共享纹理输出"
      description="在 OBS 安装 Spout2 插件后添加一次「Spout2 Capture」，选择下方固定发送端并将混合模式设为 Premultiplied Alpha（预乘透明）或 Alpha，重启后可直接复用。该模式下桌面字幕始终保持隐藏，样式、双语顺序与动画自动同步，停止字幕时立即清空画面。"
      right={
        <Button size="sm" variant="text" onClick={() => void loadStatus()} disabled={refreshing}>
          刷新状态
        </Button>
      }
    >
      <Row label="发送端名称">
        <div className="relative w-64">
          <Input className="pr-11" aria-label="Spout2 发送端名称" readOnly value={status.senderName} />
          <InputAffixButton label="复制 Spout2 发送端名称" onClick={copySenderName}>
            <Copy className="h-4 w-4" strokeWidth={1.8} aria-hidden />
          </InputAffixButton>
        </div>
      </Row>
      <Row
        label="发送端状态"
        hint="若 OBS 捕获黑屏，请在 Windows「系统 → 显示 → 显示卡」中将 OBS 与「说吧!」指定到同一块 GPU。"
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
    if (overlayQuery.error) setError(`读取 OBS 字幕服务状态失败：${overlayQuery.error}`);
    else if (overlay.error) setError(overlay.error);
  }, [overlayQuery.error, overlay.error]);

  // 第一次读到保存的连接设置时填进输入框；之后的后台刷新不覆盖正在编辑的内容。
  const filled = useRef(Boolean(saved.data));
  useEffect(() => {
    if (saved.error) setError(`读取 OBS 连接设置失败：${saved.error}`);
    if (!saved.data || filled.current) return;
    filled.current = true;
    setHost(saved.data.host || "127.0.0.1");
    setPort(String(saved.data.port || 4455));
    setHasSavedPassword(saved.data.hasPassword);
  }, [saved.data, saved.error]);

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
        setError("OBS 已连接，但未检测到 Browser Source，无法自动安装字幕源。");
      } else {
        notify(`已连接 OBS ${status.obsVersion}`);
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
      setError("请先选择 OBS 场景。");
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
      notify("字幕源已放到画布底部");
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
      notify("已复制");
    } catch {
      setError("复制失败，请手动复制下方 URL。 ");
    }
  };

  return (
    <>
      <Group title="本地字幕服务" description="在 OBS 中添加浏览器来源即可显示字幕。字体、颜色和背景跟随“字幕样式”，位置和大小在 OBS 中调整。">
        <Row label="字幕源 URL" message={!overlay.ready && !overlay.error && "本地字幕服务正在启动…"}>
          <div className="relative w-64">
            <Input className="pr-11" aria-label="字幕源 URL" readOnly value={overlay.url} placeholder="正在启动本地字幕服务…" />
            <InputAffixButton label="复制字幕源 URL" onClick={copyUrl} disabled={!overlay.url}>
              <Copy className="h-4 w-4" strokeWidth={1.8} aria-hidden />
            </InputAffixButton>
          </div>
        </Row>
      </Group>

      <Group
        title="连接 OBS"
        description="安装后，字幕样式会自动同步到 OBS，无需反复更新字幕源。你在 OBS 中调整的位置、缩放和裁切会保留，也可以随时切回桌面字幕。"
        right={<Button size="sm" variant="text" onClick={connect} disabled={busy}>连接 OBS</Button>}
      >
        <Row label="地址">
          <Input className={ROW_CONTROL_W} aria-label="OBS 地址" value={host} onChange={(event) => setHost(event.target.value)} placeholder="127.0.0.1" disabled={busy} />
        </Row>
        <Row label="端口">
          <Input className="w-32" aria-label="OBS 端口" value={port} inputMode="numeric" onChange={(event) => setPort(event.target.value)} placeholder="4455" disabled={busy} />
        </Row>
        <Row label="密码">
          <div className={ROW_CONTROL_W}>
            <SecretInput
              aria-label="OBS 密码"
              draftValue={password}
              hasStoredValue={hasSavedPassword}
              onDraftChange={(value) => {
                setPassword(value);
                setPasswordDirty(true);
              }}
              placeholder={hasSavedPassword ? "输入新密码可覆盖当前配置" : "未启用认证可留空"}
              disabled={busy}
            />
          </div>
        </Row>
        <Row label="安装场景">
          <Select className={ROW_CONTROL_W} aria-label="安装场景" value={sceneName} onChange={(event) => setSceneName(event.target.value)} disabled={busy || !connection?.browserSourceAvailable}>
            {!connection?.scenes.length && <option value="">请先连接 OBS</option>}
            {connection?.scenes.map((scene) => <option key={scene.name} value={scene.name}>{scene.name}</option>)}
          </Select>
        </Row>
        <Row label="字幕源">
          <Button size="sm" variant="danger" onClick={uninstall} disabled={busy || !overlay.installed}>卸载字幕源</Button>
          <Button size="sm" variant="primary" onClick={install} disabled={busy || !connection?.browserSourceAvailable || !overlay.ready}>
            {overlay.installed ? "更新字幕源" : "安装字幕源"}
          </Button>
        </Row>
      </Group>

      {error && <p role="alert" className="whitespace-pre-line px-0.5 text-xs text-[var(--color-err)]">{error}</p>}
    </>
  );
}
