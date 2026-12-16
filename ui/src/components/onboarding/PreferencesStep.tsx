import { Textarea } from "@/components/ui/Input";
import { Reveal } from "@/components/ui/Group";
import { Switch } from "@/components/ui/Switch";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { PermissionCallout } from "@/features/onboarding/PermissionCallout";
import type { SetupPermissionsState } from "@/features/onboarding/permissions";
import { useT } from "@/i18n";
import { MAX_CONTEXT_CHARS } from "@/store/useCustomizationStore";
import type { PolishLevel } from "@/store/useDictPrefs";

/**
 * 第 4 步 · 偏好与隐私设置：
 * - 按前一步所选润色方式自动分流「看屏识词」默认开关与隐私说明；
 * - 提供可自主开关的屏幕基础脱敏与实时脱敏效果预览、润色程度与选填个人背景。
 */
export function PreferencesStep({
  hasSmartPolish,
  polishIsLocal,
  screenContextEnabled,
  redactionEnabled,
  polishLevel,
  background,
  permissions,
  error,
  onScreenContextChange,
  onRedactionChange,
  onPolishLevelChange,
  onBackgroundChange,
}: {
  hasSmartPolish: boolean;
  polishIsLocal: boolean;
  screenContextEnabled: boolean;
  redactionEnabled: boolean;
  polishLevel: PolishLevel;
  background: string;
  permissions: SetupPermissionsState;
  error: string;
  onScreenContextChange: (enabled: boolean) => void;
  onRedactionChange: (enabled: boolean) => void;
  onPolishLevelChange: (level: PolishLevel) => void;
  onBackgroundChange: (value: string) => void;
}) {
  const t = useT();
  const masked = screenContextEnabled && redactionEnabled;

  const polishLevelOptions: TabItem<PolishLevel>[] = [
    { key: "light", label: t("onboarding.prefs.polishLevel.light") },
    { key: "medium", label: t("onboarding.prefs.polishLevel.medium") },
    { key: "high", label: t("onboarding.prefs.polishLevel.high") },
  ];

  const backgroundPresets = [
    {
      id: "dev",
      label: t("onboarding.prefs.preset.dev.label"),
      text: t("onboarding.prefs.preset.dev.text"),
    },
    {
      id: "product",
      label: t("onboarding.prefs.preset.product.label"),
      text: t("onboarding.prefs.preset.product.text"),
    },
    {
      id: "creator",
      label: t("onboarding.prefs.preset.creator.label"),
      text: t("onboarding.prefs.preset.creator.text"),
    },
  ] as const;

  return (
    <div className="space-y-5" aria-label={t("onboarding.prefs.ariaLabel")}>
      <div className="space-y-1.5 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">
          {t("onboarding.prefs.title")}
        </h1>
        <p className="text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          {t("onboarding.prefs.subtitle")}
        </p>
      </div>

      <div className="mx-auto max-w-[600px] space-y-5">
        {hasSmartPolish && (
          <div className="ob-card space-y-3.5 p-4">
            <div className="flex items-start justify-between gap-4">
              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-2 text-[14px] font-semibold text-[var(--color-fg)]">
                  <span>{t("onboarding.prefs.screenContext.title")}</span>
                  <span className="rounded-[var(--radius-xs)] bg-[var(--color-line)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--color-fg-muted)]">
                    {polishIsLocal
                      ? t("onboarding.prefs.screenContext.defaultOn")
                      : t("onboarding.prefs.screenContext.defaultOff")}
                  </span>
                </div>
                <p className="text-xs leading-relaxed text-[var(--color-fg-muted)]">
                  {polishIsLocal
                    ? t("onboarding.prefs.screenContext.descLocal")
                    : t("onboarding.prefs.screenContext.descOnline")}
                </p>
              </div>
              <Switch
                id="ob-screen-context"
                label={t("onboarding.prefs.screenContext.title")}
                checked={screenContextEnabled}
                onChange={onScreenContextChange}
                className="mt-0.5"
              />
            </div>

            <Reveal open={screenContextEnabled}>
              <div className="space-y-2.5 border-t border-[var(--color-line)] pt-3">
                <div className="flex items-center justify-between gap-4">
                  <div className="min-w-0">
                    <div className="text-[13px] font-medium text-[var(--color-fg)]">
                      {t("onboarding.prefs.redaction.title")}
                    </div>
                    <p className="text-xs text-[var(--color-fg-subtle)]">
                      {t("onboarding.prefs.redaction.desc")}
                    </p>
                  </div>
                  <Switch
                    id="ob-screen-redact"
                    label={t("onboarding.prefs.redaction.title")}
                    checked={redactionEnabled}
                    onChange={onRedactionChange}
                  />
                </div>
                <div className="flex flex-wrap items-center gap-1.5 rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-bg)] px-3 py-2 text-xs">
                  <span className="font-mono text-[10.5px] text-[var(--color-fg-faint)]">
                    {t("onboarding.prefs.redaction.previewLabel")}
                  </span>
                  <span className="text-[var(--color-fg-muted)]">
                    {t("onboarding.prefs.redaction.previewPart1")}
                  </span>
                  <span
                    className="rounded-[var(--radius-xs)] px-1.5 py-0.5 font-mono"
                    style={
                      masked
                        ? {
                            background: "color-mix(in srgb, var(--color-ok) 14%, transparent)",
                            color: "var(--color-ok)",
                          }
                        : {
                            background: "color-mix(in srgb, var(--color-warn) 14%, transparent)",
                            color: "var(--color-warn)",
                          }
                    }
                  >
                    {masked ? t("onboarding.prefs.redaction.maskedKey") : "sk-demo-0000xxxx"}
                  </span>
                  <span className="text-[var(--color-fg-muted)]">
                    {t("onboarding.prefs.redaction.previewPart2")}
                  </span>
                  <span
                    className="rounded-[var(--radius-xs)] px-1.5 py-0.5 font-mono"
                    style={
                      masked
                        ? {
                            background: "color-mix(in srgb, var(--color-ok) 14%, transparent)",
                            color: "var(--color-ok)",
                          }
                        : {
                            background: "color-mix(in srgb, var(--color-warn) 14%, transparent)",
                            color: "var(--color-warn)",
                          }
                    }
                  >
                    {masked
                      ? t("onboarding.prefs.redaction.maskedPhone")
                      : t("onboarding.prefs.redaction.rawPhone")}
                  </span>
                </div>
                {permissions.needed && !permissions.screenRecordingReady && (
                  <PermissionCallout
                    tone="warn"
                    title={t("onboarding.prefs.screenRecording.title")}
                    description={t("onboarding.prefs.screenRecording.desc")}
                    error={permissions.errors.screenRecording}
                    actionLabel={t("onboarding.permission.openSettings")}
                    onAction={() => permissions.openSettings("screenRecording", "screen-recording")}
                  />
                )}
              </div>
            </Reveal>
          </div>
        )}

        <div className="space-y-4 px-1">
          {hasSmartPolish && (
            <div className="flex items-center justify-between gap-4">
              <div>
                <div className="text-[13.5px] font-medium text-[var(--color-fg)]">
                  {t("onboarding.prefs.polishLevel.title")}
                </div>
                <p className="text-xs text-[var(--color-fg-subtle)]">
                  {t("onboarding.prefs.polishLevel.desc")}
                </p>
              </div>
              <Tabs<PolishLevel>
                variant="view"
                ariaLabel={t("onboarding.prefs.polishLevel.title")}
                tabs={polishLevelOptions}
                active={polishLevel}
                onChange={onPolishLevelChange}
              />
            </div>
          )}

          <div className="space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <label htmlFor="ob-personal-bg" className="text-[13.5px] font-medium text-[var(--color-fg)]">
                {t("onboarding.prefs.background.title")}{" "}
                <span className="text-xs font-normal text-[var(--color-fg-faint)]">
                  {t("onboarding.prefs.background.optional")}
                </span>
              </label>
              <div className="flex flex-wrap items-center gap-1.5">
                {backgroundPresets.map((preset) => (
                  <button
                    key={preset.id}
                    type="button"
                    onClick={() => onBackgroundChange(preset.text)}
                    className="cursor-pointer rounded-[5px] border border-[var(--color-line-strong)] bg-[var(--color-surface)] px-2 py-0.5 text-[11px] text-[var(--color-fg-muted)] transition-colors hover:border-[var(--color-line-hover)] hover:text-[var(--color-fg)]"
                  >
                    {preset.label}
                  </button>
                ))}
              </div>
            </div>
            <Textarea
              id="ob-personal-bg"
              rows={2}
              spellCheck={false}
              maxLength={MAX_CONTEXT_CHARS}
              placeholder={t("onboarding.prefs.background.placeholder")}
              value={background}
              onChange={(event) => onBackgroundChange(event.target.value)}
            />
          </div>
        </div>

        {error && (
          <p role="alert" className="text-center text-xs text-[var(--color-err)]">
            {error}
          </p>
        )}
      </div>
    </div>
  );
}
