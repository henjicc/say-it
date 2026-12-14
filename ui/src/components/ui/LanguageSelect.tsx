import { Select } from "@/components/ui/Input";
import { tFor, useI18n, type LocalePreference } from "@/i18n";

export interface LanguageSelectProps {
  size?: "sm" | "md";
  className?: string;
}

/**
 * 界面语言下拉选择器。
 *
 * 「跟随系统」选项文案始终按用户操作系统语言显示（简体系统显示「跟随系统」、繁体系统显示
 * 「跟隨系統」、非中文系统显示「Follow System」），避免误切到陌生语言后找不到切回系统的入口；
 * 各具体语言使用自身母语名称展示。
 */
export function LanguageSelect({ size = "md", className }: LanguageSelectProps) {
  const { preference, systemLocale, setPreference, t } = useI18n();
  const systemLabel = tFor(systemLocale, "common.language.system");

  return (
    <Select
      size={size}
      className={className}
      aria-label={t("common.language")}
      value={preference}
      onChange={(e) => setPreference(e.target.value as LocalePreference)}
    >
      <option value="system">{systemLabel}</option>
      <option value="zh-Hans">{t("common.language.zhHans")}</option>
      <option value="zh-Hant">{t("common.language.zhHant")}</option>
      <option value="en">{t("common.language.en")}</option>
    </Select>
  );
}
