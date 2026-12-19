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
  tagline: string;
  docTitle: string;
  backHome: string;
  backHomeShort: string;
  backHomeLabel: string;
  bilibiliLabel: string;
  heroBadgeLabel: string;
  heroBadgeCta: string;
  toggleToneLabel: string;
  toggleLangLabel: string;
  heroCtaWin: string;
  heroCtaMac: string;
  navTabs: readonly [string, string, string, string, string, string, string, string, string];
  slides: readonly [
    SlideInfo,
    SlideInfo,
    SlideInfo,
    SlideInfo,
    SlideInfo,
    SlideInfo,
    SlideInfo,
    SlideInfo,
    SlideInfo,
  ];
  heroDemo: {
    keyLabel: string;
    polishParts: readonly PolishPart[];
    finalText: string;
  };
  modelsDemo: {
    asrTitle: string;
    asrSub: string;
    polishTitle: string;
    polishSub: string;
    asrModels: readonly { name: string; tag: string }[];
    polishTiers: readonly {
      name: string;
      tag: string;
      vram: string;
      speedPct: number;
      recommended?: boolean;
    }[];
  };
  speedDemo: {
    shortTitle: string;
    shortBadge: string;
    longTitle: string;
    longBadge: string;
  };
  onlineDemo: {
    providers: readonly { id: string; name: string }[];
    customNote: string;
    skillCta: string;
    skillModal: {
      title: string;
      summary: string;
      downloadBtn: string;
      specLink: string;
      agentTipTitle: string;
      agentTipBody: string;
      closeLabel: string;
    };
  };
  featureDemos: {
    keyLabel: string;
    shakeOutput: string;
    editOld: string;
    editNew: string;
    editSay: string;
    askSay: string;
    askLabel: string;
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
  downloadDemo: {
    winName: string;
    winMeta: string;
    macArmName: string;
    macArmMeta: string;
    mirrorBtn: string;
    githubLink: string;
  };
}

export const MESSAGES: Record<Locale, SiteMessages> = {
  zh: {
    brand: "说吧!",
    tagline: "不止语音输入，更是全能 AI 语音工具",
    docTitle: "说吧! — 不止语音输入，更是全能 AI 语音工具",
    backHome: "返回主页",
    backHomeShort: "返回主页",
    backHomeLabel: "返回痕继痕迹主页",
    bilibiliLabel: "哔哩哔哩主页",
    heroBadgeLabel: "开源免费",
    heroBadgeCta: "点个 Star",
    toggleToneLabel: "切换明暗色调",
    toggleLangLabel: "Switch to English",
    heroCtaWin: "下载 Windows 版",
    heroCtaMac: "下载 macOS 版",
    navTabs: ["听写润色", "本地模型", "极速响应", "在线模型", "悬浮球", "选区改写", "智能助手", "字幕校对", "免费下载"],
    slides: [
      {
        title: "说了，就写好了",
        subtitle: "不止语音输入，更是全能 AI 语音工具，听写润色、智能助手、字幕生成，超多功能一站搞定",
      },
      {
        title: "本地识别，独家微调润色",
        subtitle: "内置多款离线语音模型与专属微调的 SayIt-Polish 润色模型，完全断网可用",
      },
      {
        title: "边说边整理，松手即落字",
        subtitle: "使用本地润色模型，识别与润色同步推进，比在线润色更快，短句说完即出",
      },
      {
        title: "同样支持主流在线模型",
        subtitle: "按需接入主流云端语音与大模型，兼容自定义接口，还可通过插件自由扩展",
      },
      {
        title: "晃动鼠标，呼出悬浮球",
        subtitle: "不碰键盘也能随时开口，晃一下鼠标呼出悬浮球，说完直接上屏",
      },
      {
        title: "选中文字，开口就能改",
        subtitle: "框选任意段落直接说出修改要求，润色、精简或翻译原地替换",
      },
      {
        title: "随行智能助手，开口即答",
        subtitle: "自动读懂当前窗口与屏幕内容，随时开口提问，答案以原生浮窗贴近呈现",
      },
      {
        title: "字幕生成与波形校对",
        subtitle: "导入音视频自动生成时间轴字幕，支持波形对齐、逐句校对与导出 SRT",
      },
      {
        title: "打开，就能说",
        subtitle: "免费开源，支持 Windows 与 Apple 芯片 Mac，内置自动更新",
      },
    ],
    heroDemo: {
      keyLabel: "CapsLock",
      polishParts: [
        { from: "嗯那个，", slot: 1 },
        "明天下午",
        { from: "呃", slot: 2 },
        "三点",
        { from: "左右开个会", to: "开会", slot: 3 },
        "，对一下",
        { from: "说八", to: "「说吧!」", slot: 4 },
        "清单",
      ],
      finalText: "明天下午三点开会，对一下「说吧!」清单",
    },
    modelsDemo: {
      asrTitle: "本地语音识别",
      asrSub: "多款离线模型按需选用",
      polishTitle: "独家微调润色",
      polishSub: "基于通义千问 Qwen 微调",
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
    speedDemo: {
      shortTitle: "日常短句",
      shortBadge: "说完即出",
      longTitle: "长段口述",
      longBadge: "片刻成文",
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
      customNote: "兼容 OpenAI 接口，支持通过 .sayit 插件自由扩展",
      skillCta: "获取插件开发 Skill",
      skillModal: {
        title: "插件开发 Skill",
        summary: "包含 API v5 接口规范、连接器模板与一键校验签名脚本，轻松适配任意在线服务",
        downloadBtn: "下载 Skill 包",
        specLink: "接口规范",
        agentTipTitle: "怎么用",
        agentTipBody: "下载后直接发给你的 AI Agent（Antigravity / Codex / Claude Code 等），让它帮你安装并适配想用的服务",
        closeLabel: "关闭弹窗",
      },
    },
    featureDemos: {
      keyLabel: "CapsLock",
      shakeOutput: "下午三点开会，记得带周报",
      editOld: "这个方案我觉得还行吧，你看看",
      editNew: "该方案整体可行，请您审阅",
      editSay: "改得正式一点",
      askSay: "这段代码在做什么？",
      askLabel: "回答",
      askAnswer: "按行读取配置，跳过空行",
    },
    subtitleDemo: {
      fileLabel: "product_demo.mp4",
      exportLabel: "导出 SRT",
      cues: [
        {
          time: "00:01.20",
          before: "欢迎体验",
          wrong: "说八",
          fixed: "「说吧!」",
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
    downloadDemo: {
      winName: "Windows",
      winMeta: "Windows 10 / 11",
      macArmName: "macOS",
      macArmMeta: "Apple 芯片",
      mirrorBtn: "高速下载",
      githubLink: "GitHub 备用",
    },
  },
  en: {
    brand: "SayIt",
    tagline: "More Than Voice Typing — All-in-One AI Voice Tool",
    docTitle: "SayIt — More Than Voice Typing, All-in-One AI Voice Tool",
    backHome: "Back to Home",
    backHomeShort: "Home",
    backHomeLabel: "Back to henjihenji.com",
    bilibiliLabel: "Bilibili Profile",
    heroBadgeLabel: "Open Source & Free",
    heroBadgeCta: "Star on GitHub",
    toggleToneLabel: "Toggle light or dark mode",
    toggleLangLabel: "切换到中文",
    heroCtaWin: "Download for Windows",
    heroCtaMac: "Download for macOS",
    navTabs: ["Dictation", "Local AI", "Speed", "Cloud AI", "Orb", "Rewrite", "Assistant", "Subtitles", "Download"],
    slides: [
      {
        title: "Speak, and it's written",
        subtitle: "More than voice typing — an all-in-one AI voice tool for dictation, polishing, AI assistant, subtitles & more",
      },
      {
        title: "Local ASR & Custom Polish",
        subtitle: "Offline speech models paired with SayIt-Polish fine-tuned on Qwen",
      },
      {
        title: "Polished as You Speak",
        subtitle: "With our local polish model, polishing runs alongside recognition—faster than cloud LLMs",
      },
      {
        title: "Works with Cloud Models Too",
        subtitle: "Connect leading cloud speech and LLM services, custom endpoints, or plugins",
      },
      {
        title: "Shake Mouse for Floating Orb",
        subtitle: "Hands-free dictation anywhere—shake your mouse to summon the orb and speak",
      },
      {
        title: "Select Text, Rewrite by Voice",
        subtitle: "Highlight any passage and say how to polish, shorten, or translate it in place",
      },
      {
        title: "Your Screen-Aware AI Assistant",
        subtitle: "Reads your active window so you can ask aloud and get answers in a native floating card",
      },
      {
        title: "Subtitle Generation & Proofing",
        subtitle: "Import audio or video for aligned captions, waveform proofing, and SRT export",
      },
      {
        title: "Open and speak",
        subtitle: "Free and open source for Windows and Apple Silicon Mac",
      },
    ],
    heroDemo: {
      keyLabel: "CapsLock",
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
      asrSub: "Multiple offline engines",
      polishTitle: "Fine-Tuned Polish",
      polishSub: "Fine-tuned on Qwen",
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
    speedDemo: {
      shortTitle: "Short Sentence",
      shortBadge: "Instant",
      longTitle: "Long Paragraph",
      longBadge: "Moments Later",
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
      customNote: "Supports OpenAI-compatible endpoints and .sayit plugins",
      skillCta: "Get Plugin Skill",
      skillModal: {
        title: "Plugin Builder Skill",
        summary: "Includes API v5 specs, starter templates, and automated validation & signing scripts",
        downloadBtn: "Download Skill ZIP",
        specLink: "API Spec",
        agentTipTitle: "How to use",
        agentTipBody: "Send the downloaded ZIP directly to your AI Agent (Antigravity / Codex / Claude Code) and ask it to install and adapt any service for you",
        closeLabel: "Close dialog",
      },
    },
    featureDemos: {
      keyLabel: "CapsLock",
      shakeOutput: "Meeting at 3 PM, bring the weekly report",
      editOld: "this plan looks kinda ok to me, take a look",
      editNew: "The proposal looks solid and ready for review",
      editSay: "Make it more formal",
      askSay: "What does this block do?",
      askLabel: "Answer",
      askAnswer: "Reads config lines and skips blanks",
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
    downloadDemo: {
      winName: "Windows",
      winMeta: "Windows 10 / 11",
      macArmName: "macOS",
      macArmMeta: "Apple Silicon",
      mirrorBtn: "Download",
      githubLink: "GitHub Mirror",
    },
  },
};
