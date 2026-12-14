import { useEffect, useState } from "react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { ColorInput } from "@/components/ui/ColorInput";
import { Group, Row, SliderRow, SubRows } from "@/components/ui/Group";
import { RangeInput } from "@/components/ui/RangeInput";
import { Switch } from "@/components/ui/Switch";
import { Tabs } from "@/components/ui/Tabs";
import { cn } from "@/lib/cn";
import { useI18n, useT, type LocalePreference } from "@/i18n";
import {
  backgroundSupportsText,
  resolveThemeTone,
  themeBackground,
  useThemeStore,
  type TonePreference,
} from "@/store/useThemeStore";
import { useFloatingOrbStore } from "@/store/useFloatingOrbStore";
import { useUiStore } from "@/store/useUiStore";
import {
  DEFAULT_FLOATING_ORB_APPEARANCE,
  FLOATING_ORB_GLASS_BORDER_RANGE,
  FLOATING_ORB_GLASS_TINT_RANGE,
} from "@/floating-orb/interaction";

function isHexColor(value: string) {
  return /^#?[0-9a-fA-F]{3}$/.test(value.trim()) || /^#?[0-9a-fA-F]{6}$/.test(value.trim());
}

function ThemeColorRow({
  value,
  onChange,
  label,
  description,
  validate,
}: {
  value: string;
  onChange: (value: string) => void;
  label: string;
  description: string;
  /** 颜色格式正确但不能用时返回原因，此时不保存。 */
  validate?: (value: string) => string | undefined;
}) {
  const t = useT();
  const [draft, setDraft] = useState(value);
  const invalid = draft.trim() !== "" && !isHexColor(draft);
  // 只校验新输入：已保存的值即使不满足也在生效，不在打开设置时就报错。
  const problem = isHexColor(draft) && draft !== value ? validate?.(draft) : undefined;

  useEffect(() => {
    setDraft(value);
  }, [value]);

  const commit = (next: string) => {
    if (!isHexColor(next)) setDraft(value);
    else if (!validate?.(next)) onChange(next);
  };

  return (
    <Row
      label={label}
      hint={description}
      message={(invalid || problem) && (
        <span role="alert" className="text-[var(--color-err)]">
          {invalid ? t("settings.appearance.hexInvalid") : problem}
        </span>
      )}
    >
      <Input
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={() => commit(draft)}
        onKeyDown={(event) => {
          if (event.key === "Enter") commit(draft);
        }}
        size="sm"
        aria-label={t("settings.appearance.colorCodeAria", { label })}
        className={cn("w-32 font-mono", (invalid || problem) && "border-[var(--color-err)]")}
        spellCheck={false}
      />
      <ColorInput
        value={value}
        onChange={(next) => {
          setDraft(next);
          commit(next);
        }}
        label={label}
        className="h-[var(--control-h-sm)] w-[var(--control-h-sm)]"
      />
    </Row>
  );
}

export function SettingsAppearancePanel() {
  const { t, preference, setPreference } = useI18n();
  const layoutMode = useUiStore((s) => s.layoutMode);
  const switchLayoutMode = useUiStore((s) => s.switchLayoutMode);
  const theme = useThemeStore((s) => s.theme);
  const systemTone = useThemeStore((s) => s.systemTone);
  const patch = useThemeStore((s) => s.patch);
  const reset = useThemeStore((s) => s.reset);
  const resolvedTone = resolveThemeTone(theme.tone, systemTone);
  const effectiveBackground = themeBackground(theme, systemTone);
  const floatingOrb = useFloatingOrbStore((s) => s.settings);
  const floatingOrbError = useFloatingOrbStore((s) => s.error);
  const updateFloatingOrbAppearance = useFloatingOrbStore((s) => s.updateAppearance);
  const glassOff = !floatingOrb.glassEnabled;

  return (
    <InspectorBody>
      <Group title={t("settings.appearance.groupTitle")} right={<Button size="sm" variant="text" onClick={reset}>{t("settings.appearance.restoreDefault")}</Button>}>
        <Row label={t("settings.appearance.layoutMode")} hint={t("settings.appearance.layoutModeHint")}>
          <Tabs<"simple" | "pro">
            variant="view"
            ariaLabel={t("settings.appearance.layoutMode")}
            tabs={[
              { key: "simple", label: t("settings.appearance.layoutSimple") },
              { key: "pro", label: t("settings.appearance.layoutPro") },
            ]}
            active={layoutMode}
            onChange={(mode) => switchLayoutMode(mode)}
          />
        </Row>
        <Row label={t("common.language")} hint={t("common.language.hint")}>
          <Tabs<LocalePreference>
            variant="view"
            ariaLabel={t("common.language")}
            tabs={[
              { key: "system", label: t("common.language.system") },
              { key: "zh", label: t("common.language.zh") },
              { key: "en", label: t("common.language.en") },
            ]}
            active={preference}
            onChange={(next) => setPreference(next)}
          />
        </Row>
        <Row label={t("settings.appearance.tone")} hint={t("settings.appearance.toneHint")}>
          <Tabs<TonePreference>
            variant="view"
            ariaLabel={t("settings.appearance.tone")}
            tabs={[
              { key: "system", label: t("settings.appearance.toneSystem") },
              { key: "light", label: t("settings.appearance.toneLight") },
              { key: "dark", label: t("settings.appearance.toneDark") },
            ]}
            active={theme.tone}
            onChange={(tone) => patch({ tone })}
          />
        </Row>
        <ThemeColorRow
          value={theme.accent}
          onChange={(value) => patch({ accent: value })}
          label={t("settings.appearance.accent")}
          description={t("settings.appearance.accentDesc")}
        />
        <Row label={t("settings.appearance.background")} hint={t("settings.appearance.backgroundHint")}>
          <Tabs
            variant="view"
            ariaLabel={t("settings.appearance.background")}
            tabs={[
              { key: "followAccent", label: t("settings.appearance.bgSoft") },
              { key: "custom", label: t("settings.appearance.bgCustom") },
            ]}
            active={theme.backgroundMode}
            onChange={(mode) => patch({ backgroundMode: mode as "followAccent" | "custom" })}
          />
        </Row>
        {theme.backgroundMode === "custom" && (
          <ThemeColorRow
            value={effectiveBackground}
            onChange={(value) => patch({ background: value })}
            label={t("settings.appearance.bgBase")}
            description={t("settings.appearance.bgBaseDesc")}
            validate={(value) => backgroundSupportsText(value, resolvedTone)
              ? undefined
              : resolvedTone === "light"
                ? t("settings.appearance.bgTooDarkForLight")
                : t("settings.appearance.bgTooLightForDark")}
          />
        )}
        <div className="flex flex-wrap items-center gap-3 py-3" aria-label={t("settings.appearance.previewAria")}>
          <Button size="sm" variant="primary">{t("settings.appearance.previewPrimary")}</Button>
          <Button size="sm">{t("settings.appearance.previewSecondary")}</Button>
          <div className="h-1.5 w-24 rounded-full bg-[var(--color-surface-strong)]">
            <div className="h-full w-2/3 rounded-full bg-[var(--color-accent)]" />
          </div>
          <div className="rounded-[var(--radius-sm)] bg-[var(--color-accent-control)] px-2.5 py-1 text-xs text-[var(--color-accent-control-contrast)]">
            {t("settings.appearance.previewSelected")}
          </div>
        </div>
      </Group>

      <Group title={t("settings.appearance.glassGroup")}>
        <Row
          label={t("settings.appearance.globalGlass")}
          message={floatingOrbError && (
            <span role="alert" className="text-[var(--color-err)]">
              {t("settings.appearance.orbAppearanceError", { error: floatingOrbError })}
            </span>
          )}
        >
          <Switch
            checked={floatingOrb.glassEnabled}
            onChange={(glassEnabled) => void updateFloatingOrbAppearance({ glassEnabled }).catch(() => undefined)}
            label={t("settings.appearance.globalGlassSwitch")}
          />
        </Row>
        {!glassOff && (
          <SubRows>
            <Row label={t("settings.appearance.glassMaterial")}>
              <span className="text-[13px] text-[var(--color-fg-muted)]">{t("settings.appearance.glassMaterialValue")}</span>
            </Row>
            <SliderRow
              label={t("settings.appearance.glassTint")}
              value={floatingOrb.glassTint}
              min={FLOATING_ORB_GLASS_TINT_RANGE.min}
              max={FLOATING_ORB_GLASS_TINT_RANGE.max}
              step={1}
              defaultValue={DEFAULT_FLOATING_ORB_APPEARANCE.glassTint}
              format={(v) => `${v}%`}
              onChange={(glassTint) => void updateFloatingOrbAppearance({ glassTint }).catch(() => undefined)}
            />
            <SliderRow
              label={t("settings.appearance.glassBorder")}
              value={floatingOrb.glassBorder}
              min={FLOATING_ORB_GLASS_BORDER_RANGE.min}
              max={FLOATING_ORB_GLASS_BORDER_RANGE.max}
              step={1}
              defaultValue={DEFAULT_FLOATING_ORB_APPEARANCE.glassBorder}
              format={(v) => `${v}%`}
              onChange={(glassBorder) => void updateFloatingOrbAppearance({ glassBorder }).catch(() => undefined)}
            />
          </SubRows>
        )}
      </Group>
    </InspectorBody>
  );
}
