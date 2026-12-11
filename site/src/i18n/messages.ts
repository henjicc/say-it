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
  navExplore: string;
  toggleToneLabel: string;
  toggleLangLabel: string;
  scrollHint: string;
  sceneLabels: readonly [string, string, string, string, string, string];
  hero: {
    eyebrow: string;
    title: string;
    subtitle: string;
    points: readonly string[];
    downloadWin: string;
    downloadMac: string;
    demo: {
      placeholder: string;
      keyLabel: string;
      contextTag: string;
      rawSay: string;
      polishParts: readonly PolishPart[];
      finalText: string;
      steps: readonly [string, string, string, string];
    };
  };
  models: {
    eyebrow: string;
    title: string;
    subtitle: string;
    points: readonly string[];
    asrLabel: string;
    polishLabel: string;
    tiers: readonly {
      name: string;
      tag: string;
      vram: string;
      speedPct: number;
      recommended?: boolean;
    }[];
    ecosystem: readonly string[];
  };
  triggers: {
    eyebrow: string;
    title: string;
    subtitle: string;
    points: readonly string[];
    orbResult: string;
    editOld: string;
    editNew: string;
    editSay: string;
    askSay: string;
    askAnswerLabel: string;
    askAnswer: string;
  };
  media: {
    eyebrow: string;
    title: string;
    subtitle: string;
    points: readonly string[];
    liveTag: string;
    targetTag: string;
    lines: readonly { top: string; bottom: string }[];
    cues: readonly { time: string; text: string }[];
  };
  more: {
    eyebrow: string;
    title: string;
    subtitle: string;
    points: readonly string[];
    imeBadge: string;
    imePrefix: string;
    imePinyin: string;
    imeCommitted: string;
    imeGhost: string;
    imeHotwordTag: string;
    imeCandidates: readonly [string, string, string];
    profiles: readonly {
      app: string;
      mode: string;
    }[];
  };
  download: {
    eyebrow: string;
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
    docTitle: "说吧！ — 说了，就写好了",
    navDownload: "免费下载",
    navExplore: "了解更多",
    toggleToneLabel: "切换明暗色调",
    toggleLangLabel: "Switch to English",
    scrollHint: "轻滑滚轮",
    sceneLabels: [
      "听写润色",
      "独家模型",
      "唤起助手",
      "字幕转写",
      "更多能力",
      "立即下载",
    ],
    hero: {
      eyebrow: "Windows & macOS · 免费开源",
      title: "说了，就写好了",
      subtitle: "出口成章的桌面语音工作台，断网也能秒级听写润色。",
      points: [
        "自动去口误、顺句式、看屏纠错",
        "独家本地离线模型，也可接云端",
        "原生悬浮窗，关窗退居托盘",
      ],
      downloadWin: "下载 Windows 版",
      downloadMac: "下载 macOS 版",
      demo: {
        placeholder: "任意软件输入框…",
        keyLabel: "CapsLock",
        contextTag: "屏幕词条 · 说吧！2.0",
        rawSay: "嗯那个，明天下午呃三点左右开个会，对一下说八清单",
        polishParts: [
          { from: "嗯那个，", slot: 1 },
          "明天下午",
          { from: "呃", slot: 2 },
          "三点",
          { from: "左右开个会", to: "开会", slot: 3 },
          "，对一下",
          { from: "说八", to: "「说吧！」", slot: 4 },
          "清单。",
        ],
        finalText: "明天下午三点开会，对一下「说吧！」清单。",
        steps: ["按快捷键", "语音识别", "智能润色", "原位落字"],
      },
    },
    models: {
      eyebrow: "独家模型",
      title: "专为听写微调，断网也飞快",
      subtitle: "自研 SayIt-Polish 系列，只顺文字，绝不瞎编。",
      points: [
        "1.7B / 4B / 9B 按显卡自动推荐",
        "中英混说与专业术语忠实保留",
        "Cohere 2 与 Qwen3-ASR 一键离线",
      ],
      asrLabel: "本地语音识别",
      polishLabel: "SayIt-Polish 独家整理",
      tiers: [
        { name: "SayIt-Polish 1.7B", tag: "轻量", vram: "4 GB+ · 1.17 GB", speedPct: 96 },
        { name: "SayIt-Polish 4B", tag: "推荐", vram: "6 GB+ · 2.52 GB", speedPct: 82, recommended: true },
        { name: "SayIt-Polish 9B", tag: "旗舰", vram: "8 GB+ · 5.29 GB", speedPct: 68 },
      ],
      ecosystem: ["Cohere 2", "Qwen3-ASR", "Fun-ASR", "SenseVoice", "百炼 / 火山", ".sayit 插件"],
    },
    triggers: {
      eyebrow: "顺手就用",
      title: "不碰键盘也能说，选中就能改",
      subtitle: "晃鼠唤球、选区改写、看屏问答，抬手即得。",
      points: [
        "晃动鼠标或连击输入框唤出悬浮球",
        "选中任意文字，一句话原地改写",
        "读懂当前窗口，原生浮窗即刻回答",
      ],
      orbResult: "明天上午把设计稿发你确认",
      editOld: "这个方案我觉得还行吧，你看看",
      editNew: "该方案整体可行，请您审阅。",
      editSay: "改得正式一点",
      askSay: "这段代码在做什么？",
      askAnswerLabel: "原生回答",
      askAnswer: "按行读取配置，跳过空行。",
    },
    media: {
      eyebrow: "字幕与会议",
      title: "听得见的，都变成字幕与纪要",
      subtitle: "系统内录双语字幕、双轨会议与波形对齐一站配齐。",
      points: [
        "内录电脑播放声，直出桌面与 OBS",
        "麦克风与系统声双轨录制自动成纪要",
        "10ms 词级时间轴，文稿一键对齐导出",
      ],
      liveTag: "LIVE · 系统内录",
      targetTag: "桌面 / OBS",
      lines: [
        {
          top: "SayIt runs offline ASR and exclusive polish models locally.",
          bottom: "「说吧！」支持全本地语音识别与独家听写整理。",
        },
        {
          top: "Capture system audio directly without using speakers.",
          bottom: "直接内录电脑播放声，无需外放拾音。",
        },
        {
          top: "Push transparent bilingual subtitles straight to OBS.",
          bottom: "一键推送透明双语字幕到桌面或 OBS。",
        },
      ],
      cues: [
        { time: "00:00", text: "10ms 词级时间轴" },
        { time: "00:04", text: "文稿自动对齐" },
        { time: "00:08", text: "会议纪要成稿" },
      ],
    },
    more: {
      eyebrow: "更多细节",
      title: "顺应你的每一个输入习惯",
      subtitle: "默认安静克制，需要时每一项都足够趁手。",
      points: [
        "内置说吧输入法（Win Beta）：屏幕热词与 Tab 续写",
        "按软件自动切换听写方案与风格",
        "全局热词与本地规则确定性兜底",
        "密码框自动静默，密钥本机加密",
      ],
      imeBadge: "说吧输入法 · Win Beta",
      imePrefix: "正在整理 ",
      imePinyin: "shuoba",
      imeCommitted: "说吧 2.0 发布清单",
      imeGhost: " 2.0 发布清单",
      imeHotwordTag: "屏幕词",
      imeCandidates: ["说吧", "说罢", "硕巴"],
      profiles: [
        { app: "微信 / 飞书", mode: "轻度口语 · 去句号" },
        { app: "VS Code", mode: "技术词条 · 保留大小写" },
        { app: "文档 / 邮件", mode: "深度书面 · 自动分段" },
      ],
    },
    download: {
      eyebrow: "免费开源 · 永久零订阅",
      title: "打开，就能说",
      subtitle: "国内高速镜像与 GitHub 双源，应用内自动检查更新。",
      winName: "Windows",
      winMeta: "x64 安装包",
      macArmName: "macOS · M 芯片",
      macArmMeta: "Apple Silicon · 15.5+",
      macIntelName: "macOS · Intel",
      macIntelMeta: "x64 · 15.5+",
      mirrorBtn: "高速下载",
      githubLink: "GitHub 备用",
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
    docTitle: "SayIt — Speak, and it's written",
    navDownload: "Download",
    navExplore: "Explore",
    toggleToneLabel: "Toggle light or dark mode",
    toggleLangLabel: "切换到中文",
    scrollHint: "Scroll",
    sceneLabels: [
      "Dictate",
      "Models",
      "Assistant",
      "Subtitles",
      "Workflows",
      "Download",
    ],
    hero: {
      eyebrow: "Windows & macOS · Free & Open Source",
      title: "Speak, and it's written",
      subtitle: "Your desktop voice workbench—instant offline dictation & polish.",
      points: [
        "Strips fillers & fixes screen terms automatically",
        "Exclusive local models or any cloud provider",
        "Native overlays, light in your tray",
      ],
      downloadWin: "Download for Windows",
      downloadMac: "Download for macOS",
      demo: {
        placeholder: "Any app text field…",
        keyLabel: "CapsLock",
        contextTag: "On screen · SayIt 2.0",
        rawSay: "Um so, let's uh meet at three-ish for the say it checklist",
        polishParts: [
          { from: "Um so, ", slot: 1 },
          "let's ",
          { from: "uh ", slot: 2 },
          "meet at ",
          { from: "three-ish ", to: "3 PM ", slot: 3 },
          "for the ",
          { from: "say it ", to: "SayIt 2.0 ", slot: 4 },
          "checklist.",
        ],
        finalText: "Let's meet at 3 PM for the SayIt 2.0 checklist.",
        steps: ["Hold Key", "Transcribe", "Polish", "Insert"],
      },
    },
    models: {
      eyebrow: "Exclusive Models",
      title: "Tuned for dictation. Fast offline.",
      subtitle: "Our SayIt-Polish family cleans prose faithfully—never hallucinating.",
      points: [
        "1.7B / 4B / 9B matched to your hardware",
        "Faithful code terms & bilingual phrasing",
        "One-click Cohere 2 & Qwen3-ASR offline",
      ],
      asrLabel: "Local ASR",
      polishLabel: "SayIt-Polish Exclusive",
      tiers: [
        { name: "SayIt-Polish 1.7B", tag: "Light", vram: "4 GB+ · 1.17 GB", speedPct: 96 },
        { name: "SayIt-Polish 4B", tag: "Best", vram: "6 GB+ · 2.52 GB", speedPct: 82, recommended: true },
        { name: "SayIt-Polish 9B", tag: "Pro", vram: "8 GB+ · 5.29 GB", speedPct: 68 },
      ],
      ecosystem: ["Cohere 2", "Qwen3-ASR", "Fun-ASR", "SenseVoice", "Cloud APIs", ".sayit Plugins"],
    },
    triggers: {
      eyebrow: "Effortless Flow",
      title: "Hands off the keyboard. Rewrite in place.",
      subtitle: "Shake to summon, rewrite selections, or ask your screen.",
      points: [
        "Shake mouse or rapid-click any input field",
        "Highlight text and speak to rewrite in place",
        "Reads active window for instant native answers",
      ],
      orbResult: "Sending the updated design draft tomorrow morning.",
      editOld: "this plan looks kinda ok to me, take a look",
      editNew: "The proposal looks solid. Ready for your review.",
      editSay: "Make it more formal",
      askSay: "What does this block do?",
      askAnswerLabel: "Native Answer",
      askAnswer: "Parses config lines and skips blanks.",
    },
    media: {
      eyebrow: "Subtitles & Meetings",
      title: "See every word. Keep every meeting.",
      subtitle: "Loopback bilingual captions, meeting notes, and aligned SRTs.",
      points: [
        "System audio straight to desktop bar or OBS",
        "Dual-track meeting capture & summaries",
        "10ms timestamps & one-click script alignment",
      ],
      liveTag: "LIVE · System Audio",
      targetTag: "Desktop / OBS",
      lines: [
        {
          top: "SayIt runs offline ASR and exclusive polish models locally.",
          bottom: "「说吧！」支持全本地语音识别与独家听写整理。",
        },
        {
          top: "Capture system audio directly without using speakers.",
          bottom: "直接内录电脑播放声，无需外放拾音。",
        },
        {
          top: "Push transparent bilingual subtitles straight to OBS.",
          bottom: "一键推送透明双语字幕到桌面或 OBS。",
        },
      ],
      cues: [
        { time: "00:00", text: "10ms timestamps" },
        { time: "00:04", text: "Script alignment" },
        { time: "00:08", text: "Meeting notes" },
      ],
    },
    more: {
      eyebrow: "Thoughtful Details",
      title: "Adapts to every app you write in",
      subtitle: "Quiet by default, deeply capable when you need it.",
      points: [
        "Built-in SayIt IME (Win Beta) with Tab completion",
        "Per-app dictation profiles switch automatically",
        "Global hotwords & deterministic local rules",
        "Password fields auto-blocked, keys encrypted locally",
      ],
      imeBadge: "SayIt IME · Win Beta",
      imePrefix: "Drafting ",
      imePinyin: "shuoba",
      imeCommitted: "SayIt 2.0 release checklist",
      imeGhost: " 2.0 release checklist",
      imeHotwordTag: "Screen",
      imeCandidates: ["SayIt", "say it", "said"],
      profiles: [
        { app: "Slack / WeChat", mode: "Light · Casual" },
        { app: "VS Code", mode: "Dev · Exact Casing" },
        { app: "Docs / Mail", mode: "Prose · Formal" },
      ],
    },
    download: {
      eyebrow: "Free & Open Source · Zero Subscription",
      title: "Open and speak",
      subtitle: "Dual-mirror downloads with built-in auto-updates.",
      winName: "Windows",
      winMeta: "x64 Installer",
      macArmName: "macOS · Apple Silicon",
      macArmMeta: "arm64 · 15.5+",
      macIntelName: "macOS · Intel",
      macIntelMeta: "x64 · 15.5+",
      mirrorBtn: "Download",
      githubLink: "GitHub Mirror",
      macosNoteSummary: "macOS first-launch note",
      macosNoteText: "Open-source ad-hoc build. If blocked, run in Terminal:",
      copy: "Copy",
      copied: "Copied",
      footerLicense: "GPL-3.0 License",
      footerChangelog: "Changelog",
      footerPlugins: "Plugin Spec",
    },
  },
};
