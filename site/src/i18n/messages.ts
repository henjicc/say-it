export type Locale = "zh" | "en";

export type PolishPart =
  | string
  | {
      from: string;
      to?: string;
      slot: 1 | 2 | 3 | 4;
    };

export interface SlideInfo {
  title: string;
  subtitle: string;
}

export interface SiteMessages {
  brand: string;
  docTitle: string;
  navDownload: string;
  toggleToneLabel: string;
  toggleLangLabel: string;
  heroCtaWin: string;
  heroCtaMac: string;
  heroCtaSecondary: string;
  navTabs: readonly [string, string, string, string, string, string, string];
  slides: readonly [
    SlideInfo,
    SlideInfo,
    SlideInfo,
    SlideInfo,
    SlideInfo,
    SlideInfo,
    SlideInfo,
  ];
  heroDemo: {
    placeholder: string;
    keyLabel: string;
    rawSay: string;
    polishParts: readonly PolishPart[];
    finalText: string;
  };
  modelsDemo: {
    asrTitle: string;
    polishTitle: string;
    asrModels: readonly { name: string; tag: string }[];
    polishTiers: readonly {
      name: string;
      tag: string;
      vram: string;
      speedPct: number;
      recommended?: boolean;
    }[];
  };
  onlineDemo: {
    providers: readonly { id: string; name: string }[];
    customNote: string;
  };
  triggersDemo: {
    orbResult: string;
    editOld: string;
    editNew: string;
    editSay: string;
    askSay: string;
    askAnswer: string;
  };
  subtitleDemo: {
    fileLabel: string;
    exportLabel: string;
    cues: readonly {
      time: string;
      before: string;
      wrong?: string;
      fixed?: string;
      after?: string;
    }[];
  };
  moreDemo: {
    imePrefix: string;
    imePinyin: string;
    imeCommitted: string;
    imeGhost: string;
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
  };
}

export const MESSAGES: Record<Locale, SiteMessages> = {
  zh: {
    brand: "说吧！",
    docTitle: "说吧！ — 说了，就写好了",
    navDownload: "免费下载",
    toggleToneLabel: "切换明暗色调",
    toggleLangLabel: "Switch to English",
    heroCtaWin: "下载 Windows 版",
    heroCtaMac: "下载 macOS 版",
    heroCtaSecondary: "全部平台",
    navTabs: ["听写润色", "本地模型", "在线模型", "悬浮球", "字幕校对", "更多能力", "免费下载"],
    slides: [
      {
        title: "说了，就写好了",
        subtitle: "按下快捷键开口说话，自动去口误、顺句式，断网也能秒级出字",
      },
      {
        title: "本地语音模型，配独家微调润色",
        subtitle: "内置多款离线语音识别模型与自研 SayIt-Polish 润色模型，完全断网可用",
      },
      {
        title: "同样支持主流在线模型",
        subtitle: "按需接入云端语音与大模型服务，自带密钥直连，还支持插件自由扩展",
      },
      {
        title: "晃动鼠标，呼出悬浮球",
        subtitle: "不碰键盘也能随时听写，选中文字还能一句话原地改写、看屏问答",
      },
      {
        title: "字幕生成与校对，一气呵成",
        subtitle: "导入音视频自动生成时间轴字幕，支持波形对齐、逐句校对与一键导出 SRT",
      },
      {
        title: "顺应每个输入场景",
        subtitle: "内置说吧输入法支持 Tab 续写，按前台软件自动切换专属听写风格",
      },
      {
        title: "打开，就能说",
        subtitle: "免费开源，支持 Windows 与 macOS，内置自动检查更新",
      },
    ],
    heroDemo: {
      placeholder: "任意软件输入框",
      keyLabel: "CapsLock",
      rawSay: "嗯那个，明天下午呃三点左右开个会，对一下说八清单",
      polishParts: [
        { from: "嗯那个，", slot: 1 },
        "明天下午",
        { from: "呃", slot: 2 },
        "三点",
        { from: "左右开个会", to: "开会", slot: 3 },
        "，对一下",
        { from: "说八", to: "「说吧！」", slot: 4 },
        "清单",
      ],
      finalText: "明天下午三点开会，对一下「说吧！」清单",
    },
    modelsDemo: {
      asrTitle: "本地语音识别",
      polishTitle: "独家微调润色",
      asrModels: [
        { name: "Cohere 2", tag: "词级时间轴" },
        { name: "Qwen3-ASR", tag: "中英高精度" },
        { name: "Fun-ASR", tag: "轻量极速" },
        { name: "SenseVoice", tag: "低配流畅" },
      ],
      polishTiers: [
        { name: "SayIt-Polish 1.7B", tag: "轻量", vram: "4 GB+", speedPct: 95 },
        { name: "SayIt-Polish 4B", tag: "推荐", vram: "6 GB+", speedPct: 82, recommended: true },
        { name: "SayIt-Polish 9B", tag: "旗舰", vram: "8 GB+", speedPct: 68 },
      ],
    },
    onlineDemo: {
      providers: [
        { id: "dashscope", name: "阿里云百炼" },
        { id: "volcengine", name: "火山引擎" },
        { id: "openai", name: "OpenAI" },
        { id: "anthropic", name: "Anthropic" },
        { id: "gemini", name: "Gemini" },
        { id: "deepseek", name: "DeepSeek" },
        { id: "kimi", name: "Kimi" },
        { id: "bigmodel", name: "智谱 GLM" },
        { id: "groq", name: "Groq" },
        { id: "minimax", name: "MiniMax" },
      ],
      customNote: "支持 OpenAI 兼容接口与 .sayit 插件扩展",
    },
    triggersDemo: {
      orbResult: "明天上午把设计稿发你确认",
      editOld: "这个方案我觉得还行吧，你看看",
      editNew: "该方案整体可行，请您审阅",
      editSay: "改得正式一点",
      askSay: "这段代码在做什么？",
      askAnswer: "按行读取配置并跳过空行",
    },
    subtitleDemo: {
      fileLabel: "product_demo.mp4",
      exportLabel: "导出 SRT",
      cues: [
        {
          time: "00:01.20",
          before: "欢迎体验",
          wrong: "说八",
          fixed: "「说吧！」",
          after: "桌面语音工作台",
        },
        {
          time: "00:05.40",
          before: "导入音视频即可自动生成精准时间轴",
        },
        {
          time: "00:09.10",
          before: "对照波形逐句校对并导出标准字幕",
        },
      ],
    },
    moreDemo: {
      imePrefix: "正在整理 ",
      imePinyin: "shuoba",
      imeCommitted: "说吧 2.0 发布清单",
      imeGhost: " 2.0 发布清单",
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
      macArmMeta: "arm64",
      macIntelName: "macOS · Intel",
      macIntelMeta: "x64",
      mirrorBtn: "高速下载",
      githubLink: "GitHub 备用",
    },
  },
  en: {
    brand: "SayIt",
    docTitle: "SayIt — Speak, and it's written",
    navDownload: "Download",
    toggleToneLabel: "Toggle light or dark mode",
    toggleLangLabel: "切换到中文",
    heroCtaWin: "Download for Windows",
    heroCtaMac: "Download for macOS",
    heroCtaSecondary: "All platforms",
    navTabs: ["Dictation", "Local AI", "Cloud AI", "Orb", "Subtitles", "Workflows", "Download"],
    slides: [
      {
        title: "Speak, and it's written",
        subtitle: "Press once to dictate and polish cleanly—even completely offline",
      },
      {
        title: "Local ASR meets custom polish models",
        subtitle: "Offline speech models paired with our fine-tuned SayIt-Polish family",
      },
      {
        title: "Works with leading cloud models too",
        subtitle: "Bring your own API key for cloud speech and LLMs, or extend via plugins",
      },
      {
        title: "Shake your mouse to summon the orb",
        subtitle: "Dictate hands-free, rewrite highlighted text in place, or ask about your screen",
      },
      {
        title: "Generate and proofread subtitles fast",
        subtitle: "Import audio or video for aligned captions, waveform proofreading, and SRT export",
      },
      {
        title: "Adapts to every app you type in",
        subtitle: "Built-in SayIt IME with Tab completion plus automatic per-app styles",
      },
      {
        title: "Open and speak",
        subtitle: "Free and open source for Windows and macOS with built-in auto-updates",
      },
    ],
    heroDemo: {
      placeholder: "Any app text field",
      keyLabel: "CapsLock",
      rawSay: "Um so, let's uh meet at three-ish for the say it checklist",
      polishParts: [
        { from: "Um so, ", slot: 1 },
        "let's ",
        { from: "uh ", slot: 2 },
        "meet at ",
        { from: "three-ish ", to: "3 PM ", slot: 3 },
        "for the ",
        { from: "say it ", to: "SayIt ", slot: 4 },
        "checklist",
      ],
      finalText: "Let's meet at 3 PM for the SayIt checklist",
    },
    modelsDemo: {
      asrTitle: "Local Speech Models",
      polishTitle: "Fine-Tuned Polish",
      asrModels: [
        { name: "Cohere 2", tag: "Word Timestamps" },
        { name: "Qwen3-ASR", tag: "High Accuracy" },
        { name: "Fun-ASR", tag: "Fast & Light" },
        { name: "SenseVoice", tag: "Low-End Friendly" },
      ],
      polishTiers: [
        { name: "SayIt-Polish 1.7B", tag: "Light", vram: "4 GB+", speedPct: 95 },
        { name: "SayIt-Polish 4B", tag: "Best", vram: "6 GB+", speedPct: 82, recommended: true },
        { name: "SayIt-Polish 9B", tag: "Pro", vram: "8 GB+", speedPct: 68 },
      ],
    },
    onlineDemo: {
      providers: [
        { id: "dashscope", name: "DashScope" },
        { id: "volcengine", name: "Volcengine" },
        { id: "openai", name: "OpenAI" },
        { id: "anthropic", name: "Anthropic" },
        { id: "gemini", name: "Gemini" },
        { id: "deepseek", name: "DeepSeek" },
        { id: "kimi", name: "Kimi" },
        { id: "bigmodel", name: "Zhipu GLM" },
        { id: "groq", name: "Groq" },
        { id: "minimax", name: "MiniMax" },
      ],
      customNote: "Supports OpenAI-compatible endpoints & .sayit plugins",
    },
    triggersDemo: {
      orbResult: "Sending the updated design draft tomorrow morning",
      editOld: "this plan looks kinda ok to me, take a look",
      editNew: "The proposal looks solid and ready for review",
      editSay: "Make it more formal",
      askSay: "What does this block do?",
      askAnswer: "Parses config lines and skips blanks",
    },
    subtitleDemo: {
      fileLabel: "product_demo.mp4",
      exportLabel: "Export SRT",
      cues: [
        {
          time: "00:01.20",
          before: "Welcome to ",
          wrong: "say it",
          fixed: "SayIt",
          after: " desktop workbench",
        },
        {
          time: "00:05.40",
          before: "Generate synced timelines from any media file",
        },
        {
          time: "00:09.10",
          before: "Proofread along the waveform and export SRT",
        },
      ],
    },
    moreDemo: {
      imePrefix: "Drafting ",
      imePinyin: "shuoba",
      imeCommitted: "SayIt 2.0 release checklist",
      imeGhost: " 2.0 release checklist",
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
      macArmMeta: "arm64",
      macIntelName: "macOS · Intel",
      macIntelMeta: "x64",
      mirrorBtn: "Download",
      githubLink: "GitHub Mirror",
    },
  },
};
