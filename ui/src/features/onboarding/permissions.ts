import { useCallback, useEffect, useRef, useState } from "react";
import { setupStatusQuery } from "@/features/app/pageQueries";
import { setQueryData } from "@/hooks/useCachedQuery";
import { t } from "@/i18n";
import { isMacOS } from "@/lib/platform";
import { CMD, EVT, cmd, on, type SetupCheckResult, type SetupStatus } from "@/lib/tauri";

const MAC_PERMISSION_POLL_MS = 1500;

/**
 * macOS 系统权限状态自动刷新：
 * - 切回窗口（focus / visibilitychange）与原生授权小窗检测到授权通过（macos-permissions-changed）时立即刷新；
 * - 仅在权限处于缺失/待授权态（pollActive）且窗口可见时低频轮询，避免系统设置与主窗口并排显示时界面一直卡在未授权提示。
 */
export function useMacPermissionAutoRefresh(
  pollActive: boolean,
  refresh: () => void,
  enabled = true,
) {
  const refreshRef = useRef(refresh);
  refreshRef.current = refresh;

  useEffect(() => {
    if (!isMacOS || !enabled) return;
    let active = true;
    const trigger = () => refreshRef.current();
    const onVisibilityChange = () => {
      if (document.visibilityState === "visible") trigger();
    };
    window.addEventListener("focus", trigger);
    document.addEventListener("visibilitychange", onVisibilityChange);
    let unlisten: (() => void) | null = null;
    if (EVT.macosPermissionsChanged) {
      void on(EVT.macosPermissionsChanged, trigger)
        .then((fn) => {
          if (active) unlisten = fn;
          else fn();
        })
        .catch(() => {});
    }
    return () => {
      active = false;
      window.removeEventListener("focus", trigger);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      unlisten?.();
    };
  }, [enabled]);

  useEffect(() => {
    if (!isMacOS || !enabled || !pollActive) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState !== "hidden") {
        refreshRef.current();
      }
    }, MAC_PERMISSION_POLL_MS);
    return () => window.clearInterval(timer);
  }, [enabled, pollActive]);
}

/**
 * Mac 引导与界面内按需处理的系统权限状态：
 * - 辅助功能（permissions）：自动把文字输入到当前软件，基础语音输入必选；
 * - 输入监控（inputMonitoring）：仅 Caps Lock 快捷键需要；
 * - 屏幕录制（screenRecording）：仅看屏识词、智能助手看屏与系统音频字幕需要；
 * - 麦克风（microphone）：被系统拒绝时阻断收音。
 * Windows 不需要额外辅助功能授权，相关项恒为就绪。
 */
export function useSetupPermissions(enabled = true) {
  const [checks, setChecks] = useState<SetupCheckResult[]>([]);
  const [loaded, setLoaded] = useState(!isMacOS);
  const [requesting, setRequesting] = useState(false);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const setError = (id: string, message: string) => setErrors((current) => ({ ...current, [id]: message }));

  const refresh = useCallback(() => {
    if (!isMacOS) {
      setLoaded(true);
      return;
    }
    void cmd<SetupStatus>(CMD.getSetupStatus)
      .then((status) => {
        if (!status || !Array.isArray(status.checks)) return;
        setChecks(status.checks);
        setError("permissions", "");
        setQueryData(setupStatusQuery, status);
      })
      .catch((reason) => setError("permissions", t("onboarding.perm.error.readStatus", { reason: String(reason) })))
      .finally(() => setLoaded(true));
  }, []);

  useEffect(() => {
    if (!enabled) return;
    refresh();
  }, [enabled, refresh]);

  const check = (id: string) => checks.find((item) => item.id === id);
  const textInputReady = !isMacOS || check("permissions")?.status === "ready";
  const inputMonitoringReady = !isMacOS || check("inputMonitoring")?.status === "ready";
  const screenRecordingReady = !isMacOS || check("screenRecording")?.status === "ready";
  const microphoneDenied = check("microphone")?.status === "blocked" && check("microphone")?.action === "privacy:microphone";
  const anyPending = !textInputReady || !inputMonitoringReady || !screenRecordingReady || microphoneDenied;

  useMacPermissionAutoRefresh(anyPending, refresh, enabled);

  const requestTextInput = async () => {
    setRequesting(true);
    setError("permissions", "");
    try {
      const next = await cmd<SetupCheckResult>(CMD.requestSetupPermissions);
      if (next?.id) {
        setChecks((current) => [...current.filter((item) => item.id !== next.id), next]);
      }
      refresh();
    } catch (reason) {
      setError("permissions", t("onboarding.perm.error.grant", { reason: String(reason) }));
    } finally {
      setRequesting(false);
    }
  };

  const openSettings = (id: string, kind: string) => {
    setError(id, "");
    void cmd(CMD.openPrivacySettings, { kind })
      .catch((reason) => setError(id, t("onboarding.perm.error.openSettings", { reason: String(reason) })));
  };

  return {
    needed: isMacOS,
    loaded,
    textInputReady,
    inputMonitoringReady,
    screenRecordingReady,
    microphoneDenied,
    check,
    errors,
    requesting,
    refresh,
    requestTextInput,
    openSettings,
  };
}

export type SetupPermissionsState = ReturnType<typeof useSetupPermissions>;
