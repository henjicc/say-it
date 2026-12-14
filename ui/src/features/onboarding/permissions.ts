import { useEffect, useState } from "react";
import { t } from "@/i18n";
import { isMacOS } from "@/lib/platform";
import { CMD, cmd, type SetupCheckResult, type SetupStatus } from "@/lib/tauri";

/** 引导里只给入口、不能就地授予的权限：缺失时打开系统设置对应页面。只在用到时才有检查结果。 */
export const PRIVACY_ROWS = [
  {
    id: "screenRecording",
    kind: "screen-recording",
    get label() {
      return t("onboarding.perm.screenRecording.label");
    },
    get hint() {
      return t("onboarding.perm.screenRecording.hint");
    },
    get pending() {
      return t("onboarding.permission.screenRecording.pending");
    },
  },
  {
    id: "inputMonitoring",
    kind: "input-monitoring",
    get label() {
      return t("onboarding.perm.inputMonitoring.label");
    },
    get hint() {
      return t("onboarding.perm.inputMonitoring.hint");
    },
    get pending() {
      return t("onboarding.perm.inputMonitoring.pending");
    },
  },
] as const;

/**
 * Mac 引导里要用户处理的系统权限：辅助功能（把文字输入其他软件）可就地申请，
 * 其余见 PRIVACY_ROWS。Windows 不需要额外授权，恒为就绪。
 */
export function useSetupPermissions() {
  const [checks, setChecks] = useState<SetupCheckResult[]>([]);
  const [requesting, setRequesting] = useState(false);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const setError = (id: string, message: string) => setErrors((current) => ({ ...current, [id]: message }));

  useEffect(() => {
    if (!isMacOS) return;
    const refresh = () => void cmd<SetupStatus>(CMD.getSetupStatus)
      .then((status) => setChecks(status.checks))
      .catch((reason) => setError("permissions", t("onboarding.perm.error.readStatus", { reason: String(reason) })));
    refresh();
    // 授权在系统设置里完成，回到软件时重新读取。
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, []);

  const requestTextInput = async () => {
    setRequesting(true);
    setError("permissions", "");
    try {
      const next = await cmd<SetupCheckResult>(CMD.requestSetupPermissions);
      setChecks((current) => [...current.filter((item) => item.id !== next.id), next]);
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
    textInputReady: !isMacOS || checks.find((item) => item.id === "permissions")?.status === "ready",
    check: (id: string) => checks.find((item) => item.id === id),
    errors,
    requesting,
    requestTextInput,
    openSettings,
  };
}
