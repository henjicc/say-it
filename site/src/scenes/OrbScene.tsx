import type { SiteMessages } from "@site/i18n/messages";
import { MicIcon, SendArrowIcon } from "@site/components/Icons";

const ORB_WAVE = [6, 12, 17, 11, 5];

export function OrbScene({
  messages,
  localeKey,
}: {
  messages: SiteMessages;
  localeKey: string;
}) {
  const { orb } = messages;
  return (
    <>
      <div className="stagger-1 mb-9 text-center">
        <h2 className="text-3xl font-semibold tracking-tight sm:text-5xl">{orb.title}</h2>
        <p className="mt-3 text-sm sm:text-base" style={{ color: "var(--si-fg-subtle)" }}>
          {orb.subtitle}
        </p>
      </div>

      <div key={localeKey} className="stagger-2 cinema-card m-shake">
        <div className="fd-scene" aria-hidden="true">
          <div className="fd-input" style={{ top: 52 }}>
            <div className="fd-txt">
              <span className="fd-out">{orb.result}</span>
              <span className="fd-caret" />
            </div>
            <div className="fd-send">
              <SendArrowIcon />
            </div>
          </div>

          <div className="fd-orb" style={{ left: 222, top: 56 }}>
            <div className="fd-orb-mic">
              <MicIcon />
            </div>
            <div className="fd-orb-wave">
              {ORB_WAVE.map((h, i) => (
                <i key={i} style={{ height: h }} />
              ))}
            </div>
          </div>

          <div className="fd-rp fd-rp-1" style={{ left: 245, top: 79 }} />
          <div className="fd-rp fd-rp-2" style={{ left: 245, top: 79 }} />

          <svg className="fd-cur" style={{ left: 245, top: 79 }} viewBox="0 0 18 22">
            <path
              d="M1 1l14 10-6 1-3 6z"
              fill="var(--si-fg)"
              stroke="var(--si-bg)"
              strokeWidth="1.5"
              strokeLinejoin="round"
            />
          </svg>
        </div>

        <div className="fd-steps">
          <span className="fd-s1">
            <b>1</b>
            {orb.steps[0]}
          </span>
          <span className="fd-s2">
            <b>2</b>
            {orb.steps[1]}
          </span>
          <span className="fd-s3">
            <b>3</b>
            {orb.steps[2]}
          </span>
        </div>
      </div>
    </>
  );
}
