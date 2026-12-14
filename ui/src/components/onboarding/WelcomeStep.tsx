import { AppMark } from "@/components/shell/AppMark";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { useI18n, type LocalePreference } from "@/i18n";

/**
 * 第 1 步 · 欢迎与软件介绍：
 * 独立承载品牌视觉与三大核心能力，在舞台中光学居中展示，不与权限配置项混排。
 */
export function WelcomeStep() {
  const { preference, setPreference, t } = useI18n();

  const languageTabs: TabItem<LocalePreference>[] = [
    { key: "system", label: t("common.language.system") },
    { key: "zh", label: t("common.language.zh") },
    { key: "en", label: t("common.language.en") },
  ];

  const productHighlights = [
    {
      id: "exclusive-model",
      index: "01",
      title: t("onboarding.welcome.highlight1.title"),
      desc: (
        <>
          {t("onboarding.welcome.highlight1.descBefore")}
          <span className="whitespace-nowrap">SayIt-Polish</span>
          {t("onboarding.welcome.highlight1.descAfter")}
        </>
      ),
    },
    {
      id: "all-in-one",
      index: "02",
      title: t("onboarding.welcome.highlight2.title"),
      desc: t("onboarding.welcome.highlight2.desc"),
    },
    {
      id: "flexible-combo",
      index: "03",
      title: t("onboarding.welcome.highlight3.title"),
      desc: t("onboarding.welcome.highlight3.desc"),
    },
  ] as const;

  return (
    <div className="flex min-h-full flex-col pb-6" aria-label={t("onboarding.welcome.ariaLabel")}>
      <div className="flex flex-none items-center justify-end pb-2">
        <Tabs<LocalePreference>
          variant="view"
          ariaLabel={t("common.language")}
          tabs={languageTabs}
          active={preference}
          onChange={setPreference}
        />
      </div>

      <div className="my-auto space-y-9">
        <div className="flex flex-col items-center space-y-2.5 text-center">
          <div className="mb-1">
            <AppMark size="lg" />
          </div>
          <h1 className="text-[26px] leading-tight font-semibold tracking-tight text-[var(--color-fg)]">
            {t("onboarding.welcome.title")}
          </h1>
          <p className="max-w-[460px] text-[14px] leading-[1.6] text-[var(--color-fg-muted)]">
            {t("onboarding.welcome.subtitle")}
          </p>
        </div>

        {/* 去卡片化开放三栏：等宽序号 + 标题，零边框、零彩色图标干扰 */}
        <div
          aria-label={t("onboarding.welcome.highlightsLabel")}
          className="grid grid-cols-1 gap-x-8 gap-y-5 border-t border-[var(--color-line)] px-2 pt-8 md:grid-cols-3"
        >
          {productHighlights.map((item) => (
            <div key={item.id} className="space-y-1.5">
              <div className="flex items-center gap-2">
                <span className="font-mono text-[11px] text-[var(--color-fg-faint)]" aria-hidden>
                  {item.index}
                </span>
                <span className="text-[14.5px] font-semibold text-[var(--color-fg)]">{item.title}</span>
              </div>
              <p className="text-[13px] leading-[1.6] text-[var(--color-fg-muted)]">{item.desc}</p>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
