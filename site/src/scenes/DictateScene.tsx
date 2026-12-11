import type { SiteMessages } from "@site/i18n/messages";
import { AnimatedChars } from "@site/components/AnimatedChars";
import { SendArrowIcon } from "@site/components/Icons";

const WAVE = [6, 10, 14, 8, 18, 12, 22, 16, 10, 20, 12, 8, 4];
const WAVE_FADE = [0.35, 0.48, 0.61, 0.74, 0.87];

export function DictateScene({
  messages,
  localeKey,
}: {
  messages: SiteMessages;
  localeKey: string;
}) {
  const { dictate } = messages;
  return (
    <>
      <div className="stagger-1 mb-9 text-center">
        <h2 className="text-3xl font-semibold tracking-tight sm:text-5xl">{dictate.title}</h2>
        <p className="mt-3 text-sm sm:text-base" style={{ color: "var(--si-fg-subtle)" }}>
          {dictate.subtitle}
        </p>
      </div>

      <div key={localeKey} className="stagger-2 cinema-card m-dictate">
        <div className="fd-scene" aria-hidden="true">
          <div className="fd-input">
            <div className="fd-txt">
              <span className="fd-out">{dictate.result}</span>
              <span className="fd-caret" />
            </div>
            <div className="fd-send">
              <SendArrowIcon />
            </div>
          </div>

          <div className="fd-key">{dictate.keyLabel}</div>

          <div className="fd-bub">
            <div>
              <AnimatedChars text={dictate.say} startPct={22} endPct={46} />
            </div>
          </div>

          <div className="fd-capbox">
            <div className="fd-cap">
              <div className="fd-wave">
                {WAVE.map((h, i) => (
                  <i key={i} style={{ height: h, opacity: WAVE_FADE[i] ?? 1 }} />
                ))}
              </div>
              <div className="fd-dots">
                {Array.from({ length: 7 }, (_, i) => (
                  <i key={i} />
                ))}
              </div>
            </div>
          </div>
        </div>

        <div className="fd-steps">
          <span className="fd-s1">
            <b>1</b>
            {dictate.steps[0]}
          </span>
          <span className="fd-s2">
            <b>2</b>
            {dictate.steps[1]}
          </span>
          <span className="fd-s3">
            <b>3</b>
            {dictate.steps[2]}
          </span>
        </div>
      </div>
    </>
  );
}
