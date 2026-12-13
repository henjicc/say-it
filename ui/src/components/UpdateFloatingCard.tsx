import { X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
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
  let badge = pluginUpdates.length > 0 && modelUpdates.length === 0 ? "插件更新" : "模型更新";
  let title = "";
  let description = "";

  if (appUpdate && extraCount > 0) {
    badge = modelUpdates.length > 0 && pluginUpdates.length > 0
      ? "软件 + 模型与插件"
      : pluginUpdates.length > 0
        ? "软件 + 插件"
        : "软件 + 模型";
    const extras: string[] = [];
    if (modelUpdates.length > 0) extras.push(`${modelUpdates.length} 个模型`);
    if (pluginUpdates.length > 0) extras.push(`${pluginUpdates.length} 个插件`);
    title = `发现软件 ${formatVersion(appUpdate.version)} 及 ${extras.join("、")}更新`;
    const names = [
      ...modelUpdates.map((item) => item.plugin.name),
      ...pluginUpdates.map((item) => item.plugin.name),
    ];
    description = `${names.join("、")} 也有新版本可升级`;
  } else if (appUpdate) {
    badge = "软件更新";
    title = ready
      ? `软件 ${formatVersion(appUpdate.version)} 已就绪`
      : `发现软件新版本 ${formatVersion(appUpdate.version)}`;
    description = ready
      ? "安装包已下载并校验通过，随时可以安装"
      : `${formatBytes(appUpdate.sizeBytes)} · 点击查看更新内容并下载`;
  } else if (modelUpdates.length === 1 && pluginUpdates.length === 0) {
    const item = modelUpdates[0];
    title = `${item.plugin.name} 可更新至 ${formatVersion(item.pack.version)}`;
    description = item.pack.notes?.trim() || `当前 ${formatVersion(item.plugin.version)} · ${formatBytes(item.pack.sizeBytes)}`;
  } else if (pluginUpdates.length === 1 && modelUpdates.length === 0) {
    const item = pluginUpdates[0];
    title = `${item.plugin.name} 可更新至 ${formatVersion(item.official.version)}`;
    description = item.official.notes?.trim()
      || `当前 ${formatVersion(item.plugin.version)}${item.official.sizeBytes > 0 ? ` · ${formatBytes(item.official.sizeBytes)}` : ""}`;
  } else if (modelUpdates.length > 0 && pluginUpdates.length > 0) {
    badge = "模型与插件更新";
    title = `${modelUpdates.length} 个本地模型与 ${pluginUpdates.length} 个插件有更新`;
    description = [
      ...modelUpdates.map((item) => `${item.plugin.name} (${formatVersion(item.pack.version)})`),
      ...pluginUpdates.map((item) => `${item.plugin.name} (${formatVersion(item.official.version)})`),
    ].join("、");
  } else if (pluginUpdates.length > 0) {
    title = `${pluginUpdates.length} 个官方插件有更新`;
    description = pluginUpdates
      .map((item) => `${item.plugin.name} (${formatVersion(item.official.version)})`)
      .join("、");
  } else {
    title = `${modelUpdates.length} 个本地模型有更新`;
    description = modelUpdates
      .map((item) => `${item.plugin.name} (${formatVersion(item.pack.version)})`)
      .join("、");
  }

  return (
    <aside
      role="status"
      aria-live="polite"
      aria-label="发现可用更新"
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
          label="稍后提醒"
          className="-mt-1 -mr-1 shrink-0"
          onClick={() => dismissFloatingCard(signature)}
        >
          <X className="h-3.5 w-3.5" aria-hidden />
        </IconButton>
      </div>
      <div className="mt-3 flex items-center justify-end gap-2">
        <Button size="sm" variant="text" onClick={() => dismissFloatingCard(signature)}>
          稍后再说
        </Button>
        <Button size="sm" variant="primary" onClick={openModal}>
          查看更新
        </Button>
      </div>
    </aside>
  );
}
