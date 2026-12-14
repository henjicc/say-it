import { useCallback, useRef } from "react";
import { message } from "@tauri-apps/plugin-dialog";
import { useT } from "@/i18n";

export function useErrorDetailsDialog() {
  const t = useT();
  const open = useRef(false);
  return useCallback(async (details: string) => {
    if (open.current) return;
    open.current = true;
    try {
      // 使用独立原生弹窗，避免长错误被悬浮球的小窗口裁切；传值保留当次错误。
      await message(details || t("assistant.orb.errorFallback"), {
        title: t("assistant.orb.errorDialogTitle"),
        kind: "error",
        buttons: { ok: t("assistant.orb.errorDialogClose") },
      });
    } finally {
      open.current = false;
    }
  }, [t]);
}
