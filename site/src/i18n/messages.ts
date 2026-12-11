export type Locale = "zh" | "en";

export type PolishPart =
  | string
  | {
      from: string;
      to?: string;
      slot: 1 | 2 | 3 | 4;
    };

export interface BulletItem {
  title: string;
  desc: string;
}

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
    badge: string;
    title: string;
    subtitle: string;
    highlights: readonly BulletItem[];
    downloadWin: string;
    downloadMac: string;
    demo: {
      keyLabel: string;
      contextPrefix: string;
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
    points: readonly BulletItem[];
    asrEngineLabel: string;
    asrEngineSub: string;
    polishEngineLabel: string;
    polishEngineSub: string;
    tiers: readonly {
      name: string;
      badge: string;
      vram: string;
      desc: string;
      speedPct: number;
      recommended?: boolean;
    }[];
    ecosystemLabel: string;
    ecosystemChips: readonly string[];
  };
  triggers: {
    eyebrow: string;
    title: string;
    subtitle: string;
    points: readonly BulletItem[];
    orbTag: string;
    orbResult: string;
    editTag: string;
    editOld: string;
    editNew: string;
    editSay: string;
    askTag: string;
    askSay: string;
    askAnswerLabel: string;
    askAnswer: string;
  };
  media: {
    eyebrow: string;
    title: string;
    subtitle: string;
    points: readonly BulletItem[];
    liveTag: string;
    targetTag: string;
    lines: readonly { top: string; bottom: string }[];
    cues: readonly { time: string; text: string }[];
  };
  more: {
    eyebrow: string;
    title: string;
    subtitle: string;
    points: readonly BulletItem[];
    imeBadge: string;
    imeTitle: string;
    imePrefix: string;
    imePinyin: string;
    imeCommitted: string;
    imeGhost: string;
    imeHotwordTag: string;
    imeCandidates: readonly [string, string, string];
    profileTitle: string;
    profiles: readonly {
      app: string;
      mode: string;
      rule: string;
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
    navExplore: "浏览全部能力",
    toggleToneLabel: "切换明暗色调",
    toggleLangLabel: "Switch to English",
    scrollHint: "轻滑滚轮继续",
    sceneLabels: [
      "听写与润色",
      "独家模型",
      "唤起与助手",
      "字幕与转写",
      "输入法与进阶",
      "下载安装",
    ],
    hero: {
      badge: "Windows & macOS · 免费开源零订阅",
      title: "说了，就写好了",
      subtitle:
        "按一下说话，出口直接成章——全本地离线也能秒级听写润色，懂当前屏幕语境，关窗退居托盘低占用。",
      highlights: [
        { title: "听写与润色一步到位", desc: "自动删口水词、修改口、按屏幕词条回纠同音字" },
        { title: "本地离线 / 云端自由选", desc: "内置独家微调模型，也支持多家在线供应商与插件" },
        { title: "原生悬浮窗 · 无痕上屏", desc: "任意软件光标处直接写入，不污染系统剪贴板历史" },
      ],
      downloadWin: "下载 Windows 版",
      downloadMac: "下载 macOS 版",
      demo: {
        keyLabel: "CapsLock",
        contextPrefix: "已读屏幕",
        contextTag: "说吧！2.0",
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
        steps: ["按快捷键", "实时识别", "自动润色", "原位落字"],
      },
    },
    models: {
      eyebrow: "独家微调 · 全本地离线",
      title: "专为听写打造的独家模型",
      subtitle:
        "多阶段微调的自研 SayIt-Polish 系列，比通用大模型更快、更克制——只帮你把话说漂亮，绝不胡乱扩写。",
      points: [
        { title: "三档体量按硬件自动推荐", desc: "1.7B 轻快省显存，4B 日常首选，9B 长段复杂改口最稳" },
        { title: "懂语境、懂中英混说", desc: "结合屏幕文字与全局热词，精准保留代码术语与人名" },
        { title: "本地识别生态开箱即用", desc: "应用内一键下载 Cohere 2、Qwen3-ASR、Fun-ASR 与内置 OCR" },
      ],
      asrEngineLabel: "本地语音识别",
      asrEngineSub: "Cohere 2 · Qwen3-ASR · Vulkan / Metal",
      polishEngineLabel: "SayIt-Polish 独家整理",
      polishEngineSub: "独立推理进程 · 按句界分块 · 断网可用",
      tiers: [
        { name: "SayIt-Polish 1.7B", badge: "轻量", vram: "4 GB+ 显存 · 1.17 GB", desc: "极速响应，日常轻中度润色", speedPct: 96 },
        { name: "SayIt-Polish 4B", badge: "推荐", vram: "6 GB+ 显存 · 2.52 GB", desc: "口误纠错与长段整理均衡首选", speedPct: 82, recommended: true },
        { name: "SayIt-Polish 9B", badge: "旗舰", vram: "8 GB+ 显存 · 5.29 GB", desc: "复杂改口与长文忠实度拉满", speedPct: 68 },
      ],
      ecosystemLabel: "兼容生态",
      ecosystemChips: ["Cohere Transcribe 2", "Qwen3-ASR", "Fun-ASR-Nano", "SenseVoice", "百炼 / 火山", ".sayit 插件"],
    },
    triggers: {
      eyebrow: "多种唤起 · 语音助手",
      title: "不碰键盘也能说，选中就能改",
      subtitle:
        "除了全局快捷键，还能晃鼠唤球、输入框连击；选中任意文字直接口头改写，或对着当前屏幕开口提问。",
      points: [
        { title: "悬浮球 & 晃动鼠标", desc: "原生 60fps 悬浮球，左右一晃即现，也支持输入框左键快速连击" },
        { title: "选区改写 & 翻译输入", desc: "选中文字说「改正式一点」原地替换；无选区时直接改上次听写" },
        { title: "看屏问答 & 自动意图", desc: "读取当前窗口内容或截图浮窗作答，本地与在线大模型均支持意图路由" },
      ],
      orbTag: "晃动鼠标唤出悬浮球",
      orbResult: "明天上午把设计稿发你确认",
      editTag: "选区秒改",
      editOld: "这个方案我觉得还行吧，你看看",
      editNew: "该方案整体可行，请您审阅。",
      editSay: "改得正式一点",
      askTag: "看屏问答",
      askSay: "这段代码在做什么？",
      askAnswerLabel: "原生回答",
      askAnswer: "按行读取配置，跳过空行。",
    },
    media: {
      eyebrow: "字幕 · 会议 · 后期",
      title: "听得见的，都变成字幕与纪要",
      subtitle:
        "从外语视频、跨国会议到播客后期，实时双语字幕、双轨会议录制与波形字幕编辑器全套配齐。",
      points: [
        { title: "系统内录双语字幕", desc: "无需外放，直接内录电脑播放声输出原生置顶字幕条或 OBS 透明源" },
        { title: "会议双轨同步录制", desc: "同时录人声与系统声，停录自动转写并可一键生成结构化会议纪要" },
        { title: "波形编辑与文稿对齐", desc: "支持 10ms 词级时间轴、导入已有讲稿自动对齐与一键导出 SRT" },
      ],
      liveTag: "LIVE · 系统内录",
      targetTag: "桌面悬浮窗 / OBS 透明源",
      lines: [
        {
          top: "SayIt runs offline ASR and exclusive polish models locally.",
          bottom: "「说吧！」支持全本地语音识别与独家听写整理模型。",
        },
        {
          top: "Capture system audio directly without using speakers.",
          bottom: "直接内录电脑播放声，无需外放让麦克风拾音。",
        },
        {
          top: "Push transparent bilingual subtitles straight to OBS.",
          bottom: "一键推送透明双语字幕到桌面悬浮窗或 OBS 推流。",
        },
      ],
      cues: [
        { time: "00:00", text: "10ms 词级时间轴识别" },
        { time: "00:04", text: "已有讲稿一键自动对齐" },
        { time: "00:08", text: "会议双轨转写生成纪要" },
      ],
    },
    more: {
      eyebrow: "更多进阶能力",
      title: "为高频文字工作打磨每处细节",
      subtitle:
        "默认安静克制，打开即用；需要深度掌控时，从内置 AI 输入法到按软件独立方案一应俱全。",
      points: [
        { title: "说吧输入法（Windows Beta）", desc: "默认关闭按需开启：librime + 屏幕热词 + 0.6B 本地模型重排、Tab 续写与错拼纠错" },
        { title: "按软件独立听写方案", desc: "微信口语直出、写文档深度润色、IDE 保留代码术语，切换窗口自动生效" },
        { title: "全局热词与本地规则兜底", desc: "热词表按模型能力自动下发，本地查找替换在润色后确定性执行" },
        { title: "隐私与安全默认守护", desc: "密码框自动阻断历史记录与 OCR，密钥本地加密存放，插件沙箱隔离" },
      ],
      imeBadge: "Windows · Beta",
      imeTitle: "原生不抢焦点候选条 · Tab 续写",
      imePrefix: "正在整理",
      imePinyin: "shuoba",
      imeCommitted: "说吧 2.0 发布清单",
      imeGhost: " 2.0 发布清单",
      imeHotwordTag: "屏幕热词",
      imeCandidates: ["说吧", "说罢", "硕巴"],
      profileTitle: "按前台软件自动切换听写方案",
      profiles: [
        { app: "微信 / 飞书", mode: "轻度润色", rule: "保留自然口语，去掉句末句号" },
        { app: "VS Code", mode: "技术模式", rule: "优先屏幕代码词条，保留英文大小写" },
        { app: "文档 / 邮件", mode: "深度书面", rule: "自动分段重组，输出正式书面语" },
      ],
    },
    download: {
      eyebrow: "免费开源 · 永久零订阅",
      title: "打开，就能说",
      subtitle: "内置国内镜像加速与正式版 / 测试版双通道自动更新，装上就能直接用。",
      winName: "Windows",
      winMeta: "x64 安装包",
      macArmName: "macOS · M 芯片",
      macArmMeta: "Apple Silicon · 15.5+",
      macIntelName: "macOS · Intel",
      macIntelMeta: "x64 · 15.5+",
      mirrorBtn: "国内高速下载",
      githubLink: "GitHub 备用下载",
      macosNoteSummary: "macOS 首次打开提示（开源无付费证书）",
      macosNoteText: "拖入「应用程序」后若系统拦截，在终端执行：",
      copy: "复制",
      copied: "已复制",
      footerLicense: "GPL-3.0 开源许可证",
      footerChangelog: "更新日志",
      footerPlugins: "插件开发规范",
    },
  },
  en: {
    brand: "SayIt",
    docTitle: "SayIt — Speak, and it's written",
    navDownload: "Download",
    navExplore: "Explore features",
    toggleToneLabel: "Toggle light or dark mode",
    toggleLangLabel: "切换到中文",
    scrollHint: "Scroll to explore",
    sceneLabels: [
      "Dictate & Polish",
      "Exclusive Models",
      "Triggers & Assistant",
      "Subtitles & Sync",
      "IME & Workflows",
      "Download",
    ],
    hero: {
      badge: "Windows & macOS · Free & Open Source",
      title: "Speak, and it's written",
      subtitle:
        "Press once and speak naturally—offline-ready dictation and instant polish that reads your screen, tucked lightly in your tray.",
      highlights: [
        { title: "Dictation + Polish in One Beat", desc: "Strips fillers, fixes restarts, and corrects names from your screen" },
        { title: "Local Offline or Any Cloud", desc: "Powered by exclusive local models, major providers, and .sayit plugins" },
        { title: "Native Overlays · Clean Paste", desc: "Drops text right at your cursor without cluttering clipboard history" },
      ],
      downloadWin: "Download for Windows",
      downloadMac: "Download for macOS",
      demo: {
        keyLabel: "CapsLock",
        contextPrefix: "Screen",
        contextTag: "SayIt 2.0",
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
      eyebrow: "Exclusive Fine-Tunes · 100% Offline",
      title: "Exclusive models built for dictation",
      subtitle:
        "Our multi-stage fine-tuned SayIt-Polish family is faster and far more disciplined than generic LLMs—clean prose, zero hallucination.",
      points: [
        { title: "Three Sizes Matched to Your GPU", desc: "1.7B lightweight (4GB+), 4B daily sweet spot, 9B flagship fidelity" },
        { title: "Faithful & Context-Aware", desc: "Preserves code identifiers, names, and bilingual phrasing using screen context" },
        { title: "Full Local ASR + OCR Stack", desc: "One-click download for Cohere 2, Qwen3-ASR, Fun-ASR, and built-in OCR" },
      ],
      asrEngineLabel: "Local Speech Recognition",
      asrEngineSub: "Cohere 2 · Qwen3-ASR · Vulkan / Metal",
      polishEngineLabel: "SayIt-Polish Exclusive Engine",
      polishEngineSub: "Dedicated worker · Sentence chunking · Offline",
      tiers: [
        { name: "SayIt-Polish 1.7B", badge: "Light", vram: "4 GB+ VRAM · 1.17 GB", desc: "Ultra-fast everyday cleanup", speedPct: 96 },
        { name: "SayIt-Polish 4B", badge: "Best", vram: "6 GB+ VRAM · 2.52 GB", desc: "Balanced accuracy & speed", speedPct: 82, recommended: true },
        { name: "SayIt-Polish 9B", badge: "Pro", vram: "8 GB+ VRAM · 5.29 GB", desc: "Top fidelity for long sessions", speedPct: 68 },
      ],
      ecosystemLabel: "Ecosystem",
      ecosystemChips: ["Cohere Transcribe 2", "Qwen3-ASR", "Fun-ASR-Nano", "SenseVoice", "Cloud APIs", ".sayit Plugins"],
    },
    triggers: {
      eyebrow: "Effortless Triggers & Assistant",
      title: "Hands off the keyboard. Rewrite in place.",
      subtitle:
        "Summon voice input with a mouse shake or rapid-click, rewrite selected text on the spot, or ask about what's on your screen.",
      points: [
        { title: "Floating Orb & Mouse Shake", desc: "Native 60fps orb appears right beside your pointer—or rapid-click any text field" },
        { title: "Selection Edit & Translate", desc: "Highlight text and say 'make it formal' to replace in place, or speak to translate" },
        { title: "Screen Q&A & Auto Intent", desc: "Reads active window text or screenshot and floats a native answer card right nearby" },
      ],
      orbTag: "Shake mouse to summon orb",
      orbResult: "Sending the updated design draft tomorrow morning.",
      editTag: "Selection Edit",
      editOld: "this plan looks kinda ok to me, take a look",
      editNew: "The proposal looks solid. Ready for your review.",
      editSay: "Make it more formal",
      askTag: "Screen Q&A",
      askSay: "What does this block do?",
      askAnswerLabel: "Native Answer",
      askAnswer: "Parses config lines and skips blanks.",
    },
    media: {
      eyebrow: "Subtitles · Meetings · Transcripts",
      title: "See every word. Keep every meeting.",
      subtitle:
        "System-audio bilingual captions, OBS overlay output, dual-track meeting recording, and waveform SRT editing in one place.",
      points: [
        { title: "Loopback Bilingual Captions", desc: "Capture system playback directly to a native floating subtitle bar or OBS source" },
        { title: "Dual-Track Meeting Recorder", desc: "Records mic and system audio in sync, auto-transcribes, and summarizes notes" },
        { title: "Waveform Editor & Script Alignment", desc: "10ms word-level timestamps, automatic script alignment, and instant SRT export" },
      ],
      liveTag: "LIVE · System Audio",
      targetTag: "Desktop Bar / OBS Source",
      lines: [
        {
          top: "SayIt runs offline ASR and exclusive polish models locally.",
          bottom: "「说吧！」支持全本地语音识别与独家听写整理模型。",
        },
        {
          top: "Capture system audio directly without using speakers.",
          bottom: "直接内录电脑播放声，无需外放让麦克风拾音。",
        },
        {
          top: "Push transparent bilingual subtitles straight to OBS.",
          bottom: "一键推送透明双语字幕到桌面悬浮窗或 OBS 推流。",
        },
      ],
      cues: [
        { time: "00:00", text: "10ms word-level timestamps" },
        { time: "00:04", text: "One-click script alignment" },
        { time: "00:08", text: "Dual-track meeting summaries" },
      ],
    },
    more: {
      eyebrow: "Built for Power Users",
      title: "Thoughtful details everywhere you type",
      subtitle:
        "Quiet and zero-friction by default—with deep customization, per-app profiles, and an optional AI IME when you want more.",
      points: [
        { title: "SayIt IME (Windows Beta)", desc: "Opt-in Rime engine + screen hotwords + local 0.6B reranking, Tab completion & correction" },
        { title: "Per-App Dictation Profiles", desc: "Casual chat, code-aware IDE, or polished prose—switches automatically by active app" },
        { title: "Global Hotwords & Local Rules", desc: "One shared vocabulary synced by model capability, plus deterministic post-rules" },
        { title: "Privacy by Default", desc: "Password fields auto-blocked, encrypted local credential vault, sandboxed JS plugins" },
      ],
      imeBadge: "Windows · Beta",
      imeTitle: "Native Candidate Bar · Tab Completion",
      imePrefix: "Drafting ",
      imePinyin: "shuoba",
      imeCommitted: "SayIt 2.0 release checklist",
      imeGhost: " 2.0 release checklist",
      imeHotwordTag: "Screen term",
      imeCandidates: ["SayIt", "say it", "said"],
      profileTitle: "Auto-switching profiles by active app",
      profiles: [
        { app: "Slack / WeChat", mode: "Light", rule: "Keep natural tone, strip trailing periods" },
        { app: "VS Code", mode: "Dev", rule: "Boost on-screen symbols & exact casing" },
        { app: "Docs / Mail", mode: "Prose", rule: "Clean paragraphs & formal structure" },
      ],
    },
    download: {
      eyebrow: "Free & Open Source · Zero Subscription",
      title: "Open and speak",
      subtitle: "Built-in dual-mirror auto-updates for stable and beta channels. Ready in seconds.",
      winName: "Windows",
      winMeta: "x64 Installer",
      macArmName: "macOS · Apple Silicon",
      macArmMeta: "arm64 · 15.5+",
      macIntelName: "macOS · Intel",
      macIntelMeta: "x64 · 15.5+",
      mirrorBtn: "Fast Download",
      githubLink: "GitHub Mirror",
      macosNoteSummary: "macOS first-launch note (open-source ad-hoc build)",
      macosNoteText: "If Gatekeeper blocks first launch, run in Terminal:",
      copy: "Copy",
      copied: "Copied",
      footerLicense: "GPL-3.0 License",
      footerChangelog: "Changelog",
      footerPlugins: "Plugin Spec",
    },
  },
};
