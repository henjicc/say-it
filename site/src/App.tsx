import { Blocks } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { AppleIcon, BilibiliIcon, QqIcon, StarIcon, WindowsIcon } from "./components/Icons";
import { ScrollThumb } from "./components/ScrollThumb";
import { PluginSkillModal } from "./components/PluginSkillModal";
import { TopBar } from "./components/TopBar";
import { VoiceWave } from "./components/VoiceWave";
import { AskDemo } from "./demos/AskDemo";
import { Hero } from "./demos/Hero";
import { LocalModels } from "./demos/LocalModels";
import { OnlineModels } from "./demos/OnlineModels";
import { OrbDemo } from "./demos/OrbDemo";
import { PluginDemo } from "./demos/PluginDemo";
import { RewriteDemo } from "./demos/RewriteDemo";
import { SubtitleDemo } from "./demos/SubtitleDemo";
import { persistLocaleChoice, readInitialLocale } from "./i18n/locale";
import { MESSAGES, type Locale } from "./i18n/messages";
import { useSmoothScroll } from "./lib/smoothScroll";
import { useInView } from "./lib/motion";
import {
  DOWNLOAD_LINKS,
  LEGACY_DOWNLOAD_LINKS,
  REPO_LINKS,
  detectPlatform,
  fetchLatestRelease,
  fetchStarCount,
  type DownloadLinks,
} from "./lib/releases";

type Tone = "light" | "dark";

function applyDocumentLocale(locale: Locale) {
  document.documentElement.lang = locale === "zh" ? "zh-CN" : "en";
  document.title = MESSAGES[locale].docTitle;
}

export default function App() {
  // 初始值与构建期预渲染一致（zh / light / win），挂载后再同步本地偏好与平台，避免水合错位
  const [locale, setLocale] = useState<Locale>("zh");
  const [tone, setTone] = useState<Tone>("light");
  const [platform, setPlatform] = useState<"mac" | "win">("win");
  const [skillModalOpen, setSkillModalOpen] = useState(false);
  const [version, setVersion] = useState<string | null>(null);
  const [links, setLinks] = useState<DownloadLinks>(DOWNLOAD_LINKS);
  const [stars, setStars] = useState<number | null>(null);
  // 下载区吸在页面底层，进没进视口看正文末尾的锚点
  const endRef = useRef<HTMLSpanElement>(null);
  const endInView = useInView(endRef, 0);
  const endButtonsShown = useInView(endRef, 0, "0px 0px -60% 0px");
  const heroGetRef = useRef<HTMLDivElement>(null);
  // 顶栏挡住按钮之前视为仍可见；首帧按可见处理，避免顶栏按钮闪一下
  const [heroGetGone, setHeroGetGone] = useState(false);

  const messages = MESSAGES[locale];

  useEffect(() => {
    const initialLocale = readInitialLocale();
    setLocale(initialLocale);
    applyDocumentLocale(initialLocale);
    // index.html 的内联脚本已把保存的明暗写到根元素
    setTone(document.documentElement.dataset.tone === "dark" ? "dark" : "light");
    setPlatform(detectPlatform());

    const controller = new AbortController();
    void fetchLatestRelease(controller.signal).then((release) => {
      if (controller.signal.aborted || !release) return;
      setVersion(release.version);
      setLinks(release.links);
    });
    void fetchStarCount(controller.signal).then((count) => {
      if (!controller.signal.aborted) setStars(count);
    });
    return () => controller.abort();
  }, []);

  useEffect(() => {
    const observer = new IntersectionObserver(([entry]) => setHeroGetGone(!entry.isIntersecting), { rootMargin: "-60px 0px 0px" });
    observer.observe(heroGetRef.current!);
    return () => observer.disconnect();
    // 切换语言会重建首屏，需要重新观察新的按钮
  }, [locale]);

  const seek = useSmoothScroll(skillModalOpen);

  const toggleLocale = useCallback(() => {
    const next: Locale = locale === "zh" ? "en" : "zh";
    setLocale(next);
    applyDocumentLocale(next);
    persistLocaleChoice(next);
  }, [locale]);

  const toggleTone = () => {
    const next: Tone = tone === "light" ? "dark" : "light";
    setTone(next);
    document.documentElement.dataset.tone = next;
    try {
      window.localStorage.setItem("sayitSiteTone", next);
    } catch {
      // 忽略受限存储
    }
  };

  const downloads = [
    { key: "win", name: "Windows", icon: <WindowsIcon className="h-4 w-4" />, href: links.windows.primaryUrl },
    { key: "mac", name: "macOS", icon: <AppleIcon className="h-4 w-4" />, href: links.macArm.primaryUrl },
  ].map((item) => (
    <a key={item.key} className={item.key === platform ? "btn btn-solid" : "btn"} href={item.href}>
      {item.icon}
      <span><i>{messages.downloadPrefix}</i>{item.name}<i>{messages.downloadSuffix}</i></span>
    </a>
  ));
  if (platform === "mac") downloads.reverse();

  return (
    <>
      <TopBar
        messages={messages}
        locale={locale}
        tone={tone}
        showDownload={heroGetGone && !endButtonsShown}
        onToggleLocale={toggleLocale}
        onToggleTone={toggleTone}
      />

      <main id="top">
        <div className="page">
          <Hero key={locale} messages={messages} downloads={downloads} downloadsRef={heroGetRef} stars={stars} />

          <section id="use">
            <h2>{messages.orb.title}</h2>
            <p className="say">{messages.orb.say}</p>
            <OrbDemo key={locale} messages={messages} />
          </section>

          <section className="pair">
            <div>
              <h2>{messages.rewrite.title}</h2>
              <p className="say">{messages.rewrite.say}</p>
              <RewriteDemo key={locale} messages={messages} />
            </div>
            <div>
              <h2>{messages.ask.title}</h2>
              <p className="say">{messages.ask.say}</p>
              <AskDemo key={locale} messages={messages} />
            </div>
          </section>

          <section id="subtitle">
            <h2>{messages.subtitleDemo.title}</h2>
            <p className="say">{messages.subtitleDemo.say}</p>
            <SubtitleDemo messages={messages} />
            <div className="points">
              {messages.subtitleDemo.points.map((point) => (
                <div key={point.name}><b>{point.name}</b><span>{point.text}</span></div>
              ))}
            </div>
          </section>

          <section id="models">
            <h2>{messages.local.title}</h2>
            <p className="say">{messages.local.say}</p>
            <LocalModels messages={messages} />
          </section>

          <section>
            <h2>{messages.onlineDemo.title}</h2>
            <p className="say">{messages.onlineDemo.say}</p>
            <OnlineModels messages={messages} tone={tone} />
          </section>

          <section id="plugins">
            <h2>{messages.plugins.title}</h2>
            <p className="say">{messages.plugins.say}</p>
            <div className="plugins">
              <PluginDemo messages={messages} tone={tone} />
              <div className="plug-side">
                {messages.plugins.points.map((point) => (
                  <div key={point.name}><b>{point.name}</b><span>{point.text}</span></div>
                ))}
                <button type="button" className="btn" onClick={() => setSkillModalOpen(true)}>
                  <Blocks size={18} strokeWidth={1.75} aria-hidden="true" />{messages.plugins.make}
                </button>
              </div>
            </div>
          </section>
          <span id="download" ref={endRef} />
        </div>

        <section className="end" onFocus={() => !endInView && endRef.current?.scrollIntoView()}>
          <h2>{messages.download.title}</h2>
          <p>{messages.download.meta}{version && <span>v{version}</span>}</p>
          <div className="row">{downloads}</div>
          <div className="thanks">
            <a href={REPO_LINKS.github} target="_blank" rel="noreferrer"><StarIcon className="h-4 w-4" />{messages.download.star}</a>
            <a href={REPO_LINKS.bilibili} target="_blank" rel="noreferrer"><BilibiliIcon />{messages.download.follow}</a>
            <a href={REPO_LINKS.qqGroup} target="_blank" rel="noreferrer"><QqIcon />{messages.download.qqGroup}</a>
          </div>
          <div className="end-wave">{endInView && <VoiceWave speaking />}</div>
          <footer>
            <a href={links.windows.githubUrl}>{messages.download.githubWin}</a>
            <a href={links.macArm.githubUrl}>{messages.download.githubMac}</a>
            <a
              href={
                platform === "mac"
                  ? LEGACY_DOWNLOAD_LINKS.macArm.primaryUrl
                  : LEGACY_DOWNLOAD_LINKS.windows.primaryUrl
              }
            >
              {messages.download.legacy}
            </a>
            <a href={REPO_LINKS.changelog} target="_blank" rel="noreferrer">{messages.download.changelog}</a>
            <a href={REPO_LINKS.releases} target="_blank" rel="noreferrer">{messages.download.releases}</a>
          </footer>
        </section>
      </main>

      <ScrollThumb onSeek={seek} />
      <PluginSkillModal open={skillModalOpen} messages={messages} onClose={() => setSkillModalOpen(false)} />
    </>
  );
}
