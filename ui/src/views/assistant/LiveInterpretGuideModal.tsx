import { useEffect, useState } from "react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/Button";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { isWindows } from "@/lib/platform";
import { useLocaleStore } from "@/store/useLocaleStore";

type GuideLang = "zh" | "en";

const LANG_TABS: TabItem<GuideLang>[] = [
  { key: "zh", label: "中文" },
  { key: "en", label: "English" },
];

interface GuideCopy {
  title: string;
  subtitle: string;
  close: string;
  step1Title: string;
  step1Body: string;
  step1Tip: string;
  step2Title: string;
  step2Body: string;
  step2Bullets: string[];
  step3Title: string;
  step3Body: string;
  step3Bullets: string[];
  faqTitle: string;
  faqItems: Array<{ q: string; a: string }>;
  svg: {
    mic: string;
    cloud: string;
    cloudSub: string;
    audioOut: string;
    captionOut: string;
    obsAudio: string;
    obsAudioSub: string;
    obsCaption: string;
    obsCaptionSub: string;
    obsMixer: string;
    vCable: string;
    vCableSub: string;
    meetingApp: string;
    meetingAppSub: string;
    headset: string;
  };
}

const GUIDE_COPY: Record<GuideLang, GuideCopy> = {
  zh: {
    title: "同声传译使用指南",
    subtitle: "边说边翻，用模仿你本人的声音输出外语语音，并可同步输出双语字幕。",
    close: "知道了",
    step1Title: "1. 准备插件与阿里云百炼密钥",
    step1Body:
      "在「模型 → 插件管理」导入官方插件包后，同声传译会自动复用你现有的阿里云百炼 API Key，无需重复配置。如需指定专属业务空间，可在阿里云百炼设置里选填「业务空间 ID（可选）」。",
    step1Tip: "小贴士：单人直播/发言选「声音克隆（首次锁定）」延迟更低；多人同麦轮流发言选「声音克隆（每句跟随）」。",
    step2Title: "2. 接入 OBS 直播（推荐，免装虚拟声卡）",
    step2Body: isWindows
      ? "译音和字幕完全独立，无论你的字幕用 Spout2 透明纹理 还是 OBS 字幕浏览器源，都可以零冲突搭配使用："
      : "译音和字幕完全独立，可与 OBS 字幕浏览器源零冲突搭配使用：",
    step2Bullets: [
      "将「输出路由」设为「OBS 独立译音源（推荐直播）」，点「一键添加到 OBS」自动添加「说吧!同声传译音频」（1×1 不占画面，已自动开启「通过 OBS 控制音频」）。",
      "也可以直接复制译音源地址，在 OBS 中手动新建「浏览器」源并勾选「通过 OBS 控制音频」，混音器里就会多出一条独立译语音轨。",
      isWindows
        ? "开启「同步输出双语字幕」后，原文与译文会自动沿用你在「字幕 → 输出」里设好的样式与输出方式（Spout2 / OBS 字幕源 / 桌面悬浮窗）。"
        : "开启「同步输出双语字幕」后，原文与译文会自动沿用你在「字幕 → 输出」里设好的样式与输出方式（OBS 字幕源 / 桌面悬浮窗）。",
    ],
    step3Title: "3. 接入腾讯会议 / Zoom / Discord（虚拟声卡）",
    step3Body:
      "想在语音通话或会议软件里直接「用你的声音说外语」，只需借助免费虚拟声卡转发即可：",
    step3Bullets: [
      "安装虚拟声卡：Windows 推荐 VB-Cable（免费），macOS 推荐 BlackHole 2ch（免费）。",
      "在「说吧！」里将「输出路由」改为「本机播放设备 / 虚拟声卡」，目标输出设备选 CABLE Input（Windows）或 BlackHole 2ch（macOS）。",
      "打开会议软件的音频设置，把「麦克风」切换为 CABLE Output 或 BlackHole 2ch，即可让对方直接听到你的克隆外语声音。",
    ],
    faqTitle: "避免回声的小提醒",
    faqItems: [
      {
        q: "为什么译音不要外放到电脑扬声器？",
        a: "外放会被麦克风重新录进去，导致模型反复翻译自己的译音。需要自己听效果时，请开启「本地耳机监听」并佩戴耳机。",
      },
      isWindows
        ? {
            q: "同时开启 Spout2 字幕和 OBS 译音会冲突吗？",
            a: "不会。Spout2 只传透明字幕画面，OBS 独立译音浏览器源只传音频，两者互不干扰、天然互补。",
          }
        : {
            q: "同时开启 OBS 字幕源和 OBS 译音会冲突吗？",
            a: "不会。OBS 字幕浏览器源只展示透明字幕画面，OBS 独立译音浏览器源只传输音频，两者互不干扰。",
          },
    ],
    svg: {
      mic: "你的麦克风",
      cloud: "阿里云百炼同传",
      cloudSub: "音色复刻 + 双语翻译",
      audioOut: "克隆译音流",
      captionOut: "实时双语字幕",
      obsAudio: "OBS 译音浏览器源",
      obsAudioSub: "1×1 · 通过 OBS 控制音频",
      obsCaption: isWindows ? "Spout2 / OBS 字幕源" : "OBS 字幕浏览器源",
      obsCaptionSub: "透明双语字幕画面",
      obsMixer: "OBS 直播画面 + 独立译语音轨",
      vCable: "虚拟声卡",
      vCableSub: "VB-Cable / BlackHole",
      meetingApp: "会议 / 语音软件",
      meetingAppSub: "麦克风设为虚拟声卡",
      headset: "可选：耳机监听",
    },
  },
  en: {
    title: "Live Interpretation Quick Guide",
    subtitle: "Speak naturally to output translated speech in your own cloned voice, with optional live bilingual captions.",
    close: "Got it",
    step1Title: "1. Install the Plugin & Reuse Your DashScope Key",
    step1Body:
      "Import the official Alibaba DashScope LiveTranslate plugin in Models → Plugins. It automatically reuses your existing DashScope API Key with zero duplicate setup. Optionally enter a Workspace ID in DashScope settings if your account requires a dedicated endpoint.",
    step1Tip: "Tip: Use Voice Clone (Lock Once) for solo streaming/talks, or Voice Clone (Every Turn) when multiple speakers share the mic.",
    step2Title: "2. Connect to OBS Studio (No Virtual Cable Needed)",
    step2Body: isWindows
      ? "Translated audio and captions run on separate channels, so they work seamlessly whether your captions use Spout2 transparent textures or an OBS Browser Source:"
      : "Translated audio and captions run on separate channels, so they work seamlessly alongside an OBS Browser Source for captions:",
    step2Bullets: [
      "Set Output Routing to OBS Dedicated Audio (Recommended) and click Add to OBS. SayIt adds a 1×1 source with “Control audio via OBS” already enabled.",
      "Or copy the Audio Source URL into a manual OBS Browser Source and check “Control audio via OBS” to get a dedicated audio track in the OBS Mixer.",
      isWindows
        ? "Enable Sync Bilingual Captions to mirror both source and translated text to your current caption target configured in Subtitles → Output (Spout2, OBS Overlay, or Desktop Overlay)."
        : "Enable Sync Bilingual Captions to mirror both source and translated text to your current caption target configured in Subtitles → Output (OBS Overlay or Desktop Overlay).",
    ],
    step3Title: "3. Connect to Zoom / Teams / Discord (Virtual Audio Cable)",
    step3Body:
      "To speak a foreign language in your own voice inside any meeting or voice chat app, route audio through a free virtual cable:",
    step3Bullets: [
      "Install a virtual audio device: VB-Cable on Windows or BlackHole 2ch on macOS.",
      "Set Output Routing in SayIt to Playback Device / Virtual Cable and pick CABLE Input (Windows) or BlackHole 2ch (macOS).",
      "In your meeting app, choose CABLE Output or BlackHole 2ch as your Microphone input.",
    ],
    faqTitle: "Preventing Echo Loops",
    faqItems: [
      {
        q: "Why shouldn't translated speech play through open speakers?",
        a: "Your microphone will pick up the translated playback and feed it back into the translator. If you want to monitor your translated voice, turn on Local Headphone Monitor and wear headphones.",
      },
      isWindows
        ? {
            q: "Does OBS Audio conflict with Spout2 captions?",
            a: "Not at all. Spout2 carries only transparent video frames while the OBS audio browser source carries only audio—they complement each other cleanly.",
          }
        : {
            q: "Does OBS Audio conflict with OBS caption sources?",
            a: "Not at all. The caption browser source carries only transparent video overlays while the dedicated OBS audio source carries only audio.",
          },
    ],
    svg: {
      mic: "Your Mic",
      cloud: "Bailian LiveTranslate",
      cloudSub: "Voice Clone + Bilingual",
      audioOut: "Cloned Speech",
      captionOut: "Live Captions",
      obsAudio: "OBS Audio Source",
      obsAudioSub: "1×1 · Control Audio via OBS",
      obsCaption: isWindows ? "Spout2 / OBS Captions" : "OBS Captions",
      obsCaptionSub: "Transparent Overlay",
      obsMixer: "OBS Scene + Dedicated Audio Track",
      vCable: "Virtual Cable",
      vCableSub: "VB-Cable / BlackHole",
      meetingApp: "Zoom / Discord",
      meetingAppSub: "Mic = Virtual Cable",
      headset: "Optional: Headphones",
    },
  },
};

function FlowOverviewDiagram({ labels }: { labels: GuideCopy["svg"] }) {
  return (
    <svg
      viewBox="0 0 600 132"
      className="mt-3 w-full rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-bg-stage)]"
      role="img"
      aria-label={labels.cloud}
    >
      <defs>
        <marker id="li-arrow" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
          <path d="M 1 2 L 8 5 L 1 8 z" fill="currentColor" />
        </marker>
      </defs>
      <g className="text-[var(--color-fg-subtle)]">
        <line x1="138" y1="66" x2="188" y2="66" stroke="currentColor" strokeWidth="1.5" markerEnd="url(#li-arrow)" />
        <path d="M 380 56 C 406 56, 404 38, 434 38" fill="none" stroke="currentColor" strokeWidth="1.5" markerEnd="url(#li-arrow)" />
        <path d="M 380 76 C 406 76, 404 94, 434 94" fill="none" stroke="currentColor" strokeWidth="1.5" markerEnd="url(#li-arrow)" />
      </g>
      <rect x="18" y="42" width="120" height="48" rx="8" fill="var(--color-surface)" stroke="var(--color-line-strong)" />
      <text x="78" y="70" textAnchor="middle" fontSize="12.5" fontWeight="600" fill="var(--color-fg)">{labels.mic}</text>

      <rect x="192" y="34" width="188" height="64" rx="8" fill="var(--accent-soft)" stroke="var(--accent-soft-border)" />
      <text x="286" y="61" textAnchor="middle" fontSize="12.5" fontWeight="600" fill="var(--color-accent-text)">{labels.cloud}</text>
      <text x="286" y="80" textAnchor="middle" fontSize="11" fill="var(--color-fg-muted)">{labels.cloudSub}</text>

      <rect x="438" y="18" width="144" height="40" rx="8" fill="var(--color-surface)" stroke="var(--color-line-strong)" />
      <text x="510" y="42" textAnchor="middle" fontSize="12" fontWeight="600" fill="var(--color-fg)">{labels.audioOut}</text>

      <rect x="438" y="74" width="144" height="40" rx="8" fill="var(--color-surface)" stroke="var(--color-line-strong)" />
      <text x="510" y="98" textAnchor="middle" fontSize="12" fontWeight="600" fill="var(--color-fg)">{labels.captionOut}</text>
    </svg>
  );
}

function ObsRouteDiagram({ labels }: { labels: GuideCopy["svg"] }) {
  return (
    <svg
      viewBox="0 0 600 132"
      className="mt-3 w-full rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-bg-stage)]"
      role="img"
      aria-label={labels.obsMixer}
    >
      <defs>
        <marker id="li-arrow-obs" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
          <path d="M 1 2 L 8 5 L 1 8 z" fill="currentColor" />
        </marker>
      </defs>
      <g className="text-[var(--color-fg-subtle)]">
        <path d="M 272 38 L 348 56" fill="none" stroke="currentColor" strokeWidth="1.5" markerEnd="url(#li-arrow-obs)" />
        <path d="M 272 94 L 348 76" fill="none" stroke="currentColor" strokeWidth="1.5" markerEnd="url(#li-arrow-obs)" />
      </g>
      <rect x="20" y="14" width="252" height="48" rx="8" fill="var(--color-surface)" stroke="var(--color-line-strong)" />
      <text x="146" y="34" textAnchor="middle" fontSize="12" fontWeight="600" fill="var(--color-fg)">{labels.obsAudio}</text>
      <text x="146" y="51" textAnchor="middle" fontSize="10.5" fill="var(--color-fg-subtle)">{labels.obsAudioSub}</text>

      <rect x="20" y="70" width="252" height="48" rx="8" fill="var(--color-surface)" stroke="var(--color-line-strong)" />
      <text x="146" y="90" textAnchor="middle" fontSize="12" fontWeight="600" fill="var(--color-fg)">{labels.obsCaption}</text>
      <text x="146" y="107" textAnchor="middle" fontSize="10.5" fill="var(--color-fg-subtle)">{labels.obsCaptionSub}</text>

      <rect x="354" y="36" width="226" height="60" rx="8" fill="var(--accent-soft)" stroke="var(--accent-soft-border)" />
      <text x="467" y="70" textAnchor="middle" fontSize="12" fontWeight="600" fill="var(--color-accent-text)">{labels.obsMixer}</text>
    </svg>
  );
}

function VirtualCableDiagram({ labels }: { labels: GuideCopy["svg"] }) {
  return (
    <svg
      viewBox="0 0 600 124"
      className="mt-3 w-full rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-bg-stage)]"
      role="img"
      aria-label={labels.meetingApp}
    >
      <defs>
        <marker id="li-arrow-vc" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
          <path d="M 1 2 L 8 5 L 1 8 z" fill="currentColor" />
        </marker>
      </defs>
      <g className="text-[var(--color-fg-subtle)]">
        <line x1="158" y1="44" x2="210" y2="44" stroke="currentColor" strokeWidth="1.5" markerEnd="url(#li-arrow-vc)" />
        <line x1="382" y1="44" x2="424" y2="44" stroke="currentColor" strokeWidth="1.5" markerEnd="url(#li-arrow-vc)" />
        <path d="M 158 58 C 180 58, 178 92, 210 92" fill="none" stroke="currentColor" strokeDasharray="4 3" strokeWidth="1.3" markerEnd="url(#li-arrow-vc)" />
      </g>
      <rect x="18" y="20" width="140" height="48" rx="8" fill="var(--color-surface)" stroke="var(--color-line-strong)" />
      <text x="88" y="48" textAnchor="middle" fontSize="12" fontWeight="600" fill="var(--color-fg)">{labels.audioOut}</text>

      <rect x="214" y="16" width="168" height="54" rx="8" fill="var(--accent-soft)" stroke="var(--accent-soft-border)" />
      <text x="298" y="39" textAnchor="middle" fontSize="12" fontWeight="600" fill="var(--color-accent-text)">{labels.vCable}</text>
      <text x="298" y="56" textAnchor="middle" fontSize="10.5" fill="var(--color-fg-muted)">{labels.vCableSub}</text>

      <rect x="428" y="16" width="154" height="54" rx="8" fill="var(--color-surface)" stroke="var(--color-line-strong)" />
      <text x="505" y="39" textAnchor="middle" fontSize="12" fontWeight="600" fill="var(--color-fg)">{labels.meetingApp}</text>
      <text x="505" y="56" textAnchor="middle" fontSize="10.5" fill="var(--color-fg-subtle)">{labels.meetingAppSub}</text>

      <rect x="214" y="78" width="168" height="30" rx="6" fill="var(--color-surface)" stroke="var(--color-line)" />
      <text x="298" y="97" textAnchor="middle" fontSize="11" fill="var(--color-fg-muted)">{labels.headset}</text>
    </svg>
  );
}

export function LiveInterpretGuideModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  const appLocale = useLocaleStore((s) => s.locale);
  const [lang, setLang] = useState<GuideLang>(appLocale === "en" ? "en" : "zh");

  useEffect(() => {
    if (open) {
      setLang(appLocale === "en" ? "en" : "zh");
    }
  }, [open, appLocale]);

  const copy = GUIDE_COPY[lang];

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={copy.title}
      className="max-w-[660px]"
      bodyClassName="max-h-[72vh] overflow-y-auto"
      footer={
        <div className="flex w-full items-center justify-between gap-3">
          <Tabs<GuideLang>
            variant="view"
            tabs={LANG_TABS}
            active={lang}
            onChange={setLang}
            ariaLabel="Guide language"
          />
          <Button size="sm" variant="primary" onClick={onClose}>
            {copy.close}
          </Button>
        </div>
      }
    >
      <div className="space-y-6 text-[13px] leading-relaxed text-[var(--color-fg-muted)]">
        <p className="text-[var(--color-fg)]">{copy.subtitle}</p>

        <section>
          <h4 className="text-[14px] font-semibold text-[var(--color-fg)]">{copy.step1Title}</h4>
          <p className="mt-1.5">{copy.step1Body}</p>
          <p className="mt-1.5 text-[12px] text-[var(--color-fg-subtle)]">{copy.step1Tip}</p>
          <FlowOverviewDiagram labels={copy.svg} />
        </section>

        <section>
          <h4 className="text-[14px] font-semibold text-[var(--color-fg)]">{copy.step2Title}</h4>
          <p className="mt-1.5">{copy.step2Body}</p>
          <ul className="mt-2 list-disc space-y-1 pl-5">
            {copy.step2Bullets.map((item) => (
              <li key={item}>{item}</li>
            ))}
          </ul>
          <ObsRouteDiagram labels={copy.svg} />
        </section>

        <section>
          <h4 className="text-[14px] font-semibold text-[var(--color-fg)]">{copy.step3Title}</h4>
          <p className="mt-1.5">{copy.step3Body}</p>
          <ul className="mt-2 list-disc space-y-1 pl-5">
            {copy.step3Bullets.map((item) => (
              <li key={item}>{item}</li>
            ))}
          </ul>
          <VirtualCableDiagram labels={copy.svg} />
        </section>

        <section className="border-t border-[var(--color-line)] pt-4">
          <h4 className="text-[13px] font-semibold text-[var(--color-fg)]">{copy.faqTitle}</h4>
          <div className="mt-2.5 space-y-3">
            {copy.faqItems.map((item) => (
              <div key={item.q}>
                <p className="font-medium text-[var(--color-fg)]">{item.q}</p>
                <p className="mt-0.5 text-[12.5px] text-[var(--color-fg-muted)]">{item.a}</p>
              </div>
            ))}
          </div>
        </section>
      </div>
    </Modal>
  );
}
