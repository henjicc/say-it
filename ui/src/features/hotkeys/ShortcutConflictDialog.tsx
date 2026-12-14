import { TriangleAlert } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Modal } from "@/components/ui/Modal";
import { useT } from "@/i18n";
import { useShortcutConflictStore } from "./conflictFeedback";

export function ShortcutConflictDialog() {
  const t = useT();
  const message = useShortcutConflictStore((state) => state.message);
  const close = useShortcutConflictStore((state) => state.close);

  return (
    <Modal
      open={Boolean(message)}
      onClose={close}
      title={t("common.shortcutConflict.title")}
      className="max-w-md"
      showCloseButton={false}
      footer={
        <Button size="sm" variant="primary" autoFocus onClick={close}>{t("common.action.gotIt")}</Button>
      }
    >
      <div className="flex items-start gap-3">
        <div className="mt-0.5 rounded-full bg-[color-mix(in_srgb,var(--color-warn)_12%,transparent)] p-2 text-[var(--color-warn)]">
          <TriangleAlert className="h-4 w-4" aria-hidden />
        </div>
        <p className="min-w-0 flex-1 text-sm leading-relaxed text-[var(--color-fg-muted)]">{message}</p>
      </div>
    </Modal>
  );
}
