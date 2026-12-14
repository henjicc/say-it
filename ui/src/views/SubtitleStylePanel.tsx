import { useState } from "react";
import { useT } from "@/i18n";
import { Group, Row, SliderRow, ROW_CONTROL_W } from "@/components/ui/Group";
import { Input, Select } from "@/components/ui/Input";
import { ColorInput } from "@/components/ui/ColorInput";
import { RangeInput } from "@/components/ui/RangeInput";
import { Switch } from "@/components/ui/Switch";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/Button";
import { cn } from "@/lib/cn";
import { CMD, cmd } from "@/lib/tauri";
import { defaultSubtitleFontFamily, isMacOS } from "@/lib/platform";
import {
  useSubtitleStore,
  type SubtitleAnchor,
  type SubtitleAnimationEasing,
} from "@/store/useSubtitleStore";
import { useCachedQuery, type Query } from "@/hooks/useCachedQuery";

const FALLBACK_FONTS = isMacOS
  ? [defaultSubtitleFontFamily, "Hiragino Sans GB", "Heiti SC"]
  : [defaultSubtitleFontFamily, "SimHei", "KaiTi", "Segoe UI"];


const systemFontsQuery: Query<string[]> = {
  key: "systemFonts",
  load: () => cmd<string[]>(CMD.listSystemFonts),
};

/** 系统字体；读到之前或读不到时用内置常用字体。 */
function useSystemFonts() {
  const { data } = useCachedQuery(systemFontsQuery);
  return data?.length ? data : FALLBACK_FONTS;
}

function ColorRow({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
}) {
  const t = useT();
  return (
    <Row label={label}>
      <ColorInput value={value} onChange={onChange} label={label} />
      <Input className="w-28" aria-label={t("subtitles.style.colorHexAria", { label })} value={value} onChange={(event) => onChange(event.target.value)} />
    </Row>
  );
}

function EasingRow({
  label,
  value,
  onChange,
}: {
  label: string;
  value: SubtitleAnimationEasing;
  onChange: (value: SubtitleAnimationEasing) => void;
}) {
  const t = useT();
  const options: { value: SubtitleAnimationEasing; label: string }[] = [
    { value: "ease-out", label: t("subtitles.style.easing.easeOut") },
    { value: "ease-in-out", label: t("subtitles.style.easing.easeInOut") },
    { value: "linear", label: t("subtitles.style.easing.linear") },
    { value: "ease-in", label: t("subtitles.style.easing.easeIn") },
  ];
  return (
    <Row label={label}>
      <Select className={ROW_CONTROL_W} aria-label={label} value={value} onChange={(event) => onChange(event.target.value as SubtitleAnimationEasing)}>
        {options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </Select>
    </Row>
  );
}

export function SubtitleStylePanel() {
  const t = useT();
  const prefs = useSubtitleStore((s) => s.prefs);
  const patch = useSubtitleStore((s) => s.patch);
  const systemFonts = useSystemFonts();
  const fontOptions = systemFonts.includes(prefs.fontFamily)
    ? systemFonts
    : [prefs.fontFamily, ...systemFonts];
  const outputToObs = prefs.outputMode === "obs" || prefs.outputMode === "spout2";
  const [obsPositionNoticeOpen, setObsPositionNoticeOpen] = useState(false);
  const obsPositionHint = t("subtitles.style.obsPositionHint");
  const anchorOptions: { value: SubtitleAnchor; label: string }[] = [
    { value: "bottom", label: t("subtitles.style.anchor.bottom") },
    { value: "center", label: t("subtitles.style.anchor.center") },
    { value: "top", label: t("subtitles.style.anchor.top") },
  ];

  // 输出到 OBS 时位置控件被禁用；盖一层按钮，点击时说明去 OBS 里调整。
  const obsPositionGuard = outputToObs && (
    <button type="button" className="absolute inset-0 cursor-not-allowed" title={obsPositionHint} aria-label={obsPositionHint} onClick={() => setObsPositionNoticeOpen(true)} />
  );

  return (
    <>
      <Group title={t("subtitles.style.groupText")}>
        <Row label={t("subtitles.style.fontFamily")}>
          <Select
            className={ROW_CONTROL_W}
            aria-label={t("subtitles.style.fontFamily")}
            searchable
            searchPlaceholder={t("subtitles.style.searchFont")}
            value={prefs.fontFamily}
            onChange={(event) => patch({ fontFamily: event.target.value })}
          >
            {fontOptions.map((font) => (
              <option key={font} value={font}>
                {font}
              </option>
            ))}
          </Select>
        </Row>
        <SliderRow label={t("subtitles.style.fontSize")} min={1.5} max={6} step={0.1} defaultValue={2.6} value={prefs.fontSizePercent} onChange={(fontSizePercent) => patch({ fontSizePercent })} format={(v) => `${v.toFixed(1)}%`} />
        <ColorRow label={t("subtitles.style.textColor")} value={prefs.textColor} onChange={(textColor) => patch({ textColor })} />
      </Group>

      <Group title={t("subtitles.style.groupBox")}>
        <SliderRow label={t("subtitles.style.width")} min={20} max={70} step={1} defaultValue={46} value={prefs.widthPercent} onChange={(widthPercent) => patch({ widthPercent })} format={(v) => `${v}%`} />
        {prefs.mode === "scroll" && (
          <SliderRow
            label={t("subtitles.style.lineCount")}
            min={1}
            max={4}
            step={1}
            defaultValue={2}
            value={prefs.lineCount}
            onChange={(lineCount) => patch({ lineCount })}
            format={(v) => (v === 1 ? t("subtitles.style.linesCountOne", { count: v }) : t("subtitles.style.linesCount", { count: v }))}
          />
        )}
        <ColorRow label={t("subtitles.style.backgroundColor")} value={prefs.backgroundColor} onChange={(backgroundColor) => patch({ backgroundColor })} />
        <SliderRow label={t("subtitles.style.backgroundOpacity")} min={0} max={100} step={1} defaultValue={72} value={prefs.backgroundOpacity} onChange={(backgroundOpacity) => patch({ backgroundOpacity })} format={(v) => `${v}%`} />
        <SliderRow label={t("subtitles.style.rounded")} min={0} max={36} step={1} defaultValue={18} value={prefs.rounded} onChange={(rounded) => patch({ rounded })} format={(v) => `${v}px`} />
      </Group>

      <Group title={t("subtitles.style.groupPosition")}>
        <Row label={t("subtitles.style.position")} message={outputToObs && t("subtitles.style.obsPositionMessage")}>
          <div className="relative">
            <Select
              className={ROW_CONTROL_W}
              aria-label={t("subtitles.style.position")}
              value={prefs.anchor}
              disabled={outputToObs}
              onChange={(event) => patch({ anchor: event.target.value as SubtitleAnchor })}
            >
              {anchorOptions.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </Select>
            {obsPositionGuard}
          </div>
        </Row>
        <div className="relative">
          <SliderRow disabled={outputToObs} label={t("subtitles.style.offsetY")} min={-17} max={20} step={0.5} defaultValue={6} value={prefs.offsetYPercent} onChange={(offsetYPercent) => patch({ offsetYPercent })} format={(v) => `${v.toFixed(1)}%`} />
          {obsPositionGuard}
        </div>
      </Group>

      <Group title={t("subtitles.style.groupAnimation")} description={t("subtitles.style.animationDescription")}>
        <Row label={t("subtitles.style.motionEnabled")}>
          <Switch checked={prefs.motionEnabled} onChange={(motionEnabled) => patch({ motionEnabled })} label={t("subtitles.style.motionEnabled")} />
        </Row>
        <SliderRow label={t("subtitles.style.motionDuration")} min={60} max={400} step={10} defaultValue={120} value={prefs.motionDurationMs} onChange={(motionDurationMs) => patch({ motionDurationMs })} format={(v) => `${v}ms`} />
        <EasingRow label={t("subtitles.style.motionEasing")} value={prefs.motionEasing} onChange={(motionEasing) => patch({ motionEasing })} />
        <Row label={t("subtitles.style.fadeEnabled")}>
          <Switch checked={prefs.fadeEnabled} onChange={(fadeEnabled) => patch({ fadeEnabled })} label={t("subtitles.style.fadeEnabled")} />
        </Row>
        <SliderRow label={t("subtitles.style.fadeDuration")} min={60} max={500} step={10} defaultValue={180} value={prefs.fadeDurationMs} onChange={(fadeDurationMs) => patch({ fadeDurationMs })} format={(v) => `${v}ms`} />
        <EasingRow label={t("subtitles.style.fadeEasing")} value={prefs.fadeEasing} onChange={(fadeEasing) => patch({ fadeEasing })} />
      </Group>

      <Modal
        open={obsPositionNoticeOpen}
        onClose={() => setObsPositionNoticeOpen(false)}
        title={t("subtitles.style.obsPositionModalTitle")}
        showCloseButton={false}
        className="max-w-md"
        footer={
          <Button size="sm" variant="primary" autoFocus onClick={() => setObsPositionNoticeOpen(false)}>{t("subtitles.style.close")}</Button>
        }
      >
        <p className="text-sm leading-6 text-[var(--color-fg-muted)]">
          {t("subtitles.style.obsPositionModalBody")}
        </p>
      </Modal>
    </>
  );
}
