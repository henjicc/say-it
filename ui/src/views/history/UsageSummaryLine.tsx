import { HelpLabel } from "@/components/ui/Tooltip";
import { useCachedQuery } from "@/hooks/useCachedQuery";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { formatLocaleNumber, useI18n } from "@/i18n";
import { EVT } from "@/lib/tauri";
import { usageSummaryQuery } from "@/features/app/pageQueries";

export { usageSummaryQuery };

/** 本地累计使用：只统计次数、字数和时长，不保存正文或音频。 */
export function UsageSummaryLine() {
  const { t, locale } = useI18n();
  const { data: usage, refresh } = useCachedQuery(usageSummaryQuery);
  useTauriEvent(EVT.historyChanged, () => void refresh());
  if (!usage) return null;

  const formatDuration = (ms: number) => {
    const minutes = Math.round(ms / 60_000);
    if (minutes < 60) {
      return t("settings.usage.minutes", { minutes: formatLocaleNumber(minutes, undefined, locale) });
    }
    return t("settings.usage.hoursMinutes", {
      hours: formatLocaleNumber(Math.floor(minutes / 60), undefined, locale),
      minutes: formatLocaleNumber(minutes % 60, undefined, locale),
    });
  };

  const items = [
    t("settings.usage.actions", { count: formatLocaleNumber(usage.successfulActions, undefined, locale) }),
    t("settings.usage.chars", { count: formatLocaleNumber(usage.outputChars, undefined, locale) }),
    t("settings.usage.spoken", { duration: formatDuration(usage.spokenDurationMs) }),
    t("settings.usage.saved", { duration: formatDuration(usage.estimatedTimeSavedMs) }),
  ];
  return (
    <p className="text-xs text-[var(--color-fg-subtle)]">
      <HelpLabel content={t("settings.usage.tooltip")}>
        {items.join(" · ")}
      </HelpLabel>
    </p>
  );
}
