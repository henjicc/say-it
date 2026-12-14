import { useEffect, useState } from "react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { SectionHeader } from "@/components/ui/SectionHeader";
import { useT, type MessageKey } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";

/** 每个原生窗口可以摆出来的状态；键是后端认识的窗口名和状态名。测试用假数据，不录音、不识别。 */
const WINDOWS: { key: string; labelKey: MessageKey; hintKey: MessageKey; scenes: [string, MessageKey][] }[] = [
  {
    key: "indicator",
    labelKey: "developer.nativeWindows.indicator.label",
    hintKey: "developer.nativeWindows.indicator.hint",
    scenes: [
      ["recording", "developer.nativeWindows.indicator.recording"],
      ["processing", "developer.nativeWindows.indicator.processing"],
      ["smartProcessing", "developer.nativeWindows.indicator.smartProcessing"],
      ["fallback", "developer.nativeWindows.indicator.fallback"],
      ["notice", "developer.nativeWindows.indicator.notice"],
    ],
  },
  {
    key: "orb",
    labelKey: "developer.nativeWindows.orb.label",
    hintKey: "developer.nativeWindows.orb.hint",
    scenes: [
      ["idle", "developer.nativeWindows.orb.idle"],
      ["armed", "developer.nativeWindows.orb.armed"],
      ["positioning", "developer.nativeWindows.orb.positioning"],
      ["moving", "developer.nativeWindows.orb.moving"],
      ["recording", "developer.nativeWindows.orb.recording"],
      ["processing", "developer.nativeWindows.orb.processing"],
      ["smartProcessing", "developer.nativeWindows.orb.smartProcessing"],
      ["success", "developer.nativeWindows.orb.success"],
      ["fallback", "developer.nativeWindows.orb.fallback"],
      ["error", "developer.nativeWindows.orb.error"],
      ["cancelled", "developer.nativeWindows.orb.cancelled"],
      ["busy", "developer.nativeWindows.orb.busy"],
      ["submitting", "developer.nativeWindows.orb.submitting"],
      ["submitted", "developer.nativeWindows.orb.submitted"],
    ],
  },
  {
    key: "subtitle",
    labelKey: "developer.nativeWindows.subtitle.label",
    hintKey: "developer.nativeWindows.subtitle.hint",
    scenes: [
      ["original", "developer.nativeWindows.subtitle.original"],
      ["translated", "developer.nativeWindows.subtitle.translated"],
    ],
  },
  {
    key: "recorder",
    labelKey: "developer.nativeWindows.recorder.label",
    hintKey: "developer.nativeWindows.recorder.hint",
    scenes: [
      ["recording", "developer.nativeWindows.recorder.recording"],
      ["micLost", "developer.nativeWindows.recorder.micLost"],
      ["systemLost", "developer.nativeWindows.recorder.systemLost"],
    ],
  },
  {
    key: "answer",
    labelKey: "developer.nativeWindows.answer.label",
    hintKey: "developer.nativeWindows.answer.hint",
    scenes: [
      ["short", "developer.nativeWindows.answer.short"],
      ["thread", "developer.nativeWindows.answer.thread"],
      ["streaming", "developer.nativeWindows.answer.streaming"],
      ["voice", "developer.nativeWindows.answer.voice"],
      ["error", "developer.nativeWindows.answer.error"],
    ],
  },
  {
    key: "orbMenu",
    labelKey: "developer.nativeWindows.orbMenu.label",
    hintKey: "developer.nativeWindows.orbMenu.hint",
    scenes: [
      ["default", "developer.nativeWindows.orbMenu.default"],
      ["error", "developer.nativeWindows.orbMenu.error"],
    ],
  },
];

/** 用假数据把原生窗口摆到屏幕上看外观和手感；窗口上的操作不触发真实动作。一次只摆出一个。 */
export function NativeWindowsPanel() {
  const t = useT();
  const [shown, setShown] = useState<{ window: string; scene: string } | null>(null);
  const [message, setMessage] = useState("");

  // 离开这一页就收起测试窗口，交还给真实状态。
  useEffect(() => () => void cmd(CMD.devNativeWindowTestStop).catch(() => {}), []);

  const hide = () => {
    setMessage("");
    cmd(CMD.devNativeWindowTestStop)
      .then(() => setShown(null))
      .catch((reason: unknown) => setMessage(String(reason)));
  };

  // 点已选中的一项会重新摆一次：通知会自己消失，字幕条和录制条也可能被它们自己的按钮收起。
  const show = (window: string, scene: string) => {
    setMessage("");
    cmd(CMD.devNativeWindowTest, { window, scene })
      .then(() => setShown({ window, scene }))
      .catch((reason: unknown) => {
        setShown(null);
        setMessage(String(reason));
      });
  };

  return (
    <InspectorBody>
      {WINDOWS.map((item) => (
        <section key={item.key} className="flex flex-col gap-2">
          <SectionHeader title={t(item.labelKey)} description={t(item.hintKey)} />
          <div className="flex flex-wrap gap-2">
            {item.scenes.map(([scene, labelKey]) => {
              const active = shown?.window === item.key && shown.scene === scene;
              return (
                <Button
                  key={scene}
                  size="sm"
                  variant={active ? "primary" : "ghost"}
                  aria-pressed={active}
                  onClick={() => show(item.key, scene)}
                >
                  {t(labelKey)}
                </Button>
              );
            })}
          </div>
        </section>
      ))}
      <div className="flex items-center gap-3">
        <Button size="sm" variant="text" onClick={hide}>{t("developer.nativeWindows.hide")}</Button>
        {message && <span role="alert" className="text-[13px] text-[var(--color-err)]">{message}</span>}
      </div>
    </InspectorBody>
  );
}
