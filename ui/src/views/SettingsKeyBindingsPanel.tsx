import { useMemo, useState } from "react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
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
import { isWindows } from "@/lib/platform";
import { fetchQuery, useCachedQuery } from "@/hooks/useCachedQuery";

/** 一个快捷键：这里改和在功能页里改是同一份，改完各处一起更新。 */
function BindingRow({ item }: { item: ShortcutBindingItem }) {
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
  const message = error || (item.registrationError && `当前未生效：${item.registrationError}`);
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
            aria-label={`${item.name}的触发方式`}
            value={item.triggerMode}
            disabled={busy}
            onChange={(event) => void run((current) => updateShortcutBinding(current, current, event.target.value as ShortcutTriggerMode))}
          >
            <option value="toggle">按一下</option>
            <option value="pressHold">按住</option>
          </Select>
        )}
        {item.keyCode && !item.triggerModeEditable && (
          <span className="shrink-0 whitespace-nowrap text-right text-[12px] text-[var(--color-fg-subtle)]">按一下</span>
        )}
        <div className="min-w-0 max-w-[14rem] flex-initial">
          <ShortcutRecorder
            value={item}
            disabled={busy}
            ariaLabel={`${item.name}的快捷键`}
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
  const { data: items, error: loadError, refresh: load } = useCachedQuery(shortcutBindingsQuery);
  const error = loadError && !items ? `读取快捷键失败：${loadError}` : "";

  const groups = useMemo(() => [
    {
      title: "语音输入",
      items: items?.filter((item) =>
        item.target.kind === "dictationMain"
        || item.target.kind === "dictationExtra"
        || item.target.kind === "dictationProfile",
      ) ?? [],
    },
    { title: "助手", items: items?.filter((item) => item.target.kind === "assistant") ?? [] },
    { title: "字幕", items: items?.filter((item) => item.target.kind === "subtitles") ?? [] },
  ], [items]);

  if (error) {
    return (
      <Group>
        <Row label="读取快捷键失败" message={<span role="alert" className="text-[var(--color-err)]">{error}</span>}>
          <Button size="sm" onClick={() => void load()}>重新读取</Button>
        </Row>
      </Group>
    );
  }

  return (
    <InspectorBody>
      {groups.filter((group) => group.items.length > 0).map((group, index) => (
        <Group
          key={group.title}
          title={group.title}
          description={index === 0
            ? (isWindows
              ? "支持单键、组合键、鼠标侧键（X1 / X2）、右 Alt/Ctrl/Shift、小键盘以及 Caps Lock + 任意键；点击录入，Esc 取消，Delete 清除。"
              : "支持单键、组合键与鼠标侧键（X1 / X2）；点击录入，Esc 取消，Delete 清除。")
            : undefined}
        >
          {group.items.map((item) => <BindingRow key={shortcutTargetKey(item.target)} item={item} />)}
        </Group>
      ))}
    </InspectorBody>
  );
}
