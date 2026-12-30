import { useMemo, useRef, type ReactNode, type RefObject } from "react";
import { Captions, Languages, MessageCircleQuestionMark, Mic, NotebookPen, PencilLine } from "lucide-react";
import { Headline } from "@site/components/Headline";
import { BilibiliIcon, GitHubIcon, QqGroupQr, QqIcon, StarIcon } from "@site/components/Icons";
import { SpokenText } from "@site/components/SpokenText";
import { Typed } from "@site/components/Typed";
import { VoiceWave } from "@site/components/VoiceWave";
import { finalText, type HeroScene, type SiteMessages } from "@site/i18n/messages";
import { useInView, useLoop } from "@site/lib/motion";
import { REPO_LINKS } from "@site/lib/releases";

const ICONS = {
  type: Mic,
  edit: PencilLine,
  translate: Languages,
  ask: MessageCircleQuestionMark,
  subtitle: Captions,
  meeting: NotebookPen,
} as const;

const CHAR_MS = 62;
const CUT_MS = 430;
/** 等标题里的语气词划完，再开始第一个场景。 */
const HEADLINE_MS = 900;
/** 每个场景依次经过：准备、说话、整理、结果。 */
const PHASES = ["ready", "talk", "work", "done"] as const;
type Phase = (typeof PHASES)[number];

function spoken(scene: HeroScene): string {
  return (scene.said ?? []).map((part) => (typeof part === "string" ? part : part.from)).join("");
}

function sceneDurations(scene: HeroScene): number[] {
  const cuts = (scene.said ?? []).filter((part) => typeof part !== "string").length;
  return [
    450,
    scene.said ? spoken(scene).length * CHAR_MS + 350 : 3000,
    scene.said ? 500 + cuts * CUT_MS : 300,
    2900,
  ];
}

export function Hero({ messages, downloads, downloadsRef, stars }: {
  messages: SiteMessages;
  downloads: ReactNode;
  downloadsRef: RefObject<HTMLDivElement | null>;
  stars: number | null;
}) {
  const { title, name, lead, starNote, biliName, biliNote, qqName, qqNote, scenes } = messages.hero;
  const ref = useRef<HTMLElement>(null);
  const inView = useInView(ref);
  const durations = useMemo(() => scenes.flatMap(sceneDurations), [scenes]);
  const { step, round, jump } = useLoop(durations, inView, PHASES.length - 1, HEADLINE_MS);
  const active = Math.floor(step / PHASES.length);
  const scene = scenes[active];
  const phase = PHASES[step % PHASES.length];

  return (
    <header className="hero" ref={ref}>
      <Headline parts={title} word={scene.word} label={finalText(title) + scenes.map((item) => item.word).join(messages.hero.join)} />
      <p className="hero-name">{name}</p>
      <p className="lead">{lead}</p>
      <div className="hero-get">
        <div className="row" ref={downloadsRef}>{downloads}</div>
        <div className="hero-social">
          <a className="hero-link" href={REPO_LINKS.github} target="_blank" rel="noreferrer">
            <span className="hero-link-icon"><GitHubIcon className="" /></span>
            <span className="hero-link-copy">
              <b>
                <span>GitHub</span>
                <em className="is-star">
                  <StarIcon className="" />
                  {stars === null ? "Star" : stars.toLocaleString("en-US")}
                </em>
              </b>
              <small>{starNote}</small>
            </span>
          </a>
          <a className="hero-link" href={REPO_LINKS.bilibili} target="_blank" rel="noreferrer">
            <span className="hero-link-icon is-bili"><BilibiliIcon className="" /></span>
            <span className="hero-link-copy">
              <b><span>{biliName}</span></b>
              <small>{biliNote}</small>
            </span>
          </a>
          <a className="hero-link hero-link-qq" href={REPO_LINKS.qqGroup} target="_blank" rel="noreferrer">
            <span className="hero-link-qr"><QqGroupQr /></span>
            <span className="hero-link-icon is-qq"><QqIcon className="" /></span>
            <span className="hero-link-copy">
              <b><span>{qqName}</span></b>
              <small>{qqNote}</small>
            </span>
          </a>
        </div>
        <VoiceWave speaking={phase === "talk"} toward="left" />
      </div>

      <div className="bench">
        <div className="bench-list">
          {scenes.map((item, index) => {
            const Icon = ICONS[item.id];
            return (
              <button key={item.id} type="button" aria-pressed={index === active} onClick={() => jump(index * PHASES.length + durations.length)}>
                <Icon size={18} strokeWidth={1.75} aria-hidden="true" />{item.name}
              </button>
            );
          })}
        </div>
        <div className="bench-stage" aria-hidden="true">
          <div className="scene" key={`${scene.id}-${round}`}>
            <Scene scene={scene} phase={phase} />
          </div>
        </div>
      </div>
    </header>
  );
}

function Scene({ scene, phase }: { scene: HeroScene; phase: Phase }) {
  const done = phase === "done";
  if (scene.id === "subtitle") {
    return (
      <div className="screen">
        {phase !== "ready" && <p><Typed text={scene.text!} ms={55} /></p>}
        {(phase === "work" || done) && <p>{scene.result}</p>}
      </div>
    );
  }
  if (scene.id === "meeting") {
    return (
      <div className="meeting">
        <ul className={phase === "ready" ? "" : "is-on"}>
          {scene.text!.split("\n").map((line, index) => <li key={line} style={{ transitionDelay: `${index * 850}ms` }}>{line}</li>)}
        </ul>
        <div className={`notes ${done ? "is-on" : ""}`}>
          <b>{scene.resultName}</b>
          {scene.result.split("\n").map((line) => <span key={line}>{line}</span>)}
        </div>
      </div>
    );
  }
  return (
    <>
      {scene.id === "ask" ? (
        <div className="screen is-error">
          <code>{scene.text}</code>
          <div className={`answer ${done ? "is-on" : ""}`}>
            <b>{scene.resultName}</b>
            <p>{done && <Typed text={scene.result} />}</p>
          </div>
        </div>
      ) : (
        <div className={`field ${done ? "is-on" : ""}`}>
          <span className="field-text">
            {done ? <Typed text={scene.result} ms={22} /> : scene.text && <mark>{scene.text}</mark>}
          </span>
          {(done || !scene.text) && <i className="caret" />}
        </div>
      )}
      <div className={`bubble ${phase === "talk" || phase === "work" ? "is-on" : ""}`}>
        {phase === "talk" && <Typed text={spoken(scene)} ms={CHAR_MS} />}
        {phase === "work" && <WorkText scene={scene} />}
      </div>
      <div className="press">
        <span className={`key ${phase === "talk" ? "is-down" : ""}`}>Caps Lock</span>
        <span className={`capsule is-${phase}`}>{Array.from({ length: 11 }, (_, i) => <i key={i} />)}</span>
      </div>
    </>
  );
}

/** 逐处划掉口误；没有口误的句子原样显示。 */
function WorkText({ scene }: { scene: HeroScene }) {
  const cuts = scene.said!.filter((part) => typeof part !== "string").length;
  const { step } = useLoop(useMemo(() => [...Array<number>(cuts).fill(CUT_MS), 60_000], [cuts]), true, cuts);
  return <SpokenText parts={scene.said!} step={step} />;
}
