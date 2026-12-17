import { useCallback, useEffect, useRef, useState } from "react";
import { CheckCircle2, CircleAlert } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { Modal } from "@/components/ui/Modal";
import { useMacPermissionAutoRefresh } from "@/features/onboarding/permissions";
import { useI18n, useT } from "@/i18n";
import { isMacOS } from "@/lib/platform";
import { useLocaleStore } from "@/store/useLocaleStore";
import { CMD, cmd, type SetupStatus } from "@/lib/tauri";
import { fetchQuery, useQueryData } from "@/hooks/useCachedQuery";
import { setupStatusQuery } from "@/features/app/pageQueries";

export { setupStatusQuery };

/** 各项关键能力（麦克风、权限、识别服务、快捷键）的检查结果与处理入口。 */
export function EnvironmentStatus() {
  const { t } = useI18n();
  const backendLocaleSeq = useLocaleStore((s) => s.backendLocaleSeq);
  // 每次打开都重新检查；检查期间先列出上一次的结果。
  const status = useQueryData<SetupStatus>(setupStatusQuery);
  const [error, setError] = useState("");
  const [checking, setChecking] = useState(true);
  const [revision, setRevision] = useState(0);
  const prevSeqRef = useRef(backendLocaleSeq);

  useEffect(() => {
    if (prevSeqRef.current === backendLocaleSeq) return;
    prevSeqRef.current = backendLocaleSeq;
    setRevision((current) => current + 1);
  }, [backendLocaleSeq]);

  useEffect(() => {
    let active = true;
    setChecking(true);
    setError("");
    void fetchQuery(setupStatusQuery, true)
      .catch((cause) => { if (active) setError(String(cause)); })
      .finally(() => { if (active) setChecking(false); });
    return () => { active = false; };
  }, [revision]);

  const pending = status?.checks.filter((check) => check.status !== "ready").length ?? 0;
  const triggerRefresh = useCallback(() => {
    setRevision((current) => current + 1);
  }, []);

  // 权限在系统设置里改，切回软件或授权生效后自动重新检查。
  useMacPermissionAutoRefresh(pending > 0, triggerRefresh);
  useEffect(() => {
    if (isMacOS) return;
    window.addEventListener("focus", triggerRefresh);
    return () => window.removeEventListener("focus", triggerRefresh);
  }, [triggerRefresh]);
  const runAction = (command: string, args?: Record<string, unknown>) => {
    setError("");
    void cmd(command, args).then(() => setRevision((current) => current + 1)).catch((cause) => setError(String(cause)));
  };
  return <>
    <div className="flex min-h-[var(--row-h)] items-center justify-between gap-4 px-5">
      <p role="status" className="min-w-0 break-words text-[13px] text-[var(--color-fg-muted)]">
        {checking
          ? t("settings.setup.checking")
          : error
            ? t("settings.setup.checkFailed")
            : !status?.checks.length
              ? t("settings.setup.noResults")
              : pending
                ? t(pending === 1 ? "settings.setup.pendingCountOne" : "settings.setup.pendingCountOther", { count: pending })
                : t("settings.setup.allReady")}
      </p>
      <Button size="sm" disabled={checking} onClick={() => setRevision((current) => current + 1)}>{t("settings.setup.recheck")}</Button>
    </div>
    {error && <p role="alert" className="break-words px-5 pb-3 text-xs text-[var(--color-err)]">{error}</p>}
    {status && <ul className="divide-y divide-[var(--color-line)] border-t border-[var(--color-line)]">
      {status.checks.map((check) => <li key={check.id} className="flex items-start gap-3 px-5 py-3">
        {check.status === "ready"
          ? <CheckCircle2 aria-hidden className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-ok)]" />
          : <CircleAlert aria-hidden className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-warn)]" />}
        <div className="min-w-0 flex-1">
          <p className="text-[13px] text-[var(--color-fg)]">
            {check.title}
            <span className="ml-2 text-xs text-[var(--color-fg-muted)]">
              {check.status === "ready" ? t("settings.setup.statusReady") : t("settings.setup.statusPending")}
            </span>
          </p>
          <p className="mt-1 break-words text-xs leading-5 text-[var(--color-fg-muted)]">{check.message}</p>
        </div>
        {check.action?.startsWith("privacy:") && (
          <Button size="sm" onClick={() => runAction(CMD.openPrivacySettings, { kind: check.action!.slice("privacy:".length) })}>
            {t("settings.setup.openSystemSettings")}
          </Button>
        )}
        {check.action === "permissions" && (
          <Button size="sm" onClick={() => runAction(CMD.requestSetupPermissions)}>
            {t("settings.setup.grantPermissions")}
          </Button>
        )}
      </li>)}
    </ul>}
  </>;
}

export function SettingsSetupPanel() {
  const t = useT();
  const [showStatus, setShowStatus] = useState(false);
  // 每次打开都重新挂载并检查，关闭后立刻重开也拿到最新结果。
  const [opened, setOpened] = useState(0);
  return (
    <Group>
      <Row label={t("settings.setup.rowLabel")}>
        <Button size="sm" aria-haspopup="dialog" onClick={() => { setOpened((count) => count + 1); setShowStatus(true); }}>{t("settings.setup.envStatus")}</Button>
        <Button size="sm" onClick={() => window.dispatchEvent(new Event("sayit-open-setup"))}>{t("settings.setup.rerunGuide")}</Button>
      </Row>
      <Modal open={showStatus} onClose={() => setShowStatus(false)} title={t("settings.setup.envStatus")} padded={false} className="max-w-xl" bodyClassName="py-1">
        <EnvironmentStatus key={opened} />
      </Modal>
    </Group>
  );
}
