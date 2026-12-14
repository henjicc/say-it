import { X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { useT } from "@/i18n";
import { formatBytes, useAvailableUpdates, useUpdaterStore } from "@/store/useUpdaterStore";

function formatVersion(version: string) {
  const trimmed = version.trim();
  return /^v/i.test(trimmed) ? trimmed : `v${trimmed}`;
}

/**
 * 右下角非模态更新轻浮卡：无遮罩、不抢焦点，软件本体、本地模型与官方插件更新合并为一张卡展示。
 * 关闭或点击「稍后再说」后本次进程不再对同一更新组合重复提示，持久角标仍保留在侧栏/顶栏与托盘中。
 */
export function UpdateFloatingCard({ suppressed = false }: { suppressed?: boolean }) {
  const t = useT();
  const snapshot = useUpdaterStore((s) => s.snapshot);
  const modalOpen = useUpdaterStore((s) => s.modalOpen);
  const dismissedSignature = useUpdaterStore((s) => s.dismissedSignature);
  const dismissFloatingCard = useUpdaterStore((s) => s.dismissFloatingCard);
  const openModal = useUpdaterStore((s) => s.openModal);
  const { appUpdate, modelUpdates, pluginUpdates, signature, hasAny } = useAvailableUpdates();

  if (suppressed || modalOpen || !hasAny || !signature) return null;
  if (snapshot?.autoCheck === false) return null;
  if (dismissedSignature === signature || snapshot?.promptedVersion === signature) return null;

  const ready = snapshot?.phase === "ready";
  const extraCount = modelUpdates.length + pluginUpdates.length;
  const sep = t("settings.updateCard.listSep");
  let badge = pluginUpdates.length > 0 && modelUpdates.length === 0
    ? t("settings.updateCard.badgePlugin")
    : t("settings.updateCard.badgeModel");
  let title = "";
  let description = "";

  if (appUpdate && extraCount > 0) {
    badge = modelUpdates.length > 0 && pluginUpdates.length > 0
      ? t("settings.updateCard.badgeAppModelPlugin")
      : pluginUpdates.length > 0
        ? t("settings.updateCard.badgeAppPlugin")
        : t("settings.updateCard.badgeAppModel");
    const extras: string[] = [];
    if (modelUpdates.length > 0) {
      extras.push(t(modelUpdates.length === 1 ? "settings.updateCard.modelCountOne" : "settings.updateCard.modelCountOther", { count: modelUpdates.length }));
    }
    if (pluginUpdates.length > 0) {
      extras.push(t(pluginUpdates.length === 1 ? "settings.updateCard.pluginCountOne" : "settings.updateCard.pluginCountOther", { count: pluginUpdates.length }));
    }
    title = t("settings.updateCard.titleAppAndExtras", {
      version: formatVersion(appUpdate.version),
      extras: extras.join(sep),
    });
    const names = [
      ...modelUpdates.map((item) => item.plugin.name),
      ...pluginUpdates.map((item) => item.plugin.name),
    ];
    description = t("settings.updateCard.descExtrasAlso", { names: names.join(sep) });
  } else if (appUpdate) {
    badge = t("settings.updateCard.badgeApp");
    title = ready
      ? t("settings.updateCard.titleAppReady", { version: formatVersion(appUpdate.version) })
      : t("settings.updateCard.titleAppNew", { version: formatVersion(appUpdate.version) });
    description = ready
      ? t("settings.updateCard.descAppReady")
      : t("settings.updateCard.descAppNew", { size: formatBytes(appUpdate.sizeBytes) });
  } else if (modelUpdates.length === 1 && pluginUpdates.length === 0) {
    const item = modelUpdates[0];
    title = t("settings.updateCard.titleSingleItem", {
      name: item.plugin.name,
      version: formatVersion(item.pack.version),
    });
    description = item.pack.notes?.trim()
      || t("settings.updateCard.descCurrentWithSize", {
        version: formatVersion(item.plugin.version),
        size: formatBytes(item.pack.sizeBytes),
      });
  } else if (pluginUpdates.length === 1 && modelUpdates.length === 0) {
    const item = pluginUpdates[0];
    title = t("settings.updateCard.titleSingleItem", {
      name: item.plugin.name,
      version: formatVersion(item.official.version),
    });
    description = item.official.notes?.trim()
      || (item.official.sizeBytes > 0
        ? t("settings.updateCard.descCurrentWithSize", {
            version: formatVersion(item.plugin.version),
            size: formatBytes(item.official.sizeBytes),
          })
        : t("settings.updateCard.descCurrent", { version: formatVersion(item.plugin.version) }));
  } else if (modelUpdates.length > 0 && pluginUpdates.length > 0) {
    badge = t("settings.updateCard.badgeModelPlugin");
    const modelsLabel = t(modelUpdates.length === 1 ? "settings.updateCard.localModelCountOne" : "settings.updateCard.localModelCountOther", { count: modelUpdates.length });
    const pluginsLabel = t(pluginUpdates.length === 1 ? "settings.updateCard.pluginCountOne" : "settings.updateCard.pluginCountOther", { count: pluginUpdates.length });
    title = t("settings.updateCard.titleModelsAndPlugins", { models: modelsLabel, plugins: pluginsLabel });
    description = [
      ...modelUpdates.map((item) => `${item.plugin.name} (${formatVersion(item.pack.version)})`),
      ...pluginUpdates.map((item) => `${item.plugin.name} (${formatVersion(item.official.version)})`),
    ].join(sep);
  } else if (pluginUpdates.length > 0) {
    title = t(pluginUpdates.length === 1 ? "settings.updateCard.titlePluginsOne" : "settings.updateCard.titlePluginsOther", { count: pluginUpdates.length });
    description = pluginUpdates
      .map((item) => `${item.plugin.name} (${formatVersion(item.official.version)})`)
      .join(sep);
  } else {
    title = t(modelUpdates.length === 1 ? "settings.updateCard.titleModelsOne" : "settings.updateCard.titleModelsOther", { count: modelUpdates.length });
    description = modelUpdates
      .map((item) => `${item.plugin.name} (${formatVersion(item.pack.version)})`)
      .join(sep);
  }

  return (
    <aside
      role="status"
      aria-live="polite"
      aria-label={t("settings.updateCard.ariaLabel")}
      data-state="open"
      className="dropdown-menu-panel [--dropdown-origin:bottom] fixed right-4 bottom-4 z-[var(--z-popover)] w-[328px] max-w-[calc(100vw-2rem)] rounded-[var(--radius-lg)] border border-[var(--color-line-strong)] bg-[var(--theme-overlay)] p-3.5 shadow-[var(--shadow-popover)]"
    >
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0 space-y-1">
          <div className="flex items-center gap-1.5">
            <span aria-hidden className="h-2 w-2 shrink-0 rounded-full bg-[var(--color-accent)]" />
            <span className="text-xs font-medium text-[var(--color-accent-text)]">{badge}</span>
          </div>
          <p className="text-[13px] font-semibold leading-snug text-[var(--color-fg)]">{title}</p>
          <p className="line-clamp-2 text-xs leading-relaxed text-[var(--color-fg-subtle)]">{description}</p>
        </div>
        <IconButton
          size="sm"
          label={t("settings.updateCard.remindLater")}
          className="-mt-1 -mr-1 shrink-0"
          onClick={() => dismissFloatingCard(signature)}
        >
          <X className="h-3.5 w-3.5" aria-hidden />
        </IconButton>
      </div>
      <div className="mt-3 flex items-center justify-end gap-2">
        <Button size="sm" variant="text" onClick={() => dismissFloatingCard(signature)}>
          {t("settings.updateCard.later")}
        </Button>
        <Button size="sm" variant="primary" onClick={openModal}>
          {t("settings.updateCard.viewUpdates")}
        </Button>
      </div>
    </aside>
  );
}
