import { useEffect, useMemo } from "react";
import { useT } from "@/i18n";
import { RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, ROW_CONTROL_W, Reveal, Row } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
import { Pill } from "@/components/ui/Pill";
import { Switch } from "@/components/ui/Switch";
import { cn } from "@/lib/cn";
import { CMD, cmd, type ImeSettings, type ImeStatus } from "@/lib/tauri";
import {
  DEFAULT_IME_SETTINGS,
  formatImeBytes,
  formatImeError,
  isImeBusyPhase,
  retainImeEventSubscription,
  useImeStore,
} from "@/store/useImeStore";
import { notify, notifyError } from "@/store/useToastStore";

const MSIME_REPO = "https://github.com/metasequoiaime/msime";

interface PinyinSchemeOption {
  value: string;
  labelKey:
    | "dictation.ime.scheme.full"
    | "dictation.ime.scheme.flypy"
    | "dictation.ime.scheme.zrm"
    | "dictation.ime.scheme.mspy"
    | "dictation.ime.scheme.sogou"
    | "dictation.ime.scheme.abc"
    | "dictation.ime.scheme.ziguang"
    | "dictation.ime.scheme.jiajia";
  schemaId: string;
  shuangpinScheme: string | null;
}

const RANKING_MODES = [
  { value: "basic", label: "dictation.ime.ranking.basic" },
  { value: "msime", label: "dictation.ime.ranking.msime" },
  { value: "sayit", label: "dictation.ime.ranking.sayit" },
  { value: "hybrid", label: "dictation.ime.ranking.hybrid" },
] as const;

const PINYIN_SCHEMES: readonly PinyinSchemeOption[] = [
  { value: "full", labelKey: "dictation.ime.scheme.full", schemaId: "rime_ice", shuangpinScheme: null },
  { value: "double_pinyin_flypy", labelKey: "dictation.ime.scheme.flypy", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_flypy" },
  { value: "double_pinyin", labelKey: "dictation.ime.scheme.zrm", schemaId: "rime_ice", shuangpinScheme: "double_pinyin" },
  { value: "double_pinyin_mspy", labelKey: "dictation.ime.scheme.mspy", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_mspy" },
  { value: "double_pinyin_sogou", labelKey: "dictation.ime.scheme.sogou", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_sogou" },
  { value: "double_pinyin_abc", labelKey: "dictation.ime.scheme.abc", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_abc" },
  { value: "double_pinyin_ziguang", labelKey: "dictation.ime.scheme.ziguang", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_ziguang" },
  { value: "double_pinyin_jiajia", labelKey: "dictation.ime.scheme.jiajia", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_jiajia" },
];

const PAGE_SIZE_OPTIONS = [3, 4, 5, 6, 7, 8, 9] as const;

function resolveSchemeKey(settings: ImeSettings): string {
  const sp = settings.shuangpinScheme?.trim().toLowerCase() ?? "";
  if (!sp) return "full";
  if (sp === "flypy" || sp === "xiaohe" || sp === "double_pinyin_flypy") return "double_pinyin_flypy";
  if (sp === "zrm" || sp === "natural" || sp === "ziranma" || sp === "double_pinyin") return "double_pinyin";
  if (sp === "mspy" || sp === "microsoft" || sp === "double_pinyin_mspy") return "double_pinyin_mspy";
  if (sp === "sogou" || sp === "double_pinyin_sogou") return "double_pinyin_sogou";
  if (sp === "abc" || sp === "double_pinyin_abc") return "double_pinyin_abc";
  if (sp === "ziguang" || sp === "double_pinyin_ziguang") return "double_pinyin_ziguang";
  if (sp === "jiajia" || sp === "double_pinyin_jiajia") return "double_pinyin_jiajia";
  return "full";
}

/**
 * 说吧输入法设置面板（默认关闭，开启后平滑展开二级配置）。
 * 仅在专业模式（语音输入 → 输入法 · Beta）中提供。
 */
export function ImeSettingsPanel() {
  const t = useT();
  const status = useImeStore((s) => s.status);
  const busyAction = useImeStore((s) => s.busyAction);
  const actionError = useImeStore((s) => s.actionError);
  const refresh = useImeStore((s) => s.refresh);
  const enable = useImeStore((s) => s.enable);
  const disable = useImeStore((s) => s.disable);
  const updateSettings = useImeStore((s) => s.updateSettings);

  useEffect(() => {
    const release = retainImeEventSubscription();
    void refresh();
    return release;
  }, [refresh]);

  const badge = useMemo((): { text: string; tone: "neutral" | "ok" | "warn" | "err" } => {
    if (!status) return { text: t("dictation.ime.badge.loading"), tone: "neutral" };
    if (!status.supported || status.phase === "unsupported") return { text: t("dictation.ime.badge.unsupported"), tone: "neutral" };
    switch (status.phase) {
      case "ready":
        return { text: t("dictation.ime.badge.ready"), tone: "ok" };
      case "downloading":
        return { text: t("dictation.ime.badge.downloading"), tone: "warn" };
      case "registering":
        return { text: t("dictation.ime.badge.registering"), tone: "warn" };
      case "deploying":
        return { text: t("dictation.ime.badge.deploying"), tone: "warn" };
      case "unregistering":
        return { text: t("dictation.ime.badge.unregistering"), tone: "warn" };
      case "unregistered":
        return { text: t("dictation.ime.badge.unregistered"), tone: "warn" };
      case "error":
        return { text: t("dictation.ime.badge.error"), tone: "err" };
      default:
        return { text: t("dictation.ime.badge.disabled"), tone: "neutral" };
    }
  }, [status, t]);

  const progressText = useMemo((): string | null => {
    if (!status) return null;
    if (status.phase === "downloading") {
      const p = status.downloadProgress;
      if (p && p.totalBytes > 0) {
        const pct = Math.min(100, Math.round((p.downloadedBytes / p.totalBytes) * 100));
        return t("dictation.ime.progress.downloadingFile", {
          filename: p.filename,
          downloaded: formatImeBytes(p.downloadedBytes),
          total: formatImeBytes(p.totalBytes),
          pct,
        });
      }
      return t("dictation.ime.progress.downloading");
    }
    if (status.phase === "registering") {
      return t("dictation.ime.progress.registering");
    }
    if (status.phase === "deploying") {
      return t("dictation.ime.progress.deploying");
    }
    if (status.phase === "unregistering") {
      return t("dictation.ime.progress.unregistering");
    }
    return null;
  }, [status, t]);

  const supported = status ? status.supported && status.phase !== "unsupported" : true;
  const settings = status?.settings ?? DEFAULT_IME_SETTINGS;
  const enabled = Boolean(status?.enabled);
  const busy = busyAction !== null || isImeBusyPhase(status?.phase);
  const downloadPercent = status?.phase === "downloading" && status.downloadProgress && status.downloadProgress.totalBytes > 0
    ? Math.min(100, Math.round((status.downloadProgress.downloadedBytes / status.downloadProgress.totalBytes) * 100))
    : null;
  const errorText = actionError || formatImeError(status?.lastError, enabled ? "disable" : "enable");

  const masterMessage = progressText ? (
    <div className="space-y-1.5" role="status" aria-live="polite">
      <span>{progressText}</span>
      {status?.phase === "downloading" && (
        <div className="h-1.5 w-full max-w-[320px] overflow-hidden rounded-full bg-[var(--color-surface-strong)]">
          <div
            className="h-full rounded-full bg-[var(--color-accent)] transition-[width] duration-150"
            style={{ width: `${downloadPercent ?? 12}%` }}
          />
        </div>
      )}
    </div>
  ) : errorText ? (
    <span role="alert" className="text-[var(--color-err)]">
      {errorText}
    </span>
  ) : enabled && status?.phase === "ready" ? (
    <span role="status">
      {status.activeSessions > 0
        ? t("dictation.ime.statusReadySessions", { count: status.activeSessions })
        : t("dictation.ime.statusReady")}
    </span>
  ) : undefined;

  const handleToggle = async (next: boolean) => {
    if (next) {
      const ok = await enable();
      if (ok) notify(t("dictation.ime.toastEnabled"));
    } else {
      const ok = await disable(true);
      if (ok) notify(t("dictation.ime.toastDisabled"));
    }
  };

  const handleSchemeChange = (key: string) => {
    const option = PINYIN_SCHEMES.find((item) => item.value === key) ?? PINYIN_SCHEMES[0];
    void updateSettings({
      schemaId: option.schemaId,
      shuangpinScheme: option.shuangpinScheme,
    });
  };

  const handleSettingChange = (patch: Partial<ImeSettings>) => {
    void updateSettings(patch);
  };

  const showDetails = supported && enabled;
  const schemeKey = resolveSchemeKey(settings);
  const neural = settings.rankingMode === "msime" || settings.rankingMode === "hybrid";
  const semantic = settings.rankingMode === "sayit" || settings.rankingMode === "hybrid";
  const rankingStatus = [];
  if (neural && status?.phase === "ready") {
    if (status.neuralModel) {
      rankingStatus.push(t("dictation.ime.neuralReady", { model: status.neuralModel.replace("x", "×") }));
    } else if (status.neuralError) {
      rankingStatus.push(t("dictation.ime.neuralError", { error: status.neuralError }));
    } else {
      rankingStatus.push(t("dictation.ime.neuralLoading"));
    }
  }
  if (semantic) {
    rankingStatus.push(
      status?.dedicatedModel
        ? t("dictation.ime.aiRerankDedicated", { model: status.dedicatedModel })
        : t("dictation.ime.aiRerankGpuHint"),
    );
  }

  return (
    <div className="flex flex-col gap-6">
      <Group
        title={t("dictation.ime.groupTitle")}
        right={
          <Pill
            className={cn(
              "px-2 py-0.5 text-[11px]",
              badge.tone === "ok" && "border-transparent bg-[color-mix(in_srgb,var(--color-ok)_14%,transparent)] text-[var(--color-ok)]",
              badge.tone === "warn" && "border-transparent bg-[color-mix(in_srgb,var(--color-warn)_16%,transparent)] text-[var(--color-warn)]",
              badge.tone === "err" && "border-transparent bg-[color-mix(in_srgb,var(--color-err)_14%,transparent)] text-[var(--color-err)]",
            )}
          >
            {badge.text}
          </Pill>
        }
      >
        {!supported ? (
          <Row
            label={t("dictation.ime.enableLabel")}
            disabled
            message={t("dictation.ime.unsupportedMessage")}
          >
            <Switch checked={false} disabled label={t("dictation.ime.enableLabel")} onChange={() => undefined} />
          </Row>
        ) : (
          <Row
            label={t("dictation.ime.enableLabel")}
            hint={t("dictation.ime.enableHint")}
            message={masterMessage}
          >
            {status?.phase === "unregistered" && (
              <Button size="sm" variant="text" disabled={busy} onClick={() => void handleToggle(true)}>
                {t("dictation.ime.reregister")}
              </Button>
            )}
            <Switch
              checked={enabled}
              disabled={busy || !status}
              label={t("dictation.ime.enableLabel")}
              onChange={(value) => void handleToggle(value)}
            />
          </Row>
        )}
      </Group>

      <Reveal open={showDetails}>
        <div className="flex flex-col gap-6">
          <Group title={t("dictation.ime.groupScheme")}>
            <Row
              label={t("dictation.ime.pinyinScheme")}
              controlId="ime-pinyin-scheme"
              hint={t("dictation.ime.pinyinSchemeHint")}
            >
              <Select
                id="ime-pinyin-scheme"
                aria-label={t("dictation.ime.pinyinScheme")}
                className={ROW_CONTROL_W}
                disabled={busy}
                value={schemeKey}
                onChange={(event) => handleSchemeChange(event.target.value)}
              >
                {PINYIN_SCHEMES.map((option) => (
                  <option key={option.value} value={option.value}>
                    {t(option.labelKey)}
                  </option>
                ))}
              </Select>
            </Row>

            <Row
              label={t("dictation.ime.learningEnabled")}
              hint={t("dictation.ime.learningEnabledHint")}
            >
              <Switch
                checked={settings.learningEnabled}
                disabled={busy}
                label={t("dictation.ime.learningEnabled")}
                onChange={(learningEnabled) => handleSettingChange({ learningEnabled })}
              />
            </Row>

            <Row
              label={t("dictation.ime.autocorrectEnabled")}
              hint={t("dictation.ime.autocorrectEnabledHint")}
            >
              <Switch
                checked={settings.autocorrectEnabled}
                disabled={busy}
                label={t("dictation.ime.autocorrectEnabled")}
                onChange={(autocorrectEnabled) => handleSettingChange({ autocorrectEnabled })}
              />
            </Row>

            <Row
              label={t("dictation.ime.fuzzyPinyin")}
              hint={t("dictation.ime.fuzzyPinyinHint")}
            >
              <Switch
                checked={settings.fuzzyPinyin}
                disabled={busy}
                label={t("dictation.ime.fuzzyPinyin")}
                onChange={(fuzzyPinyin) => handleSettingChange({ fuzzyPinyin })}
              />
            </Row>

            <Row
              label={t("dictation.ime.shiftToggleEn")}
              hint={t("dictation.ime.shiftToggleEnHint")}
            >
              <Switch
                checked={settings.shiftToggleEn}
                disabled={busy}
                label={t("dictation.ime.shiftToggleEn")}
                onChange={(shiftToggleEn) => handleSettingChange({ shiftToggleEn })}
              />
            </Row>

            <Row
              label={t("dictation.ime.pageSize")}
              controlId="ime-page-size"
              hint={t("dictation.ime.pageSizeHint")}
            >
              <Select
                id="ime-page-size"
                aria-label={t("dictation.ime.pageSize")}
                className={ROW_CONTROL_W}
                disabled={busy}
                value={String(settings.pageSize)}
                onChange={(event) => {
                  const parsed = Number.parseInt(event.target.value, 10);
                  if (Number.isFinite(parsed)) handleSettingChange({ pageSize: parsed });
                }}
              >
                {PAGE_SIZE_OPTIONS.map((count) => (
                  <option key={count} value={String(count)}>
                    {t("dictation.ime.pageSizeOption", { count })}
                  </option>
                ))}
              </Select>
            </Row>
          </Group>

          <Group title={t("dictation.ime.groupEnhance")}>
            <Row
              label={t("dictation.ime.screenHotwords")}
              hint={t("dictation.ime.screenHotwordsHint")}
            >
              <Switch
                checked={settings.screenHotwordsEnabled}
                disabled={busy}
                label={t("dictation.ime.screenHotwords")}
                onChange={(screenHotwordsEnabled) => handleSettingChange({ screenHotwordsEnabled })}
              />
            </Row>

            <Row
              label={t("dictation.ime.ranking")}
              controlId="ime-ranking"
              hint={t("dictation.ime.rankingHint")}
              message={rankingStatus.join(" ") || undefined}
            >
              <Select
                id="ime-ranking"
                aria-label={t("dictation.ime.ranking")}
                className={ROW_CONTROL_W}
                disabled={busy}
                value={settings.rankingMode}
                onChange={(event) => {
                  const mode = RANKING_MODES.find((item) => item.value === event.target.value);
                  if (mode) handleSettingChange({ rankingMode: mode.value });
                }}
              >
                {RANKING_MODES.map((mode) => (
                  <option key={mode.value} value={mode.value}>
                    {t(mode.label)}
                  </option>
                ))}
              </Select>
            </Row>

            <Row
              label={t("dictation.ime.aiCorrection")}
              hint={t("dictation.ime.aiCorrectionHint")}
            >
              <Switch
                checked={settings.aiCorrectionEnabled}
                disabled={busy}
                label={t("dictation.ime.aiCorrection")}
                onChange={(aiCorrectionEnabled) => handleSettingChange({ aiCorrectionEnabled })}
              />
            </Row>
          </Group>

          <Group title={t("dictation.ime.groupMaintenance")}>
            <Row
              label={t("dictation.ime.redeployLabel")}
              hint={t("dictation.ime.redeployHint")}
              message={t("dictation.ime.betaNotice")}
            >
              <Button
                size="sm"
                variant="text"
                disabled={busy}
                onClick={() => void handleToggle(true)}
              >
                <RefreshCw className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                <span>{t("dictation.ime.redeployButton")}</span>
              </Button>
            </Row>
          </Group>
        </div>
      </Reveal>

      {supported && (
        <p className="text-xs text-[var(--color-fg-muted)]">
          {t("dictation.ime.engineCredit")}{" "}
          <a
            href={MSIME_REPO}
            className="text-[var(--color-accent-text)] underline-offset-4 hover:underline"
            onClick={(event) => {
              event.preventDefault();
              void cmd(CMD.openExternalLink, { url: MSIME_REPO }).catch(notifyError);
            }}
          >
            {t("dictation.ime.engineProject")}
          </a>
        </p>
      )}
    </div>
  );
}
