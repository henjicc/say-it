import { AppMark } from "@/components/shell/AppMark";

const PRODUCT_HIGHLIGHTS = [
  {
    id: "exclusive-model",
    index: "01",
    title: "独家本地模型",
    desc: (
      <>
        基于 Qwen 专项训练的 <span className="whitespace-nowrap">SayIt-Polish</span>，实现完全免费离线的语音识别润色优化
      </>
    ),
  },
  {
    id: "all-in-one",
    index: "02",
    title: "功能一站配齐",
    desc: "听写输入、实时字幕、录音转写、翻译、选区改写与智能助手全覆盖",
  },
  {
    id: "flexible-combo",
    index: "03",
    title: "本地云端自由组合",
    desc: "离线引擎与主流云端服务随意混搭，不绑死单一厂商",
  },
] as const;

/**
 * 第 1 步 · 欢迎与软件介绍：
 * 独立承载品牌视觉与三大核心能力，在舞台中光学居中展示，不与权限配置项混排。
 */
export function WelcomeStep() {
  return (
    <div className="flex min-h-full flex-col justify-center pb-6" aria-label="欢迎使用说吧">
      <div className="space-y-9">
        <div className="flex flex-col items-center space-y-2.5 text-center">
          <div className="mb-1">
            <AppMark size="lg" />
          </div>
          <h1 className="text-[26px] leading-tight font-semibold tracking-tight text-[var(--color-fg)]">
            你好，欢迎使用说吧！
          </h1>
          <p className="max-w-[460px] text-[14px] leading-[1.6] text-[var(--color-fg-muted)]">
            沉稳、精准的桌面语音工作台，让说话成为最自然的输入方式
          </p>
        </div>

        {/* 去卡片化开放三栏：等宽序号 + 标题，零边框、零彩色图标干扰 */}
        <div
          aria-label="核心特性"
          className="grid grid-cols-1 gap-x-8 gap-y-5 border-t border-[var(--color-line)] px-2 pt-8 md:grid-cols-3"
        >
          {PRODUCT_HIGHLIGHTS.map((item) => (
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
