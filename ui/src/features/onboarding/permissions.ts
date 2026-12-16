import { useCallback, useEffect, useState } from "react";
import { setupStatusQuery } from "@/features/app/pageQueries";
import { setQueryData } from "@/hooks/useCachedQuery";
import { t } from "@/i18n";
import { isMacOS } from "@/lib/platform";
import { CMD, cmd, type SetupCheckResult, type SetupStatus } from "@/lib/tauri";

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
    if (!isMacOS) return;
    // 授权在系统设置里完成，回到软件时重新读取。
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [enabled, refresh]);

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

  const check = (id: string) => checks.find((item) => item.id === id);

  return {
    needed: isMacOS,
    loaded,
    textInputReady: !isMacOS || check("permissions")?.status === "ready",
    inputMonitoringReady: !isMacOS || check("inputMonitoring")?.status === "ready",
    screenRecordingReady: !isMacOS || check("screenRecording")?.status === "ready",
    microphoneDenied: check("microphone")?.status === "blocked" && check("microphone")?.action === "privacy:microphone",
    check,
    errors,
    requesting,
    refresh,
    requestTextInput,
    openSettings,
  };
}

export type SetupPermissionsState = ReturnType<typeof useSetupPermissions>;
