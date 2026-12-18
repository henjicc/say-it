use serde::Serialize;
use serde_json::Value;

/// 按前台软件判定场景，模板按场景名套用规则，不让模型从屏幕内容猜。
/// Windows 传入的是去掉 .exe 的进程名，macOS 传入的是软件显示名（可能是中文），两种都列在 aliases 里。
#[derive(Clone, Copy)]
struct BuiltinSceneApp {
    key: &'static str,
    label: &'static str,
    scene: &'static str,
    aliases: &'static [&'static str],
}

/// 暴露给前端场景软件名单编辑器的内置默认项；与 `BUILTIN_SCENE_APPS` 同源，避免前后端各维护一份。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DefaultSceneApp {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) group: &'static str,
    pub(crate) aliases: &'static [&'static str],
}

const BUILTIN_SCENE_APPS: &[BuiltinSceneApp] = &[
    // 开发 · AI 对话 / AI 编程
    BuiltinSceneApp { key: "antigravity", label: "Antigravity", scene: "AI 对话", aliases: &["antigravity"] },
    BuiltinSceneApp { key: "cursor", label: "Cursor", scene: "AI 对话", aliases: &["cursor"] },
    BuiltinSceneApp { key: "claude", label: "Claude", scene: "AI 对话", aliases: &["claude"] },
    BuiltinSceneApp { key: "codex", label: "Codex", scene: "AI 对话", aliases: &["codex"] },
    BuiltinSceneApp { key: "windsurf", label: "Windsurf", scene: "AI 对话", aliases: &["windsurf"] },
    BuiltinSceneApp { key: "trae", label: "Trae", scene: "AI 对话", aliases: &["trae", "trae cn"] },
    BuiltinSceneApp { key: "kiro", label: "Kiro", scene: "AI 对话", aliases: &["kiro"] },
    BuiltinSceneApp { key: "qoder", label: "Qoder", scene: "AI 对话", aliases: &["qoder"] },
    BuiltinSceneApp { key: "cline", label: "Cline", scene: "AI 对话", aliases: &["cline"] },
    BuiltinSceneApp { key: "opencode", label: "OpenCode", scene: "AI 对话", aliases: &["opencode"] },
    BuiltinSceneApp { key: "codebuddy", label: "CodeBuddy", scene: "AI 对话", aliases: &["codebuddy"] },
    BuiltinSceneApp { key: "lingma", label: "通义灵码", scene: "AI 对话", aliases: &["lingma", "通义灵码"] },
    BuiltinSceneApp { key: "chatgpt", label: "ChatGPT", scene: "AI 对话", aliases: &["chatgpt"] },
    BuiltinSceneApp { key: "cherrystudio", label: "Cherry Studio", scene: "AI 对话", aliases: &["cherrystudio", "cherry studio"] },
    BuiltinSceneApp { key: "chatbox", label: "Chatbox", scene: "AI 对话", aliases: &["chatbox"] },
    BuiltinSceneApp { key: "lmstudio", label: "LM Studio", scene: "AI 对话", aliases: &["lmstudio", "lm studio", "lm-studio"] },
    BuiltinSceneApp { key: "jan", label: "Jan", scene: "AI 对话", aliases: &["jan"] },
    BuiltinSceneApp { key: "ollama", label: "Ollama", scene: "AI 对话", aliases: &["ollama"] },
    BuiltinSceneApp { key: "doubao", label: "豆包", scene: "AI 对话", aliases: &["doubao", "豆包"] },
    BuiltinSceneApp { key: "kimi", label: "Kimi", scene: "AI 对话", aliases: &["kimi"] },
    BuiltinSceneApp { key: "deepseek", label: "DeepSeek", scene: "AI 对话", aliases: &["deepseek"] },
    BuiltinSceneApp { key: "yuanbao", label: "腾讯元宝", scene: "AI 对话", aliases: &["yuanbao", "元宝", "腾讯元宝"] },
    BuiltinSceneApp { key: "qwen", label: "通义千问", scene: "AI 对话", aliases: &["qwen", "千问", "通义", "通义千问"] },
    BuiltinSceneApp { key: "poe", label: "Poe", scene: "AI 对话", aliases: &["poe"] },
    // 开发 · 代码编辑器
    BuiltinSceneApp { key: "code", label: "VS Code", scene: "代码编辑器", aliases: &["code", "code - insiders", "visual studio code", "vscodium", "codium"] },
    BuiltinSceneApp { key: "idea64", label: "IntelliJ IDEA", scene: "代码编辑器", aliases: &["idea64", "idea", "intellij idea"] },
    BuiltinSceneApp { key: "pycharm64", label: "PyCharm", scene: "代码编辑器", aliases: &["pycharm64", "pycharm"] },
    BuiltinSceneApp { key: "webstorm64", label: "WebStorm", scene: "代码编辑器", aliases: &["webstorm64", "webstorm"] },
    BuiltinSceneApp { key: "clion64", label: "CLion", scene: "代码编辑器", aliases: &["clion64", "clion"] },
    BuiltinSceneApp { key: "goland64", label: "GoLand", scene: "代码编辑器", aliases: &["goland64", "goland"] },
    BuiltinSceneApp { key: "rider64", label: "Rider", scene: "代码编辑器", aliases: &["rider64", "rider"] },
    BuiltinSceneApp { key: "phpstorm64", label: "PhpStorm", scene: "代码编辑器", aliases: &["phpstorm64", "phpstorm"] },
    BuiltinSceneApp { key: "datagrip64", label: "DataGrip", scene: "代码编辑器", aliases: &["datagrip64", "datagrip"] },
    BuiltinSceneApp { key: "rubymine64", label: "RubyMine", scene: "代码编辑器", aliases: &["rubymine64", "rubymine"] },
    BuiltinSceneApp { key: "fleet", label: "Fleet", scene: "代码编辑器", aliases: &["fleet"] },
    BuiltinSceneApp { key: "zed", label: "Zed", scene: "代码编辑器", aliases: &["zed"] },
    BuiltinSceneApp { key: "sublime_text", label: "Sublime Text", scene: "代码编辑器", aliases: &["sublime_text", "sublime text"] },
    BuiltinSceneApp { key: "devenv", label: "Visual Studio", scene: "代码编辑器", aliases: &["devenv", "visual studio"] },
    BuiltinSceneApp { key: "studio64", label: "Android Studio", scene: "代码编辑器", aliases: &["studio64", "android studio"] },
    BuiltinSceneApp { key: "xcode", label: "Xcode", scene: "代码编辑器", aliases: &["xcode"] },
    BuiltinSceneApp { key: "notepad++", label: "Notepad++", scene: "代码编辑器", aliases: &["notepad++"] },
    BuiltinSceneApp { key: "neovide", label: "Neovide", scene: "代码编辑器", aliases: &["neovide", "gvim", "emacs"] },
    BuiltinSceneApp { key: "positron", label: "Positron", scene: "代码编辑器", aliases: &["positron"] },
    BuiltinSceneApp { key: "hbuilderx", label: "HBuilderX", scene: "代码编辑器", aliases: &["hbuilderx"] },
    BuiltinSceneApp { key: "devecostudio", label: "DevEco Studio", scene: "代码编辑器", aliases: &["devecostudio", "deveco studio"] },
    // 开发 · 终端
    BuiltinSceneApp { key: "windowsterminal", label: "Windows Terminal", scene: "终端", aliases: &["windowsterminal", "wt"] },
    BuiltinSceneApp { key: "powershell", label: "PowerShell", scene: "终端", aliases: &["powershell", "pwsh"] },
    BuiltinSceneApp { key: "cmd", label: "命令提示符", scene: "终端", aliases: &["cmd", "conhost"] },
    BuiltinSceneApp { key: "wezterm-gui", label: "WezTerm", scene: "终端", aliases: &["wezterm-gui", "wezterm"] },
    BuiltinSceneApp { key: "warp", label: "Warp", scene: "终端", aliases: &["warp"] },
    BuiltinSceneApp { key: "alacritty", label: "Alacritty", scene: "终端", aliases: &["alacritty"] },
    BuiltinSceneApp { key: "tabby", label: "Tabby", scene: "终端", aliases: &["tabby"] },
    BuiltinSceneApp { key: "mintty", label: "Git Bash / Mintty", scene: "终端", aliases: &["mintty", "cmder"] },
    BuiltinSceneApp { key: "iterm2", label: "iTerm2", scene: "终端", aliases: &["iterm2", "iterm"] },
    BuiltinSceneApp { key: "terminal", label: "终端", scene: "终端", aliases: &["terminal", "终端"] },
    BuiltinSceneApp { key: "ghostty", label: "Ghostty", scene: "终端", aliases: &["ghostty"] },
    BuiltinSceneApp { key: "kitty", label: "Kitty", scene: "终端", aliases: &["kitty"] },
    BuiltinSceneApp { key: "hyper", label: "Hyper", scene: "终端", aliases: &["hyper"] },
    BuiltinSceneApp { key: "mobaxterm", label: "MobaXterm", scene: "终端", aliases: &["mobaxterm"] },
    BuiltinSceneApp { key: "xshell", label: "Xshell", scene: "终端", aliases: &["xshell"] },
    BuiltinSceneApp { key: "finalshell", label: "FinalShell", scene: "终端", aliases: &["finalshell"] },
    BuiltinSceneApp { key: "electerm", label: "Electerm", scene: "终端", aliases: &["electerm"] },
    // 聊天
    BuiltinSceneApp { key: "weixin", label: "微信", scene: "聊天", aliases: &["weixin", "wechat", "微信"] },
    BuiltinSceneApp { key: "wxwork", label: "企业微信", scene: "聊天", aliases: &["wxwork", "企业微信"] },
    BuiltinSceneApp { key: "feishu", label: "飞书 / Lark", scene: "聊天", aliases: &["feishu", "lark", "飞书"] },
    BuiltinSceneApp { key: "dingtalk", label: "钉钉", scene: "聊天", aliases: &["dingtalk", "钉钉"] },
    BuiltinSceneApp { key: "qq", label: "QQ", scene: "聊天", aliases: &["qq"] },
    BuiltinSceneApp { key: "tim", label: "TIM", scene: "聊天", aliases: &["tim"] },
    BuiltinSceneApp { key: "slack", label: "Slack", scene: "聊天", aliases: &["slack"] },
    BuiltinSceneApp { key: "discord", label: "Discord", scene: "聊天", aliases: &["discord"] },
    BuiltinSceneApp { key: "telegram", label: "Telegram", scene: "聊天", aliases: &["telegram"] },
    BuiltinSceneApp { key: "whatsapp", label: "WhatsApp", scene: "聊天", aliases: &["whatsapp"] },
    BuiltinSceneApp { key: "teams", label: "Microsoft Teams", scene: "聊天", aliases: &["teams", "ms-teams", "microsoft teams"] },
    BuiltinSceneApp { key: "line", label: "LINE", scene: "聊天", aliases: &["line"] },
    BuiltinSceneApp { key: "skype", label: "Skype", scene: "聊天", aliases: &["skype"] },
    BuiltinSceneApp { key: "zoom", label: "Zoom", scene: "聊天", aliases: &["zoom"] },
    BuiltinSceneApp { key: "wemeetapp", label: "腾讯会议", scene: "聊天", aliases: &["wemeetapp", "tencent meeting", "腾讯会议"] },
    BuiltinSceneApp { key: "signal", label: "Signal", scene: "聊天", aliases: &["signal"] },
    BuiltinSceneApp { key: "element", label: "Element", scene: "聊天", aliases: &["element"] },
    BuiltinSceneApp { key: "kakaotalk", label: "KakaoTalk", scene: "聊天", aliases: &["kakaotalk"] },
    // 通用 · 写作 / 笔记 / 邮件
    BuiltinSceneApp { key: "winword", label: "Word", scene: "写作", aliases: &["winword", "microsoft word"] },
    BuiltinSceneApp { key: "wps", label: "WPS", scene: "写作", aliases: &["wps", "et", "wpp"] },
    BuiltinSceneApp { key: "notion", label: "Notion", scene: "写作", aliases: &["notion"] },
    BuiltinSceneApp { key: "obsidian", label: "Obsidian", scene: "写作", aliases: &["obsidian"] },
    BuiltinSceneApp { key: "typora", label: "Typora", scene: "写作", aliases: &["typora"] },
    BuiltinSceneApp { key: "outlook", label: "Outlook", scene: "写作", aliases: &["outlook", "olk", "microsoft outlook"] },
    BuiltinSceneApp { key: "foxmail", label: "Foxmail", scene: "写作", aliases: &["foxmail"] },
    BuiltinSceneApp { key: "thunderbird", label: "Thunderbird", scene: "写作", aliases: &["thunderbird"] },
    BuiltinSceneApp { key: "onenote", label: "OneNote", scene: "写作", aliases: &["onenote", "microsoft onenote"] },
    BuiltinSceneApp { key: "evernote", label: "印象笔记", scene: "写作", aliases: &["evernote", "印象笔记"] },
    BuiltinSceneApp { key: "yuque", label: "语雀", scene: "写作", aliases: &["yuque", "语雀"] },
    BuiltinSceneApp { key: "logseq", label: "Logseq", scene: "写作", aliases: &["logseq"] },
    BuiltinSceneApp { key: "siyuan", label: "思源笔记", scene: "写作", aliases: &["siyuan", "思源笔记"] },
    BuiltinSceneApp { key: "craft", label: "Craft", scene: "写作", aliases: &["craft"] },
    BuiltinSceneApp { key: "bear", label: "Bear", scene: "写作", aliases: &["bear"] },
    BuiltinSceneApp { key: "ulysses", label: "Ulysses", scene: "写作", aliases: &["ulysses"] },
    BuiltinSceneApp { key: "heptabase", label: "Heptabase", scene: "写作", aliases: &["heptabase", "hepta"] },
    BuiltinSceneApp { key: "flomo", label: "flomo", scene: "写作", aliases: &["flomo"] },
    BuiltinSceneApp { key: "wolai", label: "wolai", scene: "写作", aliases: &["wolai"] },
    BuiltinSceneApp { key: "flowus", label: "FlowUs", scene: "写作", aliases: &["flowus"] },
    BuiltinSceneApp { key: "joplin", label: "Joplin", scene: "写作", aliases: &["joplin"] },
    BuiltinSceneApp { key: "mail", label: "邮件", scene: "写作", aliases: &["mail", "邮件"] },
    BuiltinSceneApp { key: "pages", label: "Pages", scene: "写作", aliases: &["pages"] },
    BuiltinSceneApp { key: "notes", label: "备忘录", scene: "写作", aliases: &["notes", "备忘录"] },
    // 通用 · 浏览器
    BuiltinSceneApp { key: "chrome", label: "Chrome", scene: "浏览器", aliases: &["chrome", "google chrome"] },
    BuiltinSceneApp { key: "msedge", label: "Edge", scene: "浏览器", aliases: &["msedge", "edge", "microsoft edge"] },
    BuiltinSceneApp { key: "firefox", label: "Firefox", scene: "浏览器", aliases: &["firefox"] },
    BuiltinSceneApp { key: "arc", label: "Arc", scene: "浏览器", aliases: &["arc"] },
    BuiltinSceneApp { key: "brave", label: "Brave", scene: "浏览器", aliases: &["brave", "brave browser"] },
    BuiltinSceneApp { key: "safari", label: "Safari", scene: "浏览器", aliases: &["safari", "safari浏览器"] },
    BuiltinSceneApp { key: "opera", label: "Opera", scene: "浏览器", aliases: &["opera"] },
    BuiltinSceneApp { key: "vivaldi", label: "Vivaldi", scene: "浏览器", aliases: &["vivaldi"] },
    BuiltinSceneApp { key: "zen", label: "Zen Browser", scene: "浏览器", aliases: &["zen"] },
    BuiltinSceneApp { key: "dia", label: "Dia", scene: "浏览器", aliases: &["dia"] },
    BuiltinSceneApp { key: "comet", label: "Comet", scene: "浏览器", aliases: &["comet"] },
    BuiltinSceneApp { key: "360se", label: "360 浏览器", scene: "浏览器", aliases: &["360se", "360chrome"] },
    BuiltinSceneApp { key: "qqbrowser", label: "QQ 浏览器", scene: "浏览器", aliases: &["qqbrowser"] },
    BuiltinSceneApp { key: "quark", label: "夸克", scene: "浏览器", aliases: &["quark", "夸克"] },
];

pub(crate) fn scene_group_of(scene: &str) -> &'static str {
    match scene {
        "AI 对话" | "终端" | "代码编辑器" => "dev",
        "聊天" => "chat",
        _ => "general",
    }
}

pub(crate) fn default_scene_apps() -> Vec<DefaultSceneApp> {
    BUILTIN_SCENE_APPS
        .iter()
        .map(|entry| DefaultSceneApp {
            key: entry.key,
            label: entry.label,
            group: scene_group_of(entry.scene),
            aliases: entry.aliases,
        })
        .collect()
}

pub(crate) fn normalize_app_scene_key(app_name: &str) -> String {
    let lower = app_name.trim().to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

fn find_builtin_scene_app(key: &str) -> Option<&'static BuiltinSceneApp> {
    BUILTIN_SCENE_APPS
        .iter()
        .find(|entry| entry.key == key || entry.aliases.contains(&key))
}

/// 解析前台软件所属场景：优先采用用户在 `smartSceneAppOverrides` 中的归类，其次查内置名单，未命中一律走「通用」。
pub(crate) fn resolve_app_scene(
    app_name: &str,
    overrides: Option<&serde_json::Map<String, Value>>,
) -> &'static str {
    let key = normalize_app_scene_key(app_name);
    if key.is_empty() {
        return "通用";
    }
    let builtin = find_builtin_scene_app(&key);
    let override_group = overrides.and_then(|map| {
        map.get(&key)
            .or_else(|| builtin.and_then(|entry| map.get(entry.key)))
            .and_then(Value::as_str)
    });
    match override_group {
        Some("dev") => match builtin.map(|entry| entry.scene) {
            Some(scene @ ("AI 对话" | "终端" | "代码编辑器")) => scene,
            _ => "AI 对话",
        },
        Some("chat") => "聊天",
        Some("general") => match builtin.map(|entry| entry.scene) {
            Some(scene @ ("写作" | "浏览器")) => scene,
            _ => "通用",
        },
        _ => builtin.map_or("通用", |entry| entry.scene),
    }
}

/// 应用按前台软件判定的场景 → 训练时的场景标签。终端里口述的多半是在给 AI 编程助手提需求。
pub(crate) fn scene_tag(app_scene: &str) -> &'static str {
    match app_scene {
        "AI 对话" | "终端" => "assistant",
        "聊天" => "chat",
        "写作" => "writing",
        "代码编辑器" => "code",
        _ => "general",
    }
}