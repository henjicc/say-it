import { ShieldCheck } from "lucide-react";
import { Textarea } from "@/components/ui/Input";
import { Reveal } from "@/components/ui/Group";
import { Switch } from "@/components/ui/Switch";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { MAX_CONTEXT_CHARS } from "@/store/useCustomizationStore";
import type { PolishLevel } from "@/store/useDictPrefs";

const POLISH_LEVEL_OPTIONS: TabItem<PolishLevel>[] = [
  { key: "light", label: "轻" },
  { key: "medium", label: "中" },
  { key: "high", label: "高" },
];

const BACKGROUND_PRESETS = [
  {
    label: "软件开发",
    text: "我从事软件开发，平时常聊代码、架构、Git 与主流开发框架，表达希望简洁准确。",
  },
  {
    label: "产品 / 运营",
    text: "我从事产品与运营工作，常聊需求文档、数据分析、排期与用户增长，输出希望条理清晰。",
  },
  {
    label: "内容创作",
    text: "我从事视频与图文内容创作，平时常写口播稿、剪辑笔记与选题策划，保留自然口吻。",
  },
] as const;

/**
 * 第 4 步 · 偏好与隐私设置：
 * - 按前一步所选润色方式自动分流「看屏识词」默认开关与隐私说明；
 * - 提供可自主开关的屏幕基础脱敏、润色程度与选填个人背景。
 */
export function PreferencesStep({
  hasSmartPolish,
  polishIsLocal,
  screenContextEnabled,
  redactionEnabled,
  polishLevel,
  background,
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
  error: string;
  onScreenContextChange: (enabled: boolean) => void;
  onRedactionChange: (enabled: boolean) => void;
  onPolishLevelChange: (level: PolishLevel) => void;
  onBackgroundChange: (value: string) => void;
}) {
  return (
    <div className="space-y-5" aria-label="偏好与隐私设置">
      <div className="space-y-1.5 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">
          偏好与隐私
        </h1>
        <p className="text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          确认屏幕上下文与润色习惯，全部可随时在设置中修改
        </p>
      </div>

      <div className="mx-auto max-w-[600px] space-y-5">
        {hasSmartPolish && (
          <div className="rounded-[var(--radius-lg)] border border-[var(--color-line-strong)] bg-[var(--color-surface)] px-5 py-4 space-y-3">
            <div className="flex items-start justify-between gap-4">
              <div className="min-w-0 space-y-1">
                <div className="flex items-center gap-1.5 text-[14px] font-medium text-[var(--color-fg)]">
                  <ShieldCheck className="h-4 w-4 text-[var(--color-accent-text)]" strokeWidth={1.75} aria-hidden />
                  <span>看屏识词</span>
                  <span className="rounded-[var(--radius-xs)] bg-[var(--accent-soft)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--color-accent-text)]">
                    {polishIsLocal ? "已为你默认开启" : "默认关闭"}
                  </span>
                </div>
                <p className="text-xs leading-relaxed text-[var(--color-fg-muted)]">
                  {polishIsLocal
                    ? "当前润色在本地运行，屏幕提取的文字仅在本机处理、不会上传云端，已默认开启以提升专有名词准确率；若日后改用在线 API 且介意隐私，可随时关闭。"
                    : "开启后可结合当前窗口文字显著提升专有名词与指代准确率。由于当前使用在线润色，屏幕提取文字会发送至所选服务商（本机已自动跳过密码框，并支持下方基础脱敏）。"}
                </p>
              </div>
              <Switch
                id="ob-screen-context"
                label="看屏识词"
                checked={screenContextEnabled}
                onChange={onScreenContextChange}
                className="mt-0.5"
              />
            </div>

            <Reveal open={screenContextEnabled}>
              <div className="flex items-center justify-between gap-4 border-t border-[var(--color-line)] pt-3">
                <div className="min-w-0">
                  <div className="text-[13px] text-[var(--color-fg)]">屏幕隐私脱敏</div>
                  <p className="text-xs text-[var(--color-fg-subtle)]">
                    送出前自动遮蔽常见 API 密钥、手机号、证件号与银行卡号，不介意也可关闭
                  </p>
                </div>
                <Switch
                  id="ob-screen-redact"
                  label="屏幕隐私脱敏"
                  checked={redactionEnabled}
                  onChange={onRedactionChange}
                />
              </div>
            </Reveal>
          </div>
        )}

        <div className="space-y-4 px-1">
          {hasSmartPolish && (
            <div className="flex items-center justify-between gap-4">
              <div>
                <div className="text-[13.5px] font-medium text-[var(--color-fg)]">润色程度</div>
                <p className="text-xs text-[var(--color-fg-subtle)]">
                  轻：去语气词加标点；中：去口头禅与改口；高：重组语序分点
                </p>
              </div>
              <Tabs<PolishLevel>
                variant="view"
                ariaLabel="润色程度"
                tabs={POLISH_LEVEL_OPTIONS}
                active={polishLevel}
                onChange={onPolishLevelChange}
              />
            </div>
          )}

          <div className="space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <label htmlFor="ob-personal-bg" className="text-[13.5px] font-medium text-[var(--color-fg)]">
                个人背景 <span className="font-normal text-xs text-[var(--color-fg-subtle)]">（选填）</span>
              </label>
              <div className="flex flex-wrap items-center gap-1.5">
                {BACKGROUND_PRESETS.map((preset) => (
                  <button
                    key={preset.label}
                    type="button"
                    onClick={() => onBackgroundChange(preset.text)}
                    className="cursor-pointer rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-surface)] px-2 py-0.5 text-[11.5px] text-[var(--color-fg-muted)] transition-colors hover:border-[var(--color-line-strong)] hover:text-[var(--color-fg)]"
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
              placeholder="写一两句你的职业、常用工具或口吻偏好（留空也可直接下一步）"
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
