export type Locale = "zh" | "en";

export type PolishPart =
  | string
  | {
      from: string;
      to?: string;
      slot: 1 | 2 | 3 | 4;
    };

export interface SiteMessages {
  brand: string;
  docTitle: string;
  navDownload: string;
  navHowItWorks: string;
  toggleToneLabel: string;
  toggleLangLabel: string;
  scrollHint: string;
  sceneLabels: readonly [string, string, string, string, string, string, string];
  hero: {
    title: string;
    subtitle: string;
    downloadWin: string;
    downloadMac: string;
    github: string;
  };
  dictate: {
    title: string;
    subtitle: string;
    keyLabel: string;
    say: string;
    result: string;
    steps: readonly [string, string, string];
  };
  polish: {
    title: string;
    subtitle: string;
    contextPrefix: string;
    samples: readonly {
      contextTags: readonly [string, string];
      parts: readonly PolishPart[];
    }[];
  };
  orb: {
    title: string;
    subtitle: string;
    result: string;
    steps: readonly [string, string, string];
  };
  assistant: {
    title: string;
    subtitle: string;
    editTag: string;
    editOld: string;
    editNew: string;
    editSay: string;
    askTag: string;
    askSay: string;
    askAnswerLabel: string;
    askAnswer: string;
  };
  subtitle: {
    title: string;
    subtitle: string;
    liveTag: string;
    targetTag: string;
    lines: readonly { top: string; bottom: string }[];
    cues: readonly { time: string; text: string }[];
  };
  download: {
    offlineTitle: string;
    offlineMeta: string;
    title: string;
    subtitle: string;
    winName: string;
    winMeta: string;
    macArmName: string;
    macArmMeta: string;
    macIntelName: string;
    macIntelMeta: string;
    mirrorBtn: string;
    githubLink: string;
    macosNoteSummary: string;
    macosNoteText: string;
    copy: string;
    copied: string;
    footerLicense: string;
    footerChangelog: string;
    footerPlugins: string;
  };
}

export const MESSAGES: Record<Locale, SiteMessages> = {
  zh: {
    brand: "说吧！",
    docTitle: "说吧！ — 说了，就写好了。",
    navDownload: "免费下载",
    navHowItWorks: "看它如何工作",
    toggleToneLabel: "切换明暗色调",
    toggleLangLabel: "Switch to English",
    scrollHint: "轻滑滚轮",
    sceneLabels: [
      "开场",
      "按键即说",
      "口语成稿",
      "晃鼠唤球",
      "改写与问答",
      "字幕与转写",
      "离线与下载",
    ],
    hero: {
      title: "说了，就写好了。",
      subtitle: "本地离线与云端多模型 · Windows & macOS 免费开源",
      downloadWin: "下载 Windows 版",
      downloadMac: "下载 macOS 版",
      github: "GitHub",
    },
    dictate: {
      title: "按下说话，松手成字。",
      subtitle: "原生悬浮胶囊随叫随到，任意输入框光标处直接上屏。",
      keyLabel: "CapsLock",
      say: "下午三点开会，记得带周报",
      result: "下午三点开会，记得带周报",
      steps: ["按住 CapsLock", "开口说话，松手结束", "文字直接上屏"],
    },
    polish: {
      title: "随口一说，直接定稿。",
      subtitle: "删掉口头语，修正改口，顺眼读懂屏幕上下文。",
      contextPrefix: "已感知屏幕词条",
      samples: [
        {
          contextTags: ["说吧！2.0", "发布清单"],
          parts: [
            { from: "嗯那个，", slot: 1 },
            "我们明天下午",
            { from: "呃大概", slot: 2 },
            "三点",
            { from: "左右开个会吧", to: "开会", slot: 3 },
            "，对一下",
            { from: "说八二点零", to: "「说吧！」2.0", slot: 4 },
            " 发布清单。",
          ],
        },
        {
          contextTags: ["timeout", "retry"],
          parts: [
            { from: "就是说", slot: 1 },
            "把这个接口的",
            { from: "超时那个时间", to: "超时", slot: 2 },
            "改成 ",
            { from: "十五秒吧", to: "15s", slot: 3 },
            "，顺便",
            { from: "加个重连机制啥的", to: "补上重试。", slot: 4 },
          ],
        },
      ],
    },
    orb: {
      title: "晃一下鼠标，招手即来。",
      subtitle: "不碰键盘也能说：点击悬浮球、晃动鼠标或输入框连击。",
      result: "明天上午把设计稿发你确认",
      steps: ["晃动鼠标唤出悬浮球", "点一下开口说话", "正文自动落框"],
    },
    assistant: {
      title: "选中就改，看见就答。",
      subtitle: "一句话改写选中文字，或结合当前屏幕直接提问。",
      editTag: "选区改写",
      editOld: "这个方案我觉得还行吧，你看看",
      editNew: "该方案整体可行，请您审阅。",
      editSay: "改得正式一点",
      askTag: "看屏问答",
      askSay: "这段代码在做什么？",
      askAnswerLabel: "原生回答",
      askAnswer: "按行读取配置，跳过空行。",
    },
    subtitle: {
      title: "看得见，也留得下。",
      subtitle: "内录系统声直出双语字幕与 OBS，音视频转写自动对齐时间轴。",
      liveTag: "LIVE · 系统内录",
      targetTag: "桌面字幕 / OBS 透明源",
      lines: [
        {
          top: "SayIt runs offline ASR and polish models locally.",
          bottom: "「说吧！」支持全本地语音识别与听写整理。",
        },
        {
          top: "Capture system audio directly without using speakers.",
          bottom: "直接内录电脑播放声，无需外放让麦克风拾音。",
        },
        {
          top: "Push transparent bilingual subtitles straight to OBS.",
          bottom: "一键推送透明双语字幕到桌面悬浮窗或 OBS。",
        },
      ],
      cues: [
        { time: "00:00", text: "离线识别自带 10ms 词级时间" },
        { time: "00:04", text: "已有文稿一键自动对齐" },
        { time: "00:08", text: "会议双轨同步转写纪要" },
      ],
    },
    download: {
      offlineTitle: "装进自己电脑，断网也飞快",
      offlineMeta: "Cohere 2 · Qwen3-ASR · SayIt-Polish · 插件自由扩展",
      title: "打开，就能说。",
      subtitle: "GPL-3.0 免费开源 · 国内镜像加速 · 自动检查更新",
      winName: "Windows",
      winMeta: "x64 安装包",
      macArmName: "macOS · M 芯片",
      macArmMeta: "Apple Silicon · 15.5+",
      macIntelName: "macOS · Intel",
      macIntelMeta: "x64 · 15.5+",
      mirrorBtn: "高速下载",
      githubLink: "GitHub 备用源",
      macosNoteSummary: "macOS 首次打开提示",
      macosNoteText: "开源免费无付费证书，若提示拦截可在终端执行：",
      copy: "复制",
      copied: "已复制",
      footerLicense: "GPL-3.0 开源",
      footerChangelog: "更新日志",
      footerPlugins: "插件规范",
    },
  },
  en: {
    brand: "SayIt",
    docTitle: "SayIt — Speak, and it's written.",
    navDownload: "Download",
    navHowItWorks: "See how it works",
    toggleToneLabel: "Toggle light or dark mode",
    toggleLangLabel: "切换到中文",
    scrollHint: "Scroll to explore",
    sceneLabels: [
      "Intro",
      "Hold to Speak",
      "Instant Polish",
      "Shake to Summon",
      "Edit & Ask",
      "Subtitles & Sync",
      "Offline & Download",
    ],
    hero: {
      title: "Speak, and it's written.",
      subtitle: "Offline local & cloud models · Free open-source for Windows & macOS",
      downloadWin: "Download for Windows",
      downloadMac: "Download for macOS",
      github: "GitHub",
    },
    dictate: {
      title: "Press. Speak. Done.",
      subtitle: "Native floating capsule drops clean text right at your cursor.",
      keyLabel: "CapsLock",
      say: "Team sync at 3 PM, bring weekly notes.",
      result: "Team sync at 3 PM, bring weekly notes.",
      steps: ["Hold CapsLock", "Speak and release", "Inserted at cursor"],
    },
    polish: {
      title: "Ramble naturally. Land crisp prose.",
      subtitle: "Strips fillers, fixes restarts, and reads on-screen context.",
      contextPrefix: "Screen context detected",
      samples: [
        {
          contextTags: ["SayIt 2.0", "Release Checklist"],
          parts: [
            { from: "Um so, ", slot: 1 },
            "let's ",
            { from: "uh maybe ", slot: 2 },
            "meet at ",
            { from: "three-ish ", to: "3 PM ", slot: 3 },
            "for the ",
            { from: "say it two ", to: "SayIt 2.0 ", slot: 4 },
            "checklist.",
          ],
        },
        {
          contextTags: ["timeout", "retry"],
          parts: [
            { from: "Basically ", slot: 1 },
            "bump the ",
            { from: "request wait ", to: "timeout ", slot: 2 },
            "to ",
            { from: "fifteen secs ", to: "15s ", slot: 3 },
            "and ",
            { from: "like add retries.", to: "add retry logic.", slot: 4 },
          ],
        },
      ],
    },
    orb: {
      title: "Shake your mouse. Ready on cue.",
      subtitle: "Hands off the keyboard — click the orb, shake, or rapid-click any input.",
      result: "Sending the updated design draft tomorrow morning.",
      steps: ["Shake mouse to summon orb", "Click and speak", "Text lands cleanly"],
    },
    assistant: {
      title: "Select to rewrite. Ask what's on screen.",
      subtitle: "Polish selected text in place, or ask questions about the active window.",
      editTag: "Selection Edit",
      editOld: "this plan looks kinda ok to me, take a look",
      editNew: "The proposal looks solid. Ready for your review.",
      editSay: "Make it more formal",
      askTag: "Screen Q&A",
      askSay: "What does this block do?",
      askAnswerLabel: "Native Answer",
      askAnswer: "Parses config lines and skips blanks.",
    },
    subtitle: {
      title: "See every word. Keep every note.",
      subtitle: "Capture system audio for live bilingual captions, OBS, and aligned transcripts.",
      liveTag: "LIVE · System Audio",
      targetTag: "Desktop Overlay / OBS Source",
      lines: [
        {
          top: "SayIt runs offline ASR and polish models locally.",
          bottom: "「说吧！」支持全本地语音识别与听写整理。",
        },
        {
          top: "Capture system audio directly without using speakers.",
          bottom: "直接内录电脑播放声，无需外放让麦克风拾音。",
        },
        {
          top: "Push transparent bilingual subtitles straight to OBS.",
          bottom: "一键推送透明双语字幕到桌面悬浮窗或 OBS。",
        },
      ],
      cues: [
        { time: "00:00", text: "Offline ASR with 10ms word timing" },
        { time: "00:04", text: "One-click script alignment & SRT" },
        { time: "00:08", text: "Dual-track meeting capture & notes" },
      ],
    },
    download: {
      offlineTitle: "Runs locally. Fast even offline.",
      offlineMeta: "Cohere 2 · Qwen3-ASR · SayIt-Polish · Extensible plugins",
      title: "Open and speak.",
      subtitle: "Free GPL-3.0 open source · Dual mirrors · Built-in auto-updates",
      winName: "Windows",
      winMeta: "x64 Installer",
      macArmName: "macOS · Apple Silicon",
      macArmMeta: "arm64 · macOS 15.5+",
      macIntelName: "macOS · Intel",
      macIntelMeta: "x64 · macOS 15.5+",
      mirrorBtn: "Download",
      githubLink: "GitHub Mirror",
      macosNoteSummary: "macOS first-launch note",
      macosNoteText: "Open-source ad-hoc build. If blocked by Gatekeeper, run in Terminal:",
      copy: "Copy",
      copied: "Copied",
      footerLicense: "GPL-3.0 License",
      footerChangelog: "Changelog",
      footerPlugins: "Plugin Spec",
    },
  },
};
