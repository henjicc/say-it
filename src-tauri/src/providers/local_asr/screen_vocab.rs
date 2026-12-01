//! 从实时屏幕上下文（窗口标题、鼠标选区/指向、屏幕 OCR）提取高置信专有名词，
//! 供本地 `Qwen3-ASR` 在当前听写会话内作为动态热词使用。
//!
//! 英文与中文采用独立配额（互不挤占）和不同策略：
//! - 英文：利用大小写、缩写、连字符等天然词边界全屏扫描并分层打分，剔除 URL、UUID、长代码标识符与 OCR 错拼。
//! - 中文：不做全屏分词（避免把新词切碎或塞入大量普通口语），仅提取边界明确的三类高置信短词：
//!   用户主动选中的短词、窗口标题/聊天对象短段、以及书名号/方括号/直角引号包裹的短专名。

use std::collections::{HashMap, HashSet};

const MAX_ENGLISH_TERMS: usize = 10;
const MAX_CHINESE_TERMS: usize = 6;

const POINTER_PREFIXES: &[&str] = &["鼠标", "光标", "选中", "悬停", "指向", "焦点", "指针", "选区"];
const SELECTION_PREFIXES: &[&str] = &["选中", "选区"];
const HEADER_PREFIXES: &[&str] = &[
    "应用:", "应用：", "窗口:", "窗口：", "标题:", "标题：", "网址:", "网址：", "路径:", "路径：",
    "文件:", "文件：",
];
const TITLE_PREFIXES: &[&str] = &["窗口:", "窗口：", "标题:", "标题："];

const EN_STOPWORDS: &[&str] = &[
    // 常见英文功能词与高频普通词
    "the", "and", "for", "with", "that", "this", "from", "are", "was", "were", "have", "has",
    "had", "not", "but", "you", "your", "our", "out", "can", "will", "just", "now", "all", "any",
    "new", "use", "using", "used", "get", "set", "add", "run", "one", "two", "see", "let", "may",
    "how", "what", "when", "where", "who", "why", "which", "more", "most", "some", "such", "only",
    "into", "over", "also", "then", "than", "them", "they", "their", "there", "here", "been",
    "being", "make", "made", "take", "like", "time", "work", "need", "want", "know", "think",
    "good", "best", "well", "back", "after", "before", "about", "above", "below", "under",
    "between", "through", "during", "without", "within", "along", "across", "around", "should",
    "would", "could", "might", "must", "shall", "does", "did", "doing", "done", "each", "every",
    "both", "few", "many", "much", "other", "another", "same", "very", "even", "still", "per",
    "if", "it", "its", "is", "in", "on", "at", "to", "of", "by", "or", "as", "an", "be", "do",
    "so", "up", "no", "ok", "okay", "yes", "once", "quick", "high", "low", "gen", "al",
    // 常见软件界面 / 窗口 / 开发工具高频通用词
    "file", "edit", "view", "help", "window", "tools", "selection", "terminal", "output", "debug",
    "console", "problems", "ports", "search", "replace", "open", "close", "save", "cancel",
    "delete", "copy", "paste", "undo", "redo", "next", "prev", "previous", "forward", "refresh",
    "reload", "home", "settings", "options", "preferences", "menu", "tab", "tabs", "panel",
    "sidebar", "bar", "top", "bottom", "left", "right", "center", "start", "stop", "pause",
    "play", "record", "send", "submit", "confirm", "apply", "reset", "clear", "filter", "sort",
    "list", "grid", "table", "row", "column", "item", "items", "type", "name", "value", "key",
    "status", "state", "mode", "level", "size", "width", "height", "color", "font", "style",
    "theme", "light", "dark", "auto", "default", "custom", "none", "true", "false", "null",
    "undefined", "error", "warning", "info", "success", "failed", "loading", "ready", "active",
    "enabled", "disabled", "show", "hide", "less", "recent", "history", "today", "yesterday",
    "ago", "min", "mins", "sec", "secs", "hour", "hours", "day", "days", "week", "month", "year",
    "http", "https", "www", "com", "org", "net", "edu", "gov", "html", "htm", "php", "asp",
    "exe", "dll", "lnk", "tmp", "log", "bak", "zip", "rar", "png", "jpg", "jpeg", "gif", "webp",
    "svg", "ico", "mp4", "mp3", "wav", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx",
    "src", "dist", "build", "bin", "lib", "var", "etc", "opt", "usr", "dev", "app", "apps",
    "inbox", "draft", "sent", "trash", "spam", "chat", "chats", "message", "messages", "reply",
    "share", "export", "import", "download", "upload", "update", "upgrade", "install", "uninstall",
    "login", "logout", "sign", "signin", "signup", "account", "profile", "user", "users", "admin",
    "ask", "anything", "thought", "thinking", "planning", "fast", "review", "changes", "diff",
    "commit", "push", "pull", "branch", "merge", "stash", "fetch", "clone", "fork", "agent",
    "manager", "explorer", "outline", "timeline", "extensions", "notifications", "files",
    "folder", "folders", "path", "line", "col", "utf", "crlf", "lf", "spaces", "code", "text",
    "data", "page", "pages", "docs", "note", "notes", "task", "tasks", "plan", "step", "steps",
    "test", "tests", "check", "checks", "runs", "version", "release", "beta", "alpha", "preview",
    "stable", "latest", "current", "input", "result", "results", "response", "request", "query",
    "prompt", "model", "models", "token", "tokens", "context", "system", "local", "cloud",
    "server", "client", "web", "site", "link", "links", "url", "button", "click", "drag", "drop",
    "scroll", "zoom", "focus", "hover", "press", "enter", "select", "selected", "checked",
    "unchecked", "toggle", "switch", "slider", "radio", "title", "header", "footer", "body",
    "content", "section", "group", "card", "modal", "dialog", "popup", "tooltip", "toast",
    "alert", "banner", "badge", "icon", "image", "video", "audio", "media", "screen", "desktop",
    "monitor", "display", "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct",
    "nov", "dec", "mon", "tue", "wed", "thu", "fri", "sat", "sun", "am", "pm", "utc", "gmt",
    "max", "avg", "sum", "count", "total", "rate", "ratio", "percent", "remove", "create", "read",
    "write", "post", "put", "patch", "head", "please", "thanks", "sorry", "hello", "hi", "bye",
    "hey", "accepted", "rejected", "pending", "running", "completed", "cancelled", "canceled",
    "skipped", "always", "never", "sometimes", "often", "usually", "almost", "already", "yet",
    "first", "second", "third", "last", "final", "initial", "primary", "secondary", "main",
    "master", "index", "root", "core", "common", "shared", "utils", "helper", "config", "setup",
    "init", "end", "begin", "finish", "exit", "quit", "public", "private", "static", "const",
    "function", "class", "struct", "enum", "trait", "impl", "pub", "mod", "return", "async",
    "await", "match", "string", "number", "bool", "boolean", "void", "object", "array",
    "execution", "rerun", "validate", "deploy", "trace", "bounding", "box", "recognizing",
    "explored", "component", "capabilities", "assistant", "native", "fine", "tuning", "microsoft",
    "edge", "chrome", "windowsterminal", "weixin", "notepad", "appdata", "readme", "agents",
    "typecheck", "project", "real", "temp", "premium", "node", "bottom-right", "top-right",
    "top-left", "bottom-left", "id", "db", "mp", "gb", "mb", "kb", "tb", "gib", "mib", "kib",
    "ms", "hz", "px", "em", "rem", "ts", "js", "py", "rs", "md", "go", "cs", "cc", "sh", "tsx",
    "jsx", "ai", "ui", "ux",
];

const LOWER_CAMEL_ALLOW: &[&str] = &[
    "macos", "ios", "ipad", "iphone", "icloud", "imac", "ebay", "openai",
];

const FILE_EXTS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "cpp", "cc", "cxx", "c", "h", "hpp",
    "go", "java", "kt", "swift", "rb", "php", "cs", "md", "txt", "json", "jsonl", "yaml", "yml",
    "toml", "xml", "html", "css", "scss", "less", "sql", "sh", "bat", "ps1", "cmd", "exe", "dll",
    "so", "dylib", "wasm", "gguf", "onnx", "bin", "pt", "pth", "safetensors", "log", "lock",
    "csv", "tsv", "png", "jpg", "jpeg", "webp", "svg", "gif", "mp4", "wav", "mp3", "pdf", "zip",
];

const ZH_STOPWORDS: &[&str] = &[
    "微信", "桌面", "设置", "首页", "返回", "取消", "确定", "保存", "删除", "编辑", "复制",
    "粘贴", "搜索", "历史", "记录", "新建", "打开", "关闭", "更多", "全部", "默认", "自定义",
    "通用", "个人", "工作区", "终端", "输出", "问题", "端口", "文件", "查看", "帮助", "窗口",
    "工具", "开始", "停止", "暂停", "继续", "重试", "刷新", "提交", "发送", "回复", "转发",
    "分享", "今天", "昨天", "刚刚", "已完成", "进行中", "待处理", "已取消", "本地", "云端",
    "模型", "上下文", "提示词", "热词", "识别", "润色", "翻译", "这个", "这里", "那个", "那里",
    "这样", "那样", "什么", "怎么", "为什么", "可以", "不是", "没有", "已经", "但是", "因为",
    "所以", "如果", "虽然", "然后", "或者", "以及", "关于", "目前", "现在", "之后", "之前",
    "应用", "标题", "内容", "页面", "列表", "详情", "状态", "信息", "结果", "数据", "资料",
    "更早", "新建标签页", "无标题", "记事本", "资源管理器",
];

struct EnCandidate {
    canonical: String,
    score: f32,
    max_tier: u8,
    count: usize,
    case_rank: (u8, u8),
}

/// 从当前屏幕上下文中提取适合注入本地 ASR `vocabulary` 的动态热词。
pub(crate) fn extract_screen_hotwords(screen_context: &str) -> Vec<String> {
    if screen_context.trim().is_empty() {
        return Vec::new();
    }
    let mut terms = extract_english_terms(screen_context, MAX_ENGLISH_TERMS);
    let zh_terms = extract_chinese_terms(screen_context, MAX_CHINESE_TERMS);
    let mut seen_lower: HashSet<String> = terms.iter().map(|t| t.to_lowercase()).collect();
    for zh in zh_terms {
        let key = zh.to_lowercase();
        if seen_lower.insert(key) {
            terms.push(zh);
        }
    }
    terms
}

fn line_tier(line: &str) -> u8 {
    let head: String = line.chars().take(16).collect();
    if POINTER_PREFIXES.iter().any(|p| head.contains(p)) {
        3
    } else if HEADER_PREFIXES.iter().any(|p| line.starts_with(p)) {
        2
    } else {
        1
    }
}

fn extract_english_terms(ctx: &str, max_terms: usize) -> Vec<String> {
    let mut tiers: [Vec<&str>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for raw_line in ctx.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let tier = line_tier(line);
        tiers[(tier - 1) as usize].push(line);
    }

    let mut candidates: HashMap<String, EnCandidate> = HashMap::new();

    for tier in [3u8, 2, 1] {
        for line in &tiers[(tier - 1) as usize] {
            let cleaned = strip_urls_and_uuids(line);
            for (tok, end_byte) in scan_ascii_tokens(&cleaned) {
                let after = &cleaned[end_byte..];
                if after.starts_with("...") || after.starts_with('…') || after.starts_with("..") {
                    continue;
                }
                if tok.contains('/') {
                    for part in tok.split('/').filter(|p| !p.is_empty()) {
                        add_en_candidate(&mut candidates, part, tier, -0.5, false);
                    }
                    continue;
                }
                if tok.contains('-') || tok.contains('_') {
                    let sep = if tok.contains('-') { '-' } else { '_' };
                    if sep == '-'
                        && !tok.contains('_')
                        && tok.len() <= 16
                        && tok.matches('-').count() == 1
                    {
                        add_en_candidate(&mut candidates, tok, tier, -0.5, false);
                    }
                    for part in tok.split(sep) {
                        if part.len() >= 3 && part.bytes().all(|b| b.is_ascii_alphabetic()) {
                            add_en_candidate(&mut candidates, part, tier, 0.5, true);
                        }
                    }
                } else {
                    add_en_candidate(&mut candidates, tok, tier, 0.0, false);
                }
            }
        }
    }

    let mut ranked: Vec<EnCandidate> = candidates.into_values().collect();
    ranked.sort_by(|a, b| {
        b.max_tier
            .cmp(&a.max_tier)
            .then_with(|| {
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| b.canonical.len().cmp(&a.canonical.len()))
            .then_with(|| a.canonical.cmp(&b.canonical))
    });

    let mut kept: Vec<EnCandidate> = Vec::new();
    for item in ranked {
        let low = item.canonical.to_lowercase();
        let skel = ocr_skeleton(&item.canonical);

        let is_dup = kept.iter().any(|existing| {
            let klow = existing.canonical.to_lowercase();
            let kskel = ocr_skeleton(&existing.canonical);
            if skel.len() >= 4
                && kskel.len() >= 4
                && (skel == kskel || levenshtein_le1(&skel, &kskel))
            {
                return true;
            }
            if low.len() >= 4 && !klow.contains('-') {
                let starts = klow.starts_with(&low) && klow.len() - low.len() <= 4;
                let ends = klow.ends_with(&low) && klow.len() - low.len() <= 3;
                if starts || ends {
                    return true;
                }
            }
            false
        });
        if is_dup {
            continue;
        }

        let replace_idx = kept.iter().position(|existing| {
            let klow = existing.canonical.to_lowercase();
            if klow.len() >= 4 && !low.contains('-') && item.max_tier >= existing.max_tier {
                let starts = low.starts_with(&klow) && low.len() - klow.len() <= 4;
                let ends = low.ends_with(&klow) && low.len() - klow.len() <= 3;
                starts || ends
            } else {
                false
            }
        });
        if let Some(idx) = replace_idx {
            kept[idx] = item;
        } else {
            kept.push(item);
        }
        if kept.len() >= max_terms {
            break;
        }
    }

    kept.into_iter().map(|item| item.canonical).collect()
}

fn add_en_candidate(
    candidates: &mut HashMap<String, EnCandidate>,
    raw_tok: &str,
    tier: u8,
    bonus: f32,
    from_sub: bool,
) {
    let mut tok = raw_tok.trim_matches(|c| matches!(c, '.' | '_' | '/' | '-'));
    if tok.is_empty() {
        return;
    }
    // 剥离已知扩展名及 OCR 识别走样的短扩展名（如 `.r5` / `.1og`）
    if let Some((base, ext)) = tok.rsplit_once('.') {
        let ext_low = ext.to_lowercase();
        if FILE_EXTS.contains(&ext_low.as_str())
            || (ext.len() <= 3 && ext.bytes().any(|b| b.is_ascii_digit()))
        {
            tok = base;
        }
    }
    if tok.is_empty() || is_en_garbage(tok, tier) {
        return;
    }
    let low = tok.to_lowercase();
    if EN_STOPWORDS.contains(&low.as_str()) {
        return;
    }

    let is_all_caps = tok.len() >= 2
        && tok.len() <= 8
        && tok
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && tok.bytes().any(|b| b.is_ascii_uppercase());
    let has_lower = tok.bytes().any(|b| b.is_ascii_lowercase());
    let has_upper = tok.bytes().any(|b| b.is_ascii_uppercase());
    let is_camel_pascal = has_lower && has_upper;
    let is_compound = tok.contains('-');
    let has_digit = tok.bytes().any(|b| b.is_ascii_digit());
    let is_all_lower = has_lower && !has_upper;

    if is_all_lower && !is_compound && !has_digit {
        if tier < 3 && !from_sub {
            return;
        }
        if tok.len() < 3 {
            return;
        }
    }

    let mut base_score = match tier {
        3 => 10.0,
        2 => 5.0,
        _ => 2.0,
    };
    if is_camel_pascal {
        base_score += 2.5;
    }
    if is_all_caps {
        base_score += 2.5;
    }
    if is_compound {
        base_score += 0.5;
    }
    if has_digit {
        base_score += 1.0;
    }
    base_score += bonus;

    let case_rank = (u8::from(is_camel_pascal || is_all_caps), tier);
    match candidates.get_mut(&low) {
        None => {
            candidates.insert(
                low,
                EnCandidate {
                    canonical: tok.to_string(),
                    score: base_score,
                    max_tier: tier,
                    count: 1,
                    case_rank,
                },
            );
        }
        Some(entry) => {
            entry.count += 1;
            entry.max_tier = entry.max_tier.max(tier);
            entry.score += base_score.min(3.0) / (1.0 + 0.35 * entry.count as f32);
            if case_rank > entry.case_rank {
                entry.canonical = tok.to_string();
                entry.case_rank = case_rank;
            }
        }
    }
}

fn is_en_garbage(tok: &str, tier: u8) -> bool {
    let bytes = tok.as_bytes();
    if bytes.len() < 2 || bytes.len() > 20 {
        return true;
    }
    if tok.contains('.') || tok.contains('_') || tok.matches('-').count() >= 3 {
        return true;
    }
    let letters = bytes.iter().filter(|b| b.is_ascii_alphabetic()).count();
    let digits = bytes.iter().filter(|b| b.is_ascii_digit()).count();
    if letters < 2 {
        return true;
    }
    if bytes.len() == 2 && bytes.iter().all(|b| b.is_ascii_lowercase()) {
        return true;
    }
    // 窗口边缘 OCR 裁掉首字母产生的双辅音开头残片（如 ssistant / ttings / rror）。
    if bytes.len() >= 4
        && bytes[0] == bytes[1]
        && bytes[0].is_ascii_lowercase()
        && !matches!(bytes[0], b'a' | b'e' | b'i' | b'o' | b'u')
        && bytes.iter().all(|b| b.is_ascii_lowercase())
    {
        return true;
    }
    // 十六进制哈希（>=6 位且含数字）
    let hex_body = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")).unwrap_or(tok);
    if hex_body.len() >= 6
        && digits > 0
        && hex_body.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return true;
    }
    // PID/ID/ERR + 纯数字
    let low = tok.to_lowercase();
    for prefix in ["pid", "id", "err", "hex", "mem", "cpu"] {
        if let Some(rest) = low.strip_prefix(prefix) {
            if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                return true;
            }
        }
    }
    // 字母与数字混排的 OCR 错拼（如 aistudi0、1mage、ComfyU10、H3ln）
    if !matches!(
        low.as_str(),
        "i18n" | "l10n" | "a11y" | "k8s" | "w3c" | "b2b" | "b2c" | "p2p" | "3d" | "2d" | "4k" | "8k"
    ) {
        for w in bytes.windows(3) {
            if w[0].is_ascii_lowercase() && w[1].is_ascii_digit() && w[2].is_ascii_lowercase() {
                return true;
            }
        }
        // 数字后紧跟 >=2 个小写字母（如 1mage, 3ln）
        for i in 0..bytes.len() {
            if bytes[i].is_ascii_digit()
                && i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_lowercase()
                && bytes[i + 2].is_ascii_lowercase()
            {
                return true;
            }
        }
    }
    // 末尾带 2 位以上数字的粘连词（保留常见精度/编码名：FP16、BF16、INT8、UTF8、BASE64、H264 等）
    if bytes.len() >= 3
        && bytes[bytes.len() - 1].is_ascii_digit()
        && bytes[bytes.len() - 2].is_ascii_digit()
    {
        let prefix: String = tok
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect::<String>()
            .to_lowercase();
        let rest: String = tok
            .chars()
            .skip_while(|c| c.is_ascii_alphabetic())
            .collect();
        let known_codec = matches!(
            prefix.as_str(),
            "fp" | "bf" | "int" | "nvfp" | "utf" | "base" | "x" | "arm" | "h" | "mpeg" | "mp"
                | "sha" | "md"
        ) && rest.bytes().all(|b| b.is_ascii_digit());
        if !known_codec {
            return true;
        }
    }
    if digits >= 2 && letters <= 3 && !bytes.iter().all(|b| !b.is_ascii_lowercase()) {
        return true;
    }

    // 非选区/指向来源的代码标识符过滤：全屏 OCR 里的 lowerCamelCase 几乎全是变量/函数名
    if tier < 3 {
        let starts_lower = bytes[0].is_ascii_lowercase();
        let has_later_upper = bytes[1..].iter().any(|b| b.is_ascii_uppercase());
        if starts_lower && has_later_upper && !LOWER_CAMEL_ALLOW.contains(&low.as_str()) {
            return true;
        }
        // 类似 BeA / evalCe（尾字母突兀大写）
        if bytes.len() >= 3
            && bytes[0].is_ascii_uppercase()
            && bytes[bytes.len() - 1].is_ascii_uppercase()
            && bytes[1..bytes.len() - 1]
                .iter()
                .all(|b| b.is_ascii_lowercase())
        {
            return true;
        }
        // 过长的大驼峰组件名（>15 字符）或末尾被截成 [a-z][A-Z][a-z] 的 OCR 片段（如 VideoEditTi）
        let has_camel_boundary = bytes
            .windows(2)
            .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase());
        if has_camel_boundary && bytes.len() > 15 {
            return true;
        }
        if bytes.len() >= 9
            && bytes[bytes.len() - 3].is_ascii_lowercase()
            && bytes[bytes.len() - 2].is_ascii_uppercase()
            && bytes[bytes.len() - 1].is_ascii_lowercase()
        {
            return true;
        }
    }

    // 长度 >=5 的全大写词里过滤无元音或明显 OCR 重复字母（如 HITTP）
    if bytes.len() >= 5 && bytes.iter().all(|b| b.is_ascii_uppercase()) {
        let known_caps = matches!(
            tok,
            "HTTPS" | "MYSQL" | "REDIS" | "LINUX" | "MACOS" | "LLAMA" | "FLASH" | "AUDIO" | "VIDEO"
        );
        if !known_caps {
            let has_vowel = bytes
                .iter()
                .any(|b| matches!(b, b'A' | b'E' | b'I' | b'O' | b'U' | b'Y'));
            if !has_vowel || tok.contains("TT") {
                return true;
            }
        }
    }

    false
}

/// 扫描字符串中的 ASCII 词元及其结束字节位置。
fn scan_ascii_tokens(s: &str) -> Vec<(&str, usize)> {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < len {
        if bytes[i].is_ascii_alphabetic() {
            let start = i;
            i += 1;
            while i < len {
                let b = bytes[i];
                if b.is_ascii_alphanumeric() {
                    i += 1;
                } else if matches!(b, b'.' | b'_' | b'/' | b'-')
                    && i + 1 < len
                    && bytes[i + 1].is_ascii_alphanumeric()
                {
                    i += 1;
                } else {
                    break;
                }
            }
            out.push((&s[start..i], i));
        } else {
            i += 1;
        }
    }
    out
}

/// 剥离 URL 与 UUID，避免网址短链或随机 ID 进入候选词。
fn strip_urls_and_uuids(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for piece in line.split_whitespace() {
        let low = piece.to_lowercase();
        let trimmed = piece.trim_matches(|c: char| {
            matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | ';' | '，' | '。')
        });
        let trimmed_low = trimmed.to_lowercase();
        if low.starts_with("http://")
            || low.starts_with("https://")
            || low.starts_with("www.")
            || trimmed_low.starts_with("http://")
            || trimmed_low.starts_with("https://")
            || trimmed_low.starts_with("www.")
            || is_uuid_like(trimmed)
        {
            out.push(' ');
            continue;
        }
        out.push_str(piece);
        out.push(' ');
    }
    out
}

fn is_uuid_like(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && parts[0].len() >= 6
        && parts[1].len() == 4
        && parts[2].len() == 4
        && parts[3].len() == 4
        && parts[4].len() >= 6
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// 将常见 PP-OCR 视觉混淆归一化，仅用于去重比较，不改变输出原文。
fn ocr_skeleton(s: &str) -> String {
    let lowered = s.to_lowercase().replace("rn", "m");
    let mut out = String::with_capacity(lowered.len());
    for c in lowered.chars() {
        match c {
            'm' => out.push('n'),
            '1' | 'l' => out.push('i'),
            '0' => out.push('o'),
            _ => out.push(c),
        }
    }
    out
}

fn levenshtein_le1(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (short, long) = if ab.len() <= bb.len() {
        (ab, bb)
    } else {
        (bb, ab)
    };
    if long.len() - short.len() > 1 {
        return false;
    }
    if short.len() == long.len() {
        return short
            .iter()
            .zip(long.iter())
            .filter(|(x, y)| x != y)
            .count()
            <= 1;
    }
    let (mut i, mut j, mut diffs) = (0, 0, 0);
    while i < short.len() && j < long.len() {
        if short[i] == long[j] {
            i += 1;
            j += 1;
        } else {
            diffs += 1;
            if diffs > 1 {
                return false;
            }
            j += 1;
        }
    }
    true
}

// ============================================================
// 中文高置信结构化提取（只收边界明确的 3 类短专名）
// ============================================================

fn extract_chinese_terms(ctx: &str, max_terms: usize) -> Vec<String> {
    let mut selection_terms = Vec::new();
    let mut title_terms = Vec::new();
    let mut quoted_terms = Vec::new();

    for raw_line in ctx.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let head: String = line.chars().take(12).collect();
        // 1. 用户主动选中的短词（不取“光标附近内容”，因为光标截取常常截断半句话）
        if SELECTION_PREFIXES.iter().any(|p| head.contains(p)) {
            if let Some(body) = strip_label_prefix(line) {
                for seg in body.split(|c: char| {
                    c.is_whitespace()
                        || matches!(
                            c,
                            '，' | '。' | '！' | '？' | '；' | '、' | '|' | '/' | '\\' | '(' | ')'
                                | '（' | '）' | '[' | ']' | '【' | '】' | '-' | '—'
                        )
                }) {
                    selection_terms.push(seg);
                }
            }
        }
        // 2. 窗口标题分段（聊天对象/群名、产品名、项目名）
        if TITLE_PREFIXES.iter().any(|p| line.starts_with(p)) {
            if let Some(body) = strip_label_prefix(line) {
                let body = strip_browser_tab_suffix(body);
                for seg in body.split(['-', '—', '|', '·', '/', '\\', ':', '：']) {
                    title_terms.push(seg);
                }
            }
        }
        // 3. 书名号 / 方括号 / 直角引号包裹的短专名
        collect_bracketed_segments(line, &mut quoted_terms);
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for seg in selection_terms
        .into_iter()
        .chain(title_terms)
        .chain(quoted_terms)
    {
        if let Some(clean) = normalize_zh_term(seg) {
            if seen.insert(clean.clone()) {
                out.push(clean);
                if out.len() >= max_terms {
                    break;
                }
            }
        }
    }
    out
}

fn strip_label_prefix(line: &str) -> Option<&str> {
    let idx = line.find(['：', ':'])?;
    let sep_len = line[idx..].chars().next()?.len_utf8();
    Some(line[idx + sep_len..].trim())
}

fn strip_browser_tab_suffix(title: &str) -> &str {
    if let Some(idx) = title.find("和另外") {
        title[..idx].trim()
    } else {
        title
    }
}

fn collect_bracketed_segments<'a>(line: &'a str, out: &mut Vec<&'a str>) {
    const PAIRS: &[(char, char)] = &[('《', '》'), ('【', '】'), ('「', '」'), ('『', '』')];
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (_, ch) = chars[i];
        if let Some((_, close)) = PAIRS.iter().find(|(open, _)| *open == ch) {
            let content_start = chars[i].0 + ch.len_utf8();
            let mut j = i + 1;
            while j < chars.len() && j - i <= 10 {
                if chars[j].1 == *close {
                    out.push(&line[content_start..chars[j].0]);
                    i = j;
                    break;
                }
                j += 1;
            }
        }
        i += 1;
    }
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

fn normalize_zh_term(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '：' | ':' | '·' | '-' | '—' | '|' | '/' | '\\' | '(' | ')' | '（' | '）'
                        | '[' | ']' | '【' | '】' | '「' | '」' | '《' | '》' | '"' | '\'' | '“' | '”'
                )
        })
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    let char_count = trimmed.chars().count();
    let zh_count = trimmed.chars().filter(|c| is_cjk(*c)).count();
    // 至少 2 个汉字，总长控制在 2..=6 字符（可含简短英文如 “星辰AI”）
    if zh_count < 2 || char_count > 6 {
        return None;
    }
    // 排除含空格、标点、明显口语助词/连词/介词的句子片段
    if trimmed.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '，' | '。' | '！' | '？' | '；' | '、' | '…' | ',' | '.' | '!' | '?' | ';' | ':' | '：'
                    | '的' | '了' | '吗' | '呢' | '吧' | '啊' | '哦' | '嗯' | '嘛' | '呀' | '着' | '过'
                    | '把' | '被' | '给' | '让' | '和' | '与' | '或' | '就' | '也' | '都' | '很' | '太'
                    | '不' | '没' | '在' | '从' | '到' | '向' | '对' | '请' | '我' | '你' | '他' | '她'
                    | '它' | '们' | '这' | '那'
            )
    }) {
        return None;
    }
    if ZH_STOPWORDS.contains(&trimmed) {
        return None;
    }
    Some(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_english_proper_nouns_and_filters_noise() {
        let screen = "\
应用：CodeStudio
窗口：Model Router - AtlasEngine...
鼠标指向：gemini-4-neon / gemini-4-hydrogen
正文：
访问 https://t.co/tyhvoTAj75 或追踪 078e64ff-1bec-43bc-8788-5f7124516abc
配置 DeepSeek、Anthropic、MiniMax 与 NVFP4 量化在 Blackwell 上运行
忽略 lowerCamelCase 的 cacheReadTokens、stagedProgress 以及 native_probe.r5 和 PID96884
OCR 错字 genini-4-neon 与 ComfyUl 应被 ComfyUI 和 Neon 合并去重
";
        let terms = extract_screen_hotwords(screen);
        assert!(terms.iter().any(|t| t.eq_ignore_ascii_case("neon")), "terms={terms:?}");
        assert!(terms.iter().any(|t| t.eq_ignore_ascii_case("hydrogen")), "terms={terms:?}");
        assert!(terms.iter().any(|t| t == "DeepSeek"), "terms={terms:?}");
        assert!(terms.iter().any(|t| t == "NVFP4"), "terms={terms:?}");
        assert!(terms.iter().any(|t| t == "Blackwell"), "terms={terms:?}");
        assert!(terms.iter().any(|t| t == "ComfyUI"), "terms={terms:?}");
        // URL 短链、UUID、截断标题、小驼峰代码变量、PID、OCR 重复错字都应被过滤
        assert!(!terms.iter().any(|t| t.contains("tyhvo")));
        assert!(!terms.iter().any(|t| t.contains("078e64ff")));
        assert!(!terms.iter().any(|t| t == "AtlasEngine"));
        assert!(!terms.iter().any(|t| t == "cacheReadTokens"));
        assert!(!terms.iter().any(|t| t == "stagedProgress"));
        assert!(!terms.iter().any(|t| t.contains("PID96884")));
        assert!(!terms.iter().any(|t| t == "ComfyUl"));
        assert!(!terms.iter().any(|t| t == "genini"));
    }

    #[test]
    fn extracts_high_confidence_chinese_terms_without_splitting_body() {
        let screen = "\
应用：WeChat
窗口：星辰AI - 产品评审群 和另外 3 个页面 - Microsoft Edge
选中文本：胶片页
光标附近内容：果要调大会直接变慢
正文：
推荐查看《依标教学》与【主题配色】以及「设计控制卡」，但忽略「这个」和「在对话里提起」。
这里有一段普通的中文正文不应该被整句切进热词里。
";
        let terms = extract_screen_hotwords(screen);
        assert!(terms.iter().any(|t| t == "胶片页"), "terms={terms:?}");
        assert!(terms.iter().any(|t| t == "星辰AI"), "terms={terms:?}");
        assert!(terms.iter().any(|t| t == "产品评审群"), "terms={terms:?}");
        assert!(terms.iter().any(|t| t == "依标教学"), "terms={terms:?}");
        assert!(terms.iter().any(|t| t == "主题配色"), "terms={terms:?}");
        assert!(terms.iter().any(|t| t == "设计控制卡"), "terms={terms:?}");
        // 光标截断碎片、代词、带介词短句不应进入
        assert!(!terms.iter().any(|t| t.contains("果要调")));
        assert!(!terms.iter().any(|t| t == "这个"));
        assert!(!terms.iter().any(|t| t.contains("在对话")));
    }

    #[test]
    fn enforces_separate_english_and_chinese_budgets() {
        let screen = "\
窗口：甲乙丙 - 丁戊己 - 庚辛壬
选中文本：子丑寅 卯辰巳 午未申 酉戌亥
正文：
Alpha Bravo Charlie Delta Echo Foxtrot Golf Hotel India Juliet Kilo Lima Mike November Oscar Papa Quebec Romeo Sierra Tango
《星河》《月影》《云海》《松风》
";
        let terms = extract_screen_hotwords(screen);
        let zh_count = terms.iter().filter(|t| t.chars().any(is_cjk)).count();
        let en_count = terms.len() - zh_count;
        assert!(en_count <= MAX_ENGLISH_TERMS, "en_count={en_count}, terms={terms:?}");
        assert!(zh_count <= MAX_CHINESE_TERMS, "zh_count={zh_count}, terms={terms:?}");
        assert!(en_count > 0 && zh_count > 0);
    }
}
