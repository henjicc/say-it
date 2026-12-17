import { useCallback, useEffect, useState } from "react";
import { ShieldAlert } from "lucide-react";
import { WindowDragStrip } from "@/components/layout/WindowDragStrip";
import { Button } from "@/components/ui/Button";
import { setupStatusQuery } from "@/features/app/pageQueries";
import { useMacPermissionAutoRefresh } from "@/features/onboarding/permissions";
import { fetchQuery, useQueryData } from "@/hooks/useCachedQuery";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { CMD, cmd, type SetupStatus } from "@/lib/tauri";

/**
 * macOS 核心权限缺失常驻横幅：
 * 当「辅助功能」（决定自动上屏）或「麦克风权限被拒绝」时，在主界面内容区顶部醒目提示，
 * 避免用户遇到「识别出来了却没上屏、只能手动粘贴」却找不到原因。
 */
export function MacPermissionBanner({
  suppressed,
  macPro = false,
  onVisibleChange,
}: {
  suppressed: boolean;
  macPro?: boolean;
  onVisibleChange?: (visible: boolean) => void;
}) {
  const t = useT();
  const status = useQueryData<SetupStatus>(setupStatusQuery);
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState("");

  const refresh = useCallback(() => {
    void fetchQuery(setupStatusQuery, true).catch(() => {});
  }, []);

  useEffect(() => {
    if (!isMacOS || suppressed) return;
    refresh();
  }, [refresh, suppressed]);

  const accessibilityBlocked = Boolean(
    isMacOS && !suppressed && status?.checks?.some(
      (item) => item.id === "permissions" && item.status === "blocked",
    ),
  );
  const micDenied = Boolean(
    isMacOS && !suppressed && status?.checks?.some(
      (item) => item.id === "microphone" && item.status === "blocked" && item.action === "privacy:microphone",
    ),
  );
  const visible = accessibilityBlocked || micDenied;

  useMacPermissionAutoRefresh(visible, refresh, !suppressed);

  useEffect(() => {
    onVisibleChange?.(visible);
    return () => onVisibleChange?.(false);
  }, [onVisibleChange, visible]);

  if (!visible) return null;

  const showAccessibility = accessibilityBlocked;
  const isError = !showAccessibility && micDenied;

  const handleAction = async () => {
    setBusy(true);
    setActionError("");
    try {
      if (showAccessibility) {
        await cmd(CMD.requestSetupPermissions);
      } else {
        await cmd(CMD.openPrivacySettings, { kind: "microphone" });
      }
      await fetchQuery(setupStatusQuery, true);
    } catch (reason) {
      setActionError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      {macPro && <WindowDragStrip />}
      <div
        role="alert"
        className={cn(
          "flex flex-none items-center justify-between gap-3 border-[var(--color-line)] px-5 py-2.5",
          macPro ? "border-y" : "border-b",
          isError
            ? "bg-[color-mix(in_srgb,var(--color-err)_10%,transparent)]"
            : "bg-[color-mix(in_srgb,var(--color-warn)_10%,transparent)]",
        )}
      >
        <div className="flex min-w-0 items-center gap-2.5">
          <ShieldAlert
            aria-hidden
            className={cn(
              "h-4 w-4 shrink-0",
              isError ? "text-[var(--color-err)]" : "text-[var(--color-warn)]",
            )}
            strokeWidth={1.8}
          />
          <div className="min-w-0">
            <p className="truncate text-xs font-medium text-[var(--color-fg)]">
              {showAccessibility
                ? t("common.permissionBanner.accessibility")
                : t("common.permissionBanner.microphone")}
            </p>
            {actionError && (
              <p className="mt-0.5 truncate text-[11px] text-[var(--color-err)]">{actionError}</p>
            )}
          </div>
        </div>
        <Button
          size="sm"
          variant="primary"
          disabled={busy}
          onClick={() => void handleAction()}
          className="shrink-0"
        >
          {showAccessibility
            ? (busy ? t("onboarding.permission.requesting") : t("onboarding.permission.grant"))
            : t("onboarding.permission.openSettings")}
        </Button>
      </div>
    </>
  );
}
