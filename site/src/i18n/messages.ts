export type Locale = "zh" | "en";

/** 口述原文片段：字符串原样保留，对象是整理时会被删掉或替换的部分。 */
export type SpokenPart = string | { from: string; to?: string };

export interface SubtitleCue {
  time: string;
  /** 在整段波形上的起止比例。 */
  start: number;
  end: number;
  before: string;
  wrong?: string;
  fixed?: string;
  after?: string;
}

export interface SiteMessages {
  brand: string;
  docTitle: string;
  nav: { use: string; subtitle: string; models: string; download: string; home: string };
  toggleToneLabel: string;
  toggleLangLabel: string;
  downloadPrefix: string;
  downloadSuffix: string;
  hero: {
    title: readonly SpokenPart[];
    lead: string;
    keyHint: string;
    placeholder: string;
    samples: readonly (readonly SpokenPart[])[];
  };
  orb: { title: string; say: string; hint: string; touchHint: string; placeholder: string; spoken: readonly string[] };
  rewrite: {
    title: string;
    say: string;
    original: string;
    commands: readonly { say: string; result: string }[];
  };
  ask: { title: string; say: string; answerLabel: string; questions: readonly { say: string; answer: string }[] };
  subtitleDemo: {
    title: string;
    say: string;
    fileLabel: string;
    seekLabel: string;
    fixHint: string;
    cues: readonly SubtitleCue[];
    points: readonly { name: string; text: string }[];
  };
  local: {
    title: string;
    say: string;
    polishTitle: string;
    vramLabel: string;
    tiers: readonly { vram: string; name: string; tag: string }[];
    asrTitle: string;
    asr: readonly { name: string; tag: string }[];
  };
  onlineDemo: {
    title: string;
    say: string;
    providers: readonly { id: string; name: string }[];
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
  download: {
    title: string;
    meta: string;
    star: string;
    follow: string;
    githubWin: string;
    githubMac: string;
    changelog: string;
    releases: string;
  };
}

const PROVIDERS = [
  { id: "openai", name: "OpenAI" },
  { id: "anthropic", name: "Anthropic" },
  { id: "gemini", name: "Gemini" },
  { id: "deepseek", name: "DeepSeek" },
  { id: "kimi", name: "Kimi" },
  { id: "groq", name: "Groq" },
  { id: "minimax", name: "MiniMax" },
];

export const MESSAGES: Record<Locale, SiteMessages> = {
  zh: {
    brand: "说吧!",
    docTitle: "说吧! · 电脑上的 AI 语音输入工具",
    nav: { use: "用法", subtitle: "字幕", models: "模型", download: "下载", home: "痕继痕迹" },
    toggleToneLabel: "切换明暗",
    toggleLangLabel: "Switch to English",
    downloadPrefix: "下载 ",
    downloadSuffix: " 版",
    hero: {
      title: [{ from: "嗯，" }, "说话", { from: "呃" }, "就能打字"],
      lead: "在任意软件里按快捷键说话，去掉口误和语气词后输入到光标处。",
      keyHint: "按住试试",
      placeholder: "输入框",
      samples: [
        [{ from: "嗯那个，" }, "明天下午", { from: "呃" }, "三点", { from: "左右开个会", to: "开会" }, "，记得带周报"],
        ["帮我把", { from: "上周的，不对，" }, "这周的报表发给财务"],
        ["买牛奶、鸡蛋，", { from: "呃" }, "还有", { from: "那个那个" }, "咖啡豆"],
      ],
    },
    orb: {
      title: "晃动鼠标呼出悬浮球",
      say: "不用键盘，点一下开始听写，再点一下结束。",
      hint: "在这里晃动鼠标",
      touchHint: "点一下这里",
      placeholder: "输入框",
      spoken: ["收到，我下午把文件发过去", "这个版本可以，先按这个来", "周五之前给你答复"],
    },
    rewrite: {
      title: "选中文字，说出修改要求",
      say: "改完直接替换原文。",
      original: "这个方案我觉得还行吧，你看看",
      commands: [
        { say: "改得正式一点", result: "该方案整体可行，请您审阅" },
        { say: "再短一点", result: "方案可行，请看" },
        { say: "翻译成英文", result: "I think this plan works. Take a look." },
      ],
    },
    ask: {
      title: "对着屏幕提问",
      say: "智能助手会读取当前窗口的内容。",
      answerLabel: "回答",
      questions: [
        { say: "这段代码在做什么？", answer: "逐行读取配置，跳过空行，再按等号拆成名称和值。" },
        { say: "哪里可能出错？", answer: "第 4 行。某行没有等号，或有多个等号时会报错。" },
      ],
    },
    subtitleDemo: {
      title: "音视频转字幕",
      say: "对照波形逐句校对，导出 SRT 或 VTT。",
      fileLabel: "demo.mp4",
      seekLabel: "播放位置",
      fixHint: "点击修正",
      cues: [
        { time: "00:01.20", start: 0.04, end: 0.34, before: "欢迎使用", wrong: "说八", fixed: "说吧" },
        { time: "00:05.40", start: 0.38, end: 0.66, before: "先导入一段视频" },
        { time: "00:09.10", start: 0.7, end: 0.97, before: "字幕会按句子分好" },
      ],
      points: [
        { name: "实时双语字幕", text: "为电脑正在播放的声音加字幕，可输出到 OBS" },
        { name: "文稿对齐", text: "已有文稿时，自动配上时间轴" },
        { name: "会议记录", text: "录音转文字，并生成纪要" },
      ],
    },
    local: {
      title: "可以完全离线使用",
      say: "识别和整理都在本机运行，短句说完不到半秒出字。",
      polishTitle: "整理模型",
      vramLabel: "显存",
      tiers: [
        { vram: "4 GB", name: "SayIt-Polish 1.7B", tag: "轻量" },
        { vram: "6 GB", name: "SayIt-Polish 4B", tag: "推荐" },
        { vram: "8 GB", name: "SayIt-Polish 9B", tag: "效果最好" },
      ],
      asrTitle: "语音识别模型",
      asr: [
        { name: "Cohere Transcribe 2", tag: "词级时间轴" },
        { name: "Qwen3-ASR", tag: "中英文准确度高" },
        { name: "Fun-ASR", tag: "体积小，速度快" },
        { name: "SenseVoice", tag: "适合低配电脑" },
      ],
    },
    onlineDemo: {
      title: "也支持在线模型",
      say: "填入自己的密钥即可使用，兼容 OpenAI 接口。",
      providers: [
        { id: "dashscope", name: "阿里云百炼" },
        { id: "volcengine", name: "火山引擎" },
        ...PROVIDERS,
        { id: "bigmodel", name: "智谱 GLM" },
      ],
      skillCta: "用插件接入其他服务",
      skillModal: {
        title: "插件开发 Skill",
        summary: "包含接口规范、连接器模板和校验签名脚本。",
        downloadBtn: "下载 Skill",
        specLink: "接口规范",
        agentTipTitle: "使用方法",
        agentTipBody: "把下载的文件发给 Codex、Claude Code 等 AI Agent，让它适配你要用的服务。",
        closeLabel: "关闭",
      },
    },
    download: {
      title: "下载",
      meta: "免费开源 · Windows 10 / 11 · Apple 芯片 Mac",
      star: "点个 Star 支持一下",
      follow: "在 B 站关注我",
      githubWin: "Windows 备用下载",
      githubMac: "macOS 备用下载",
      changelog: "更新日志",
      releases: "历史版本",
    },
  },
  en: {
    brand: "SayIt",
    docTitle: "SayIt · AI voice typing for desktop",
    nav: { use: "Features", subtitle: "Subtitles", models: "Models", download: "Download", home: "henjicc.com" },
    toggleToneLabel: "Toggle light or dark",
    toggleLangLabel: "切换到中文",
    downloadPrefix: "Download for ",
    downloadSuffix: "",
    hero: {
      title: [{ from: "Um, talk ", to: "Talk " }, { from: "uh " }, "instead of typing"],
      lead: "Press a shortcut in any app and speak. Filler words are removed before the text lands at your cursor.",
      keyHint: "Press and hold",
      placeholder: "Text field",
      samples: [
        [{ from: "Um so, " }, "let's meet at ", { from: "three-ish, uh, " }, "3 PM tomorrow"],
        ["Send ", { from: "last week's, no, " }, "this week's report to finance"],
        ["Buy milk, eggs, ", { from: "uh, " }, "and ", { from: "you know, " }, "coffee beans"],
      ],
    },
    orb: {
      title: "Shake the mouse for a floating button",
      say: "No keyboard needed. Click to start, click again to stop.",
      hint: "Shake your mouse here",
      touchHint: "Tap here",
      placeholder: "Text field",
      spoken: ["Got it, I'll send the file this afternoon", "This version works, let's go with it", "I'll reply by Friday"],
    },
    rewrite: {
      title: "Select text, say the change",
      say: "The result replaces the original.",
      original: "this plan looks kinda ok to me, take a look",
      commands: [
        { say: "Make it formal", result: "The proposal is sound. Please review it." },
        { say: "Shorter", result: "Plan works. Please check." },
        { say: "Translate to Chinese", result: "这个方案可以，你看一下" },
      ],
    },
    ask: {
      title: "Ask about your screen",
      say: "The assistant reads the current window.",
      answerLabel: "Answer",
      questions: [
        { say: "What does this code do?", answer: "Reads the config line by line, skips blanks and splits each line into a name and value." },
        { say: "What could fail?", answer: "Line 4 fails if a line has no equals sign, or more than one." },
      ],
    },
    subtitleDemo: {
      title: "Subtitles from audio and video",
      say: "Proofread along the waveform, then export SRT or VTT.",
      fileLabel: "demo.mp4",
      seekLabel: "Playback position",
      fixHint: "Click to fix",
      cues: [
        { time: "00:01.20", start: 0.04, end: 0.34, before: "Welcome to ", wrong: "say it", fixed: "SayIt" },
        { time: "00:05.40", start: 0.38, end: 0.66, before: "Import a video first" },
        { time: "00:09.10", start: 0.7, end: 0.97, before: "Lines are split by sentence" },
      ],
      points: [
        { name: "Live bilingual captions", text: "For any sound playing on your computer, with OBS output" },
        { name: "Script alignment", text: "Adds a timeline to a script you already have" },
        { name: "Meeting notes", text: "Transcribes recordings and writes a summary" },
      ],
    },
    local: {
      title: "Works fully offline",
      say: "Recognition and cleanup run on your computer. Short sentences appear in under half a second.",
      polishTitle: "Cleanup model",
      vramLabel: "GPU memory",
      tiers: [
        { vram: "4 GB", name: "SayIt-Polish 1.7B", tag: "Light" },
        { vram: "6 GB", name: "SayIt-Polish 4B", tag: "Recommended" },
        { vram: "8 GB", name: "SayIt-Polish 9B", tag: "Best quality" },
      ],
      asrTitle: "Speech recognition",
      asr: [
        { name: "Cohere Transcribe 2", tag: "Word-level timing" },
        { name: "Qwen3-ASR", tag: "High accuracy" },
        { name: "Fun-ASR", tag: "Small and fast" },
        { name: "SenseVoice", tag: "For older computers" },
      ],
    },
    onlineDemo: {
      title: "Online models too",
      say: "Use your own API key. OpenAI-compatible endpoints work.",
      providers: [
        { id: "dashscope", name: "DashScope" },
        { id: "volcengine", name: "Volcengine" },
        ...PROVIDERS,
        { id: "bigmodel", name: "Zhipu GLM" },
      ],
      skillCta: "Connect other services with plugins",
      skillModal: {
        title: "Plugin builder skill",
        summary: "Includes the API spec, connector templates and signing scripts.",
        downloadBtn: "Download skill",
        specLink: "API spec",
        agentTipTitle: "How to use",
        agentTipBody: "Give the file to an AI agent such as Codex or Claude Code and ask it to adapt your service.",
        closeLabel: "Close",
      },
    },
    download: {
      title: "Download",
      meta: "Free and open source · Windows 10 / 11 · Apple silicon Mac",
      star: "Star on GitHub",
      follow: "Follow on Bilibili",
      githubWin: "Windows via GitHub",
      githubMac: "macOS via GitHub",
      changelog: "Changelog",
      releases: "All releases",
    },
  },
};

export function finalText(parts: readonly SpokenPart[]): string {
  return parts.map((part) => (typeof part === "string" ? part : (part.to ?? ""))).join("");
}
