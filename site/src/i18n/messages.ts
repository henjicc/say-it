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
}

export interface HeroScene {
  id: "type" | "edit" | "translate" | "ask" | "subtitle" | "meeting";
  name: string;
  /** 接在主标题后面的词。 */
  word: string;
  /** 用户说的话；字幕和会议的声音来自电脑，没有这一项。 */
  said?: readonly SpokenPart[];
  /** 处理前已有的内容。 */
  text?: string;
  result: string;
  resultName?: string;
}

export interface SiteMessages {
  brand: string;
  docTitle: string;
  nav: { use: string; subtitle: string; models: string; plugins: string; download: string; home: string };
  toggleToneLabel: string;
  toggleLangLabel: string;
  downloadPrefix: string;
  downloadSuffix: string;
  hero: {
    title: readonly SpokenPart[];
    /** 朗读主标题时连接各场景词的分隔。 */
    join: string;
    name: string;
    lead: string;
    starNote: string;
    biliName: string;
    biliNote: string;
    qqName: string;
    qqNote: string;
    scenes: readonly HeroScene[];
  };
  orb: { title: string; say: string; placeholder: string; chats: readonly { from: string; reply: string }[] };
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
    cues: readonly SubtitleCue[];
    points: readonly { name: string; text: string }[];
  };
  local: {
    title: string;
    say: string;
    polishTitle: string;
    tiers: readonly { name: string; tag: string }[];
    asrTitle: string;
    asr: readonly { name: string; tag: string }[];
  };
  onlineDemo: {
    title: string;
    say: string;
    providers: readonly { id: string; name: string }[];
  };
  plugins: {
    title: string;
    say: string;
    listTitle: string;
    /** id 决定图标：供应商 ID，或 local 表示本地模型。 */
    examples: readonly { id: string; name: string; text: string }[];
    points: readonly { name: string; text: string }[];
    make: string;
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
    qqGroup: string;
    githubWin: string;
    githubMac: string;
    legacy: string;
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
    docTitle: "说吧! · 电脑上的全能语音工作台",
    nav: { use: "功能", subtitle: "字幕", models: "模型", plugins: "插件", download: "下载", home: "痕继痕迹" },
    toggleToneLabel: "切换明暗",
    toggleLangLabel: "Switch to English",
    downloadPrefix: "下载 ",
    downloadSuffix: " 版",
    hero: {
      title: [{ from: "嗯，" }, "说话", { from: "呃" }, "就能"],
      join: "、",
      name: "全能语音工作台",
      lead: "在任意软件里用语音输入和改写文字，还能翻译、看屏提问、做字幕、记会议。",
      starNote: "去 GitHub 点个 Star 支持一下",
      biliName: "哔哩哔哩",
      biliNote: "求关注！求关注！",
      qqName: "QQ 交流群",
      qqNote: "扫码或点击加群",
      scenes: [
        {
          id: "type", name: "语音输入", word: "打字",
          said: [{ from: "嗯那个，" }, "明天下午", { from: "呃" }, "三点", { from: "左右开个会", to: "开会" }, "，记得带周报"],
          result: "明天下午三点开会，记得带周报",
        },
        { id: "edit", name: "选区改写", word: "改稿", text: "这个方案我觉得还行吧，你看看", said: ["改得正式一点"], result: "该方案整体可行，请您审阅" },
        { id: "translate", name: "翻译输入", word: "翻译", said: ["我明天上午十点到，麻烦到门口接一下"], result: "I'll arrive at 10 tomorrow morning. Could you meet me at the entrance?" },
        {
          id: "ask", name: "智能助手", word: "提问", text: "Error: port 3000 is already in use", said: ["这个报错怎么解决？"],
          resultName: "回答", result: "3000 端口被别的程序占用了。关掉那个程序，或者换一个端口。",
        },
        { id: "subtitle", name: "实时字幕", word: "出字幕", text: "The new version is available today.", result: "新版本今天就能用上。" },
        {
          id: "meeting", name: "会议记录", word: "记会议", text: "首页的设计稿今天定下来\n周三之前把页面做完\n上线时间放在周五",
          resultName: "纪要", result: "今天：确认首页设计稿\n周三：完成页面\n周五：上线",
        },
      ],
    },
    orb: {
      title: "晃动鼠标呼出悬浮球",
      say: "不用键盘，点一下开始说话，再点一下结束，还能直接点它发送。",
      placeholder: "输入消息",
      chats: [
        { from: "文件今天能发我吗？", reply: "可以，我下午发给你" },
        { from: "这个版本你看过了吗？", reply: "看过了，先按这个来" },
      ],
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
      say: "识别和润色都在本机运行，短句说完不到半秒出字。",
      polishTitle: "润色模型",
      tiers: [
        { name: "SayIt-Polish 1.7B", tag: "4 GB 显存 · 轻量" },
        { name: "SayIt-Polish 4B", tag: "6 GB 显存 · 推荐" },
        { name: "SayIt-Polish 9B", tag: "8 GB 显存 · 效果最好" },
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
    },
    plugins: {
      title: "用插件添加模型和功能",
      say: "把 .sayit 文件拖进窗口就能装，在线服务、本地模型都可以。",
      listTitle: "插件",
      examples: [
        { id: "xfyun", name: "讯飞语音", text: "实时语音识别，支持 23 种方言" },
        { id: "teleai", name: "天翼星辰", text: "实时语音识别，自动加标点" },
        { id: "dashscope", name: "百炼同声传译", text: "用你的音色说外语，同时出双语字幕" },
        { id: "local", name: "Cohere Transcribe 2 Nano", text: "本地语音识别，没有显卡也流畅" },
      ],
      points: [
        { name: "在线模型", text: "语音识别、翻译、图片文字识别和大模型都能接。" },
        { name: "本地模型", text: "下载后离线运行，也能连接本机已有的模型服务。" },
        { name: "自己做一个", text: "把开发 Skill 发给 AI Agent，让它适配你要用的服务。" },
      ],
      make: "制作插件",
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
      qqGroup: "加入 QQ 交流群",
      githubWin: "Windows 备用下载",
      githubMac: "macOS 备用下载",
      legacy: "下载旧版 2.2.12",
      changelog: "更新日志",
      releases: "历史版本",
    },
  },
  en: {
    brand: "SayIt",
    docTitle: "SayIt · All-in-one voice workspace for desktop",
    nav: { use: "Features", subtitle: "Subtitles", models: "Models", plugins: "Plugins", download: "Download", home: "henjicc.com" },
    toggleToneLabel: "Toggle light or dark",
    toggleLangLabel: "切换到中文",
    downloadPrefix: "Download for ",
    downloadSuffix: "",
    hero: {
      title: [{ from: "Um, talk ", to: "Talk " }, { from: "uh " }, "to "],
      join: ", ",
      name: "An all-in-one voice workspace",
      lead: "Type and edit by voice in any app. Translate, ask about your screen, make subtitles and record meetings too.",
      starNote: "Star on GitHub to support us",
      biliName: "Bilibili",
      biliNote: "Follow on Bilibili!",
      qqName: "QQ Group",
      qqNote: "Scan or click to join",
      scenes: [
        {
          id: "type", name: "Voice typing", word: "type",
          said: [{ from: "Um so, " }, "let's meet at ", { from: "three-ish, uh, " }, "3 PM tomorrow"],
          result: "let's meet at 3 PM tomorrow",
        },
        { id: "edit", name: "Edit selection", word: "edit", text: "this plan looks kinda ok, take a look", said: ["Make it formal"], result: "The proposal is sound. Please review it." },
        { id: "translate", name: "Translate", word: "translate", said: ["I'll arrive at ten tomorrow morning"], result: "我明天上午十点到" },
        {
          id: "ask", name: "Assistant", word: "ask", text: "Error: port 3000 is already in use", said: ["How do I fix this error?"],
          resultName: "Answer", result: "Another program is using port 3000. Close it, or pick a different port.",
        },
        { id: "subtitle", name: "Live captions", word: "caption", text: "新版本今天就能用上。", result: "The new version is available today." },
        {
          id: "meeting", name: "Meeting notes", word: "take notes", text: "Let's settle the homepage design today\nPages done by Wednesday\nWe launch on Friday",
          resultName: "Summary", result: "Today: approve homepage design\nWednesday: finish pages\nFriday: launch",
        },
      ],
    },
    orb: {
      title: "Shake the mouse for a floating button",
      say: "No keyboard needed. Click to talk, click again to stop, then click to send.",
      placeholder: "Message",
      chats: [
        { from: "Can you send the file today?", reply: "Sure, I'll send it this afternoon" },
        { from: "Have you seen this version?", reply: "Yes, let's go with it" },
      ],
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
      say: "Recognition and polishing run on your computer. Short sentences appear in under half a second.",
      polishTitle: "Polish model",
      tiers: [
        { name: "SayIt-Polish 1.7B", tag: "4 GB GPU · Light" },
        { name: "SayIt-Polish 4B", tag: "6 GB GPU · Recommended" },
        { name: "SayIt-Polish 9B", tag: "8 GB GPU · Best quality" },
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
    },
    plugins: {
      title: "Add models and features with plugins",
      say: "Drop a .sayit file into the window to install it. Works for online services and local models.",
      listTitle: "Plugins",
      examples: [
        { id: "xfyun", name: "iFLYTEK Speech", text: "Live recognition, 23 Chinese dialects" },
        { id: "teleai", name: "TeleAI Xingchen", text: "Live recognition with punctuation" },
        { id: "dashscope", name: "DashScope Live Interpret", text: "Speaks other languages in your voice, with captions" },
        { id: "local", name: "Cohere Transcribe 2 Nano", text: "Local recognition, no GPU needed" },
      ],
      points: [
        { name: "Online models", text: "Speech recognition, translation, OCR and language models." },
        { name: "Local models", text: "Run offline after download, or connect to a model server on your computer." },
        { name: "Build your own", text: "Give the developer skill to an AI agent and let it adapt your service." },
      ],
      make: "Build a plugin",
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
      qqGroup: "Join QQ Group",
      githubWin: "Windows via GitHub",
      githubMac: "macOS via GitHub",
      legacy: "Download legacy 2.2.12",
      changelog: "Changelog",
      releases: "All releases",
    },
  },
};

export function finalText(parts: readonly SpokenPart[]): string {
  return parts.map((part) => (typeof part === "string" ? part : (part.to ?? ""))).join("");
}
