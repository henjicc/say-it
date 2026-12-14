import { useEffect, useState } from "react";
import { open as openFolderDialog } from "@tauri-apps/plugin-dialog";
import { FolderOpen, RotateCcw } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { CUSTOM_DATA_SUBDIR, resolveDataDirPreview } from "@/features/onboarding/setup";
import { useT } from "@/i18n";
import { isMacOS } from "@/lib/platform";
import { CMD, cmd, type DataRootStatus } from "@/lib/tauri";

/**
 * 引导内的数据目录选择弹窗：支持系统目录选择或手动输入路径（含磁盘根目录如 D:\），
 * 实时预览自动新建的 `SayItData` 专属目录。
 */
export function DataDirModal({
  open,
  status,
  onClose,
  onApplied,
}: {
  open: boolean;
  status: DataRootStatus | undefined;
  onClose: () => void;
  onApplied: (next: DataRootStatus) => void;
}) {
  const t = useT();
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    if (!open) return;
    setDraft(status?.configuredRoot ?? "");
    setError("");
    setBusy(false);
  }, [open, status?.configuredRoot]);

  const defaultRoot = status?.defaultRoot ?? "";
  const preview = resolveDataDirPreview(draft, defaultRoot, isMacOS);
  const unchanged = Boolean(
    status && preview.trim().toLowerCase() === status.configuredRoot.trim().toLowerCase(),
  );

  const browse = async () => {
    setError("");
    try {
      const picked = await openFolderDialog({
        directory: true,
        multiple: false,
        title: t("onboarding.dataDir.title"),
      });
      if (typeof picked === "string" && picked) setDraft(picked);
    } catch (reason) {
      setError(t("onboarding.dataDir.browseError", { reason: String(reason) }));
    }
  };

  const confirm = async () => {
    const trimmed = draft.trim();
    if (!trimmed) {
      setError(t("onboarding.dataDir.emptyError"));
      return;
    }
    if (unchanged) {
      onClose();
      return;
    }
    setBusy(true);
    setError("");
    try {
      const next = await cmd<DataRootStatus>(CMD.migrateDataRoot, { target: trimmed });
      onApplied(next);
      onClose();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={busy ? undefined : onClose}
      title={t("onboarding.dataDir.title")}
      className="max-w-[460px]"
      footer={
        <>
          <Button variant="text" size="sm" disabled={busy} onClick={onClose}>
            {t("onboarding.dataDir.cancel")}
          </Button>
          <Button variant="primary" size="sm" disabled={busy || !draft.trim()} onClick={() => void confirm()}>
            {busy ? t("onboarding.dataDir.switching") : t("onboarding.dataDir.confirm")}
          </Button>
        </>
      }
    >
      <div className="space-y-4">
        <p className="text-xs leading-relaxed text-[var(--color-fg-muted)]">
          {t("onboarding.dataDir.hintBeforeRoot")}
          <span className="font-mono text-[var(--color-fg)]">{isMacOS ? "/Volumes/SSD" : "D:\\"}</span>
          {t("onboarding.dataDir.hintBeforeSubdir")}
          <span className="font-mono font-medium text-[var(--color-fg)]">{CUSTOM_DATA_SUBDIR}</span>
          {t("onboarding.dataDir.hintAfterSubdir")}
        </p>

        <div className="space-y-2">
          <div className="flex items-center justify-between">
            <label htmlFor="onboarding-data-dir-input" className="text-xs font-medium text-[var(--color-fg-muted)]">
              {t("onboarding.dataDir.pathLabel")}
            </label>
            <div className="flex items-center gap-2">
              {status?.isCustom && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => setDraft(status.defaultRoot)}
                  className="inline-flex items-center gap-1 text-xs text-[var(--color-fg-subtle)] hover:text-[var(--color-fg)] disabled:opacity-40"
                >
                  <RotateCcw className="h-3 w-3" aria-hidden />
                  {t("onboarding.dataDir.restoreDefault")}
                </button>
              )}
              <Button size="sm" disabled={busy} onClick={() => void browse()}>
                <FolderOpen className="h-3.5 w-3.5" aria-hidden />
                {t("onboarding.dataDir.browse")}
              </Button>
            </div>
          </div>
          <Input
            id="onboarding-data-dir-input"
            value={draft}
            disabled={busy}
            onChange={(event) => {
              setDraft(event.target.value);
              setError("");
            }}
            placeholder={isMacOS ? "/Users/username/Documents" : "D:\\"}
            className="font-mono text-xs"
            spellCheck={false}
          />
        </div>

        <div className="rounded-[var(--radius-sm)] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)] px-3 py-2.5 text-xs">
          <div className="font-medium text-[var(--color-accent-text)]">{t("onboarding.dataDir.previewLabel")}</div>
          <div className="mt-1 break-all font-mono text-[var(--color-fg)]">{preview || "—"}</div>
        </div>

        {error && (
          <p role="alert" className="text-xs leading-relaxed text-[var(--color-err)]">
            {error}
          </p>
        )}
      </div>
    </Modal>
  );
}
