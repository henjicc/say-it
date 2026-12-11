import type { CSSProperties } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { ChevronDownIcon, DownloadIcon, SendArrowIcon } from "@site/components/Icons";

const CAP_WAVE = [7, 12, 17, 10, 21, 14, 24, 18, 12, 22, 14, 9, 6];
const CAP_FADE = [0.36, 0.5, 0.64, 0.78, 0.9];

function widthEm(text: string): CSSProperties {
  let em = 0;
  for (const ch of text) {
    em += ch.charCodeAt(0) < 128 ? 0.6 : 1.04;
  }
  return { "--w": `${em.toFixed(2)}em` } as CSSProperties;
}

export function HeroScene({
  messages,
  platform,
  localeKey,
  onGoNext,
  onGoDownload,
}: {
  messages: SiteMessages;
  platform: "mac" | "win";
  localeKey: string;
  onGoNext: () => void;
  onGoDownload: () => void;
}) {
  const { hero } = messages;
  const { demo } = hero;
  const rawChars = Array.from(demo.rawSay);
  const charStep = rawChars.length > 1 ? (36 - 14) / (rawChars.length - 1) : 0;

  return (
    <>
      <div className="split-shell">
        {/* 左栏：品牌主张 + 吸引力一句话 + 3 条核心卖点 + 行动按钮 */}
        <div className="stagger-1 flex flex-col items-start text-left">
          <span
            className="mb-4 inline-flex items-center gap-2 rounded-[6px] border px-2.5 py-1 text-xs font-medium"
            style={{
              background: "var(--si-surface)",
              borderColor: "var(--si-line)",
              color: "var(--si-fg-muted)",
            }}
          >
            <span
              className="h-1.5 w-1.5 rounded-full"
              style={{ background: "var(--si-ok)" }}
              aria-hidden="true"
            />
            {hero.badge}
          </span>

          <h1
            className="text-4xl font-semibold tracking-tight sm:text-5xl lg:text-[54px]"
            style={{ color: "var(--si-fg)", lineHeight: 1.08 }}
          >
            {hero.title}
          </h1>

          <p
            className="mt-4 text-sm leading-relaxed sm:text-base"
            style={{ color: "var(--si-fg-muted)" }}
          >
            {hero.subtitle}
          </p>

          <ul className="mt-6 w-full space-y-2.5">
            {hero.highlights.map((item) => (
              <li key={item.title} className="flex items-start gap-2.5">
                <span
                  className="mt-1.5 h-1.5 w-1.5 flex-none rounded-full"
                  style={{ background: "var(--si-accent)" }}
                  aria-hidden="true"
                />
                <div className="text-xs leading-relaxed">
                  <span className="font-semibold" style={{ color: "var(--si-fg)" }}>
                    {item.title}
                  </span>
                  <span className="mx-1.5" style={{ color: "var(--si-fg-faint)" }}>
                    ·
                  </span>
                  <span style={{ color: "var(--si-fg-subtle)" }}>{item.desc}</span>
                </div>
              </li>
            ))}
          </ul>

          <div className="mt-7 flex flex-wrap items-center gap-3">
            <button
              type="button"
              onClick={onGoDownload}
              className="si-btn inline-flex h-10 items-center gap-2 px-5 text-sm font-medium"
            >
              <DownloadIcon />
              <span>{platform === "mac" ? hero.downloadMac : hero.downloadWin}</span>
            </button>
            <button
              type="button"
              onClick={onGoNext}
              className="si-ghost inline-flex h-10 items-center px-4 text-sm"
            >
              {messages.navExplore}
            </button>
          </div>
        </div>

        {/* 右栏：10 秒一体化全链路微电影（按快捷键 → 实时识别 → 屏幕纠错润色 → 落框点亮） */}
        <div
          key={localeKey}
          className="stagger-2 stage-panel hero-flow flex h-[370px] flex-col justify-between p-5 sm:h-[400px] sm:p-7"
        >
          {/* 顶部：真实目标软件输入框（75% 瞬间落入润色后的干净正文并点亮发送） */}
          <div
            className="hf-input-box flex h-12 items-center gap-3 rounded-[8px] border pl-4 pr-1.5"
            style={{
              background: "var(--si-surface)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "0 2px 10px rgba(15, 23, 42, 0.05)",
            }}
          >
            <div className="relative flex flex-1 items-center overflow-hidden text-sm">
              <span
                className="hf-placeholder pointer-events-none absolute left-0 text-xs"
                style={{ color: "var(--si-fg-faint)" }}
              >
                {localeKey === "zh" ? "任意软件输入框…" : "Any app text field…"}
              </span>
              <span className="hf-out font-medium" style={{ color: "var(--si-fg)" }}>
                {demo.finalText}
              </span>
              <span className="fd-caret" />
            </div>
            <div className="hf-send flex h-9 w-9 flex-none items-center justify-center rounded-[6px]">
              <SendArrowIcon />
            </div>
          </div>

          {/* 中央：原生听写识别 + 自动润色一体卡片 */}
          <div className="relative my-auto flex flex-col items-center justify-center py-2">
            {/* 屏幕上下文徽标（润色阶段浮出） */}
            <div
              className="hf-ctx mb-2.5 inline-flex items-center gap-1.5 rounded-[6px] border px-2.5 py-1 text-xs"
              style={{
                background: "var(--si-overlay)",
                borderColor: "var(--si-accent-border)",
                color: "var(--si-fg-muted)",
              }}
            >
              <span
                className="h-1.5 w-1.5 rounded-full"
                style={{ background: "var(--si-accent)" }}
                aria-hidden="true"
              />
              <span>{demo.contextPrefix}：</span>
              <span
                className="rounded-[4px] px-1.5 py-0.5 font-medium"
                style={{ background: "var(--si-accent-soft)", color: "var(--si-accent-text)" }}
              >
                {demo.contextTag}
              </span>
            </div>

            {/* 口语逐字浮现 → 无缝切进划红折叠润色 */}
            <div
              className="hf-mid relative flex min-h-[64px] w-full items-center justify-center rounded-[10px] border px-4 py-3.5 text-center text-sm font-medium sm:text-base"
              style={{
                background: "var(--si-overlay)",
                borderColor: "var(--si-line-strong)",
                boxShadow: "var(--si-shadow-pop)",
              }}
            >
              {/* 层 1：说话期间实时识别逐字冒出 */}
              <div className="hf-raw-layer absolute inset-0 flex items-center justify-center overflow-hidden px-4 whitespace-nowrap">
                {rawChars.map((ch, i) => (
                  <span
                    key={i}
                    className="hf-ch"
                    style={{ animationDelay: `${((14 + i * charStep) / 100 * 10).toFixed(2)}s` }}
                  >
                    {ch}
                  </span>
                ))}
              </div>

              {/* 层 2：松手后口水词划红折叠 + 屏幕同音字纠错 */}
              <div className="hf-edit-layer overflow-hidden whitespace-nowrap">
                {demo.polishParts.map((part, idx) => {
                  if (typeof part === "string") return <span key={idx}>{part}</span>;
                  return (
                    <span key={idx}>
                      <span className={`hf-del s${part.slot}`} style={widthEm(part.from)}>
                        {part.from}
                      </span>
                      {part.to && (
                        <span className={`hf-ins s${part.slot}`} style={widthEm(part.to)}>
                          {part.to}
                        </span>
                      )}
                    </span>
                  );
                })}
              </div>
            </div>

            {/* 键帽 + 原生悬浮胶囊 */}
            <div className="mt-5 flex w-full items-center justify-between px-1">
              <div
                className="hf-key si-mono inline-flex h-8 items-center rounded-[5px] border px-3 text-xs font-medium"
                style={{ borderBottomWidth: 3 }}
              >
                {demo.keyLabel}
              </div>

              <div
                className="hf-cap relative flex h-9 items-center justify-center overflow-hidden rounded-full border"
                style={{
                  background: "var(--si-overlay)",
                  borderColor: "var(--si-line-strong)",
                  boxShadow: "var(--si-shadow-pop)",
                }}
              >
                <div className="hf-cap-wave absolute inset-0 flex items-center justify-center gap-[3.5px]">
                  {CAP_WAVE.map((h, i) => (
                    <i key={i} style={{ height: h, opacity: CAP_FADE[i] ?? 1 }} />
                  ))}
                </div>
                <div className="hf-cap-dots absolute inset-0 flex items-center justify-center gap-[5px]">
                  {Array.from({ length: 5 }, (_, i) => (
                    <i key={i} />
                  ))}
                </div>
              </div>

              <div className="w-[74px]" aria-hidden="true" />
            </div>
          </div>

          {/* 底部：4 步同步进度灯 */}
          <div
            className="flex flex-wrap items-center justify-center gap-x-5 gap-y-1.5 border-t pt-3.5 text-xs"
            style={{ borderColor: "var(--si-line)", color: "var(--si-fg-faint)" }}
          >
            {demo.steps.map((step, index) => (
              <span key={step} className={`hfs-${index + 1} inline-flex items-center gap-1.5`}>
                <b className="inline-flex h-[18px] w-[18px] items-center justify-center rounded-full text-[11px] font-semibold">
                  {index + 1}
                </b>
                {step}
              </span>
            ))}
          </div>
        </div>
      </div>

      <button
        type="button"
        onClick={onGoNext}
        className="hint-bob absolute bottom-5 flex cursor-pointer items-center gap-1 border-0 bg-transparent text-xs"
        style={{ color: "var(--si-fg-subtle)" }}
      >
        <span>{messages.scrollHint}</span>
        <ChevronDownIcon className="h-3.5 w-3.5" />
      </button>
    </>
  );
}
