export type Locale = "zh" | "en";

export type PolishPart =
  | string
  | {
      from: string;
      to?: string;
      slot: 1 | 2 | 3 | 4;
    };

export interface SlideInfo {
  eyebrow: string;
  title: string;
  subtitle: string;
  specs: readonly [string, string, string];
  stageStatus: string;
  stageTag: string;
}

export interface SiteMessages {
  brand: string;
  docTitle: string;
  navDownload: string;
  toggleToneLabel: string;
  toggleLangLabel: string;
  scrollHint: string;
  heroCtaWin: string;
  heroCtaMac: string;
  heroCtaSecondary: string;
  bottomMetrics: readonly [
    { value: string; label: string },
    { value: string; label: string },
    { value: string; label: string },
  ];
  slides: readonly [SlideInfo, SlideInfo, SlideInfo, SlideInfo, SlideInfo, SlideInfo];
  heroDemo: {
    placeholder: string;
    keyLabel: string;
    contextTag: string;
    rawSay: string;
    polishParts: readonly PolishPart[];
    finalText: string;
    steps: readonly [string, string, string, string];
  };
  modelsDemo: {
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
  triggersDemo: {
    orbResult: string;
    editOld: string;
    editNew: string;
    editSay: string;
    askSay: string;
    askAnswerLabel: string;
    askAnswer: string;
  };
  mediaDemo: {
    liveTag: string;
    targetTag: string;
    lines: readonly { top: string; bottom: string }[];
    cues: readonly { time: string; text: string }[];
  };
  moreDemo: {
    imeBadge: string;
    imePrefix: string;
    imePinyin: string;
    imeCommitted: string;
    imeGhost: string;
    imeHotwordTag: string;
    imeCandidates: readonly [string, string, string];
    profiles: readonly { app: string; mode: string }[];
  };
  downloadDemo: {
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
  };
}

export const MESSAGES: Record<Locale, SiteMessages> = {
  zh: {
    brand: "说吧！",
    docTitle: "说吧！ — 说了，就写好了",
    navDownload: "免费下载",
    toggleToneLabel: "切换明暗色调",
    toggleLangLabel: "Switch to English",
    scrollHint: "滚轮切换",
    heroCtaWin: "下载 Windows 版",
    heroCtaMac: "下载 macOS 版",
    heroCtaSecondary: "全部平台",
    bottomMetrics: [
      { value: "100%", label: "离线可用" },
      { value: "60 fps", label: "原生悬浮窗" },
      { value: "GPL-3.0", label: "免费开源" },
    ],
    slides: [
      {
        eyebrow: "Windows & macOS",
        title: "说了，就写好了",
        subtitle: "按一下说话，出口直接成章。断网也能秒级听写润色。",
        specs: ["去口误 · 顺句式 · 屏幕纠错", "本地离线与云端自由切换", "无痕上屏，退居托盘"],
        stageStatus: "按键 → 识别 → 润色 → 上屏",
        stageTag: "LIVE DEMO",
      },
      {
        eyebrow: "独家模型",
        title: "专为听写微调",
        subtitle: "自研 SayIt-Polish 系列，只顺文字，绝不瞎编。",
        specs: ["1.7B / 4B / 9B 三档显存", "中英混说与术语忠实保留", "Cohere 2 · Qwen3-ASR 一键离线"],
        stageStatus: "SayIt-Polish 本地推理",
        stageTag: "OFFLINE",
      },
      {
        eyebrow: "唤起与助手",
        title: "抬手即说，选中即改",
        subtitle: "晃鼠唤球、选区改写、看屏问答，不碰键盘也能用。",
        specs: ["晃动鼠标或连击唤出悬浮球", "选中文字一句话原地改写", "读取当前窗口浮窗作答"],
        stageStatus: "悬浮球 · 选区编辑 · 看屏问答",
        stageTag: "ASSISTANT",
      },
      {
        eyebrow: "字幕与会议",
        title: "听得见的，都留得下",
        subtitle: "系统内录双语字幕、双轨会议纪要与波形对齐。",
        specs: ["内录系统声直出桌面与 OBS", "双轨会议录制自动出纪要", "10ms 时间轴与文稿对齐"],
        stageStatus: "实时双语字幕 · 波形时间轴",
        stageTag: "SUBTITLES",
      },
      {
        eyebrow: "更多能力",
        title: "顺应每个输入场景",
        subtitle: "内置说吧输入法与按软件听写方案，隐私默认守护。",
        specs: ["说吧输入法（Win Beta）Tab 续写", "按前台软件自动切换风格", "密码框静默 · 密钥本机加密"],
        stageStatus: "说吧输入法 · 自动方案切换",
        stageTag: "WORKFLOW",
      },
      {
        eyebrow: "免费开源 · 零订阅",
        title: "打开，就能说",
        subtitle: "国内镜像加速与自动检查更新，装上就能直接用。",
        specs: ["GitHub 开源仓库", "版本更新日志", ".sayit 插件开发规范"],
        stageStatus: "CNB 国内加速 · GitHub 双源",
        stageTag: "DOWNLOAD",
      },
    ],
    heroDemo: {
      placeholder: "任意软件输入框…",
      keyLabel: "CapsLock",
      contextTag: "屏幕词 · 说吧！2.0",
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
    modelsDemo: {
      asrLabel: "本地语音识别",
      polishLabel: "SayIt-Polish 独家整理",
      tiers: [
        { name: "SayIt-Polish 1.7B", tag: "轻量", vram: "4 GB+ · 1.17 GB", speedPct: 96 },
        { name: "SayIt-Polish 4B", tag: "推荐", vram: "6 GB+ · 2.52 GB", speedPct: 82, recommended: true },
        { name: "SayIt-Polish 9B", tag: "旗舰", vram: "8 GB+ · 5.29 GB", speedPct: 68 },
      ],
      ecosystem: ["Cohere 2", "Qwen3-ASR", "Fun-ASR", "SenseVoice", ".sayit 插件"],
    },
    triggersDemo: {
      orbResult: "明天上午把设计稿发你确认",
      editOld: "这个方案我觉得还行吧，你看看",
      editNew: "该方案整体可行，请您审阅。",
      editSay: "改得正式一点",
      askSay: "这段代码在做什么？",
      askAnswerLabel: "原生回答",
      askAnswer: "按行读取配置，跳过空行。",
    },
    mediaDemo: {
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
    moreDemo: {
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
    downloadDemo: {
      winName: "Windows",
      winMeta: "x64 安装包",
      macArmName: "macOS · M 芯片",
      macArmMeta: "arm64 · 15.5+",
      macIntelName: "macOS · Intel",
      macIntelMeta: "x64 · 15.5+",
      mirrorBtn: "高速下载",
      githubLink: "GitHub 备用",
      macosNoteSummary: "macOS 首次打开提示",
      macosNoteText: "开源免费无付费证书，若系统拦截请执行：",
      copy: "复制",
      copied: "已复制",
    },
  },
  en: {
    brand: "SayIt",
    docTitle: "SayIt — Speak, and it's written",
    navDownload: "Download",
    toggleToneLabel: "Toggle light or dark mode",
    toggleLangLabel: "切换到中文",
    scrollHint: "Scroll",
    heroCtaWin: "Download for Windows",
    heroCtaMac: "Download for macOS",
    heroCtaSecondary: "All platforms",
    bottomMetrics: [
      { value: "100%", label: "Offline Ready" },
      { value: "60 fps", label: "Native Overlay" },
      { value: "GPL-3.0", label: "Open Source" },
    ],
    slides: [
      {
        eyebrow: "Windows & macOS",
        title: "Speak, and it's written",
        subtitle: "Press once and land clean prose—even completely offline.",
        specs: ["Strips fillers & fixes screen terms", "Local offline or any cloud model", "Clean cursor paste, light in tray"],
        stageStatus: "Hold → Transcribe → Polish → Insert",
        stageTag: "LIVE DEMO",
      },
      {
        eyebrow: "Exclusive Models",
        title: "Tuned for dictation",
        subtitle: "Our SayIt-Polish family cleans speech faithfully—zero hallucination.",
        specs: ["1.7B / 4B / 9B for every GPU", "Preserves code terms & bilingual speech", "One-click Cohere 2 & Qwen3-ASR"],
        stageStatus: "SayIt-Polish Local Engine",
        stageTag: "OFFLINE",
      },
      {
        eyebrow: "Triggers & Assistant",
        title: "Shake to speak. Select to rewrite.",
        subtitle: "Floating orb, in-place rewrite, and screen-aware Q&A.",
        specs: ["Shake mouse or rapid-click to summon", "Highlight text and speak to rewrite", "Reads active window for native answers"],
        stageStatus: "Orb · Selection Edit · Screen Q&A",
        stageTag: "ASSISTANT",
      },
      {
        eyebrow: "Subtitles & Meetings",
        title: "See every word. Keep every note.",
        subtitle: "System-audio captions, meeting summaries, and aligned SRTs.",
        specs: ["Loopback captions to desktop or OBS", "Dual-track meeting capture & notes", "10ms timestamps & script alignment"],
        stageStatus: "Live Bilingual Captions · Waveform",
        stageTag: "SUBTITLES",
      },
      {
        eyebrow: "Workflows",
        title: "Adapts to every app",
        subtitle: "Built-in AI IME, per-app profiles, and privacy by default.",
        specs: ["SayIt IME (Win Beta) Tab completion", "Auto-switch profiles by active app", "Password-safe · local encrypted vault"],
        stageStatus: "SayIt IME · Auto Profiles",
        stageTag: "WORKFLOW",
      },
      {
        eyebrow: "Free & Open Source",
        title: "Open and speak",
        subtitle: "Fast mirror downloads with built-in auto-updates.",
        specs: ["GitHub Repository", "Release Changelog", ".sayit Plugin Spec"],
        stageStatus: "Fast Mirror · GitHub Releases",
        stageTag: "DOWNLOAD",
      },
    ],
    heroDemo: {
      placeholder: "Any app text field…",
      keyLabel: "CapsLock",
      contextTag: "Screen · SayIt 2.0",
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
    modelsDemo: {
      asrLabel: "Local ASR",
      polishLabel: "SayIt-Polish Exclusive",
      tiers: [
        { name: "SayIt-Polish 1.7B", tag: "Light", vram: "4 GB+ · 1.17 GB", speedPct: 96 },
        { name: "SayIt-Polish 4B", tag: "Best", vram: "6 GB+ · 2.52 GB", speedPct: 82, recommended: true },
        { name: "SayIt-Polish 9B", tag: "Pro", vram: "8 GB+ · 5.29 GB", speedPct: 68 },
      ],
      ecosystem: ["Cohere 2", "Qwen3-ASR", "Fun-ASR", "SenseVoice", ".sayit Plugins"],
    },
    triggersDemo: {
      orbResult: "Sending the updated design draft tomorrow morning.",
      editOld: "this plan looks kinda ok to me, take a look",
      editNew: "The proposal looks solid. Ready for your review.",
      editSay: "Make it more formal",
      askSay: "What does this block do?",
      askAnswerLabel: "Native Answer",
      askAnswer: "Parses config lines and skips blanks.",
    },
    mediaDemo: {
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
    moreDemo: {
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
    downloadDemo: {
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
    },
  },
};
