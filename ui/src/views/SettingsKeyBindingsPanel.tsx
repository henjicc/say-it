import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
import { ShortPressRows, supportsShortPress } from "@/views/dictation/ShortPressRows";
import { ShortcutRecorder } from "@/features/dictation/ShortcutRecorder";
import type { ShortcutTriggerMode } from "@/features/dictation/hotkeys";
import {
  clearShortcutBinding,
  shortcutBindingsQuery,
  shortcutTargetKey,
  updateShortcutBinding,
  type ShortcutBindingItem,
} from "@/features/hotkeys/catalog";
import { reportShortcutConflict } from "@/features/hotkeys/conflictFeedback";
import { useI18n, useT } from "@/i18n";
import { useLocaleStore } from "@/store/useLocaleStore";
import { isWindows } from "@/lib/platform";
import { fetchQuery, useCachedQuery } from "@/hooks/useCachedQuery";

/** 一个快捷键：这里改和在功能页里改是同一份，改完各处一起更新。 */
function BindingRow({ item }: { item: ShortcutBindingItem }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const run = async (operation: (current: ShortcutBindingItem) => Promise<ShortcutBindingItem[]>) => {
    setBusy(true);
    setError("");
    try {
      await operation(item);
    } catch (reason) {
      if (!reportShortcutConflict(reason)) setError(String(reason));
      await fetchQuery(shortcutBindingsQuery, true).catch(() => undefined);
    } finally {
      setBusy(false);
    }
  };
  // 注册失败时必须说出来：否则这里照样显示成已绑定，用户按了没反应也无从得知。
  const message = error || (item.registrationError && t("settings.keys.notActiveError", { error: item.registrationError }));
  return (
    <Row
      // 名称带着「语音输入 · 」这类前缀，分组标题已经说明了属于哪个功能。
      label={item.name.split(" · ").pop()}
      message={message && <span role="alert" className="text-[var(--color-err)]">{message}</span>}
    >
      <div className="flex min-w-0 items-center gap-2">
        {item.keyCode && item.triggerModeEditable && (
          <Select
            className="w-auto shrink-0"
            aria-label={t("settings.keys.triggerModeAria", { name: item.name })}
            value={item.triggerMode}
            disabled={busy}
            onChange={(event) => void run((current) => updateShortcutBinding(current, current, event.target.value as ShortcutTriggerMode))}
          >
            <option value="toggle">{t("settings.keys.triggerToggle")}</option>
            <option value="pressHold">{t("settings.keys.triggerHold")}</option>
          </Select>
        )}
        {item.keyCode && !item.triggerModeEditable && (
          <span className="shrink-0 whitespace-nowrap text-right text-[12px] text-[var(--color-fg-subtle)]">{t("settings.keys.triggerToggle")}</span>
        )}
        <div className="min-w-0 max-w-[14rem] flex-initial">
          <ShortcutRecorder
            value={item}
            disabled={busy}
            ariaLabel={t("settings.keys.shortcutAria", { name: item.name })}
            onChange={(shortcut) => void run((current) => updateShortcutBinding(current, shortcut, current.triggerMode))}
            onClear={() => void run(clearShortcutBinding)}
          />
        </div>
      </div>
    </Row>
  );
}

/** 全部快捷键的总览：一眼看清哪些键被占用、哪些没生效，也可以直接在这里改。 */
export function SettingsKeyBindingsPanel() {
  const { t } = useI18n();
  const backendLocaleSeq = useLocaleStore((s) => s.backendLocaleSeq);
  const { data: items, error: loadError, refresh: load } = useCachedQuery(shortcutBindingsQuery);
  const prevSeqRef = useRef(backendLocaleSeq);
  useEffect(() => {
    if (prevSeqRef.current === backendLocaleSeq) return;
    prevSeqRef.current = backendLocaleSeq;
    void load();
  }, [backendLocaleSeq, load]);

  const error = loadError && !items ? t("settings.keys.loadFailed", { error: String(loadError) }) : "";

  const groups = useMemo(() => [
    {
      key: "dictation",
      title: t("settings.keys.groupDictation"),
      items: items?.filter((item) =>
        item.target.kind === "dictationMain"
        || item.target.kind === "dictationExtra"
        || item.target.kind === "dictationProfile",
      ) ?? [],
    },
    { key: "assistant", title: t("settings.keys.groupAssistant"), items: items?.filter((item) => item.target.kind === "assistant") ?? [] },
    { key: "subtitles", title: t("settings.keys.groupSubtitles"), items: items?.filter((item) => item.target.kind === "subtitles") ?? [] },
  ], [items, t]);

  if (error) {
    return (
      <Group>
        <Row label={t("settings.keys.loadFailedLabel")} message={<span role="alert" className="text-[var(--color-err)]">{error}</span>}>
          <Button size="sm" onClick={() => void load()}>{t("settings.keys.reload")}</Button>
        </Row>
      </Group>
    );
  }

  return (
    <InspectorBody>
      {groups.filter((group) => group.items.length > 0).map((group, index) => (
        <Group
          key={group.key}
          title={group.title}
          description={index === 0
            ? (isWindows ? t("settings.keys.descWindows") : t("settings.keys.descMac"))
            : undefined}
        >
          {group.items.map((item) => (
            <Fragment key={shortcutTargetKey(item.target)}>
              <BindingRow item={item} />
              {(item.target.kind === "dictationMain" || item.target.kind === "dictationExtra")
                && supportsShortPress(item, group.items) && (
                  <ShortPressRows extraId={item.target.kind === "dictationExtra" ? item.target.shortcutId : undefined} />
                )}
            </Fragment>
          ))}
        </Group>
      ))}
    </InspectorBody>
  );
}
