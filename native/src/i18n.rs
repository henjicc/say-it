//! 全平台三语国际化（简体中文 / 繁體中文 / English）。
//! 静态二分表由构建脚本 `native/i18n.mjs` 合并官方前端三语词表与原生补充词表生成，
//! 未命中静态表时通过结构化模式匹配处理带参数的动态界面文案，未知用户内容原样透传。
use std::{
    borrow::Cow,
    sync::atomic::{AtomicU8, Ordering},
};

include!(concat!(env!("OUT_DIR"), "/i18n-catalog.rs"));

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Locale {
    #[default]
    ZhHans = 0,
    ZhHant = 1,
    En = 2,
}

impl Locale {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::ZhHant,
            2 => Self::En,
            _ => Self::ZhHans,
        }
    }
}

static ACTIVE: AtomicU8 = AtomicU8::new(0);

pub fn current() -> Locale {
    Locale::from_u8(ACTIVE.load(Ordering::Relaxed))
}

pub fn set_active(locale: Locale) {
    ACTIVE.store(locale as u8, Ordering::Relaxed);
}

pub fn resolve(pref: &str) -> Locale {
    let normalized = pref.trim();
    if normalized.is_empty() || normalized.eq_ignore_ascii_case("system") {
        return detect_system_locale();
    }
    let lower = normalized.to_ascii_lowercase().replace('_', "-");
    if lower == "zh-hant"
        || lower.starts_with("zh-tw")
        || lower.starts_with("zh-hk")
        || lower.starts_with("zh-mo")
        || lower.contains("hant")
    {
        Locale::ZhHant
    } else if lower == "zh" || lower.starts_with("zh-") {
        Locale::ZhHans
    } else {
        Locale::En
    }
}

pub fn detect_system_locale() -> Locale {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let lang = unsafe { GetUserDefaultUILanguage() };
        let primary = lang & 0x03ff;
        let sub = (lang >> 10) & 0x3f;
        if primary == 0x04 {
            // 0x01 = zh-TW, 0x03 = zh-HK, 0x05 = zh-MO
            if matches!(sub, 0x01 | 0x03 | 0x05) {
                Locale::ZhHant
            } else {
                Locale::ZhHans
            }
        } else {
            Locale::En
        }
    }
    #[cfg(not(windows))]
    {
        for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(key)
                && !val.trim().is_empty()
                && !val.eq_ignore_ascii_case("c")
                && !val.eq_ignore_ascii_case("posix")
            {
                let tag = val.split('.').next().unwrap_or(&val);
                return resolve(tag);
            }
        }
        Locale::En
    }
}

pub fn tr3<'a>(zh_hans: &'a str, zh_hant: &'a str, en: &'a str) -> &'a str {
    match current() {
        Locale::ZhHans => zh_hans,
        Locale::ZhHant => zh_hant,
        Locale::En => en,
    }
}

pub fn t(s: &str) -> Cow<'_, str> {
    t_for(current(), s)
}

pub fn t_for(locale: Locale, s: &str) -> Cow<'_, str> {
    if locale == Locale::ZhHans || s.is_empty() {
        return Cow::Borrowed(s);
    }
    if let Some(hit) = lookup(locale, s) {
        return Cow::Borrowed(hit);
    }
    if let Some(formatted) = translate_formatted(locale, s) {
        return Cow::Owned(formatted);
    }
    Cow::Borrowed(s)
}

fn lookup(locale: Locale, s: &str) -> Option<&'static str> {
    CATALOG
        .binary_search_by(|(zh, _, _)| zh.cmp(&s))
        .ok()
        .map(|i| match locale {
            Locale::ZhHans => CATALOG[i].0,
            Locale::ZhHant => CATALOG[i].1,
            Locale::En => CATALOG[i].2,
        })
}

fn strip_surround<'a>(s: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    s.strip_prefix(prefix)?.strip_suffix(suffix)
}

fn split_pattern<'a>(s: &'a str, prefix: &str, mid: &str, suffix: &str) -> Option<(&'a str, &'a str)> {
    let rest = strip_surround(s, prefix, suffix)?;
    rest.split_once(mid)
}

fn pick(locale: Locale, hant: String, en: String) -> String {
    match locale {
        Locale::ZhHant => hant,
        Locale::En => en,
        Locale::ZhHans => hant,
    }
}

fn is_number_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn translate_formatted(locale: Locale, s: &str) -> Option<String> {
    let sub = |inner: &str| t_for(locale, inner).into_owned();
    if let Some(size) = strip_surround(s, "此包仅含模型清单，还需下载 ", " 的权重文件。") {
        return Some(pick(locale, format!("此套件僅含模型清單，還需下載 {size} 的權重檔案。"), format!("This package contains only the manifest. Download {size} of model weights to install it.")));
    }
    if let Some(name) = s.strip_suffix(" 已安装") {
        return Some(pick(locale, format!("{name} 已安裝"), format!("{name} is already installed")));
    }

    // 常见计数与单位短语（仅匹配纯数字前缀，避免劫持以单位结尾的整句）
    if let Some(n) = s.strip_suffix(" 个") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 個"), n.to_owned()));
    }
    if let Some(n) = s.strip_suffix(" 个软件") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 個軟體"), format!("{n} apps")));
    }
    if let Some(n) = s.strip_suffix(" 条") && is_number_token(n) {
        return Some(pick(
            locale,
            format!("{n} 條"),
            if n == "1" {
                "1 item".into()
            } else {
                format!("{n} items")
            },
        ));
    }
    if let Some(n) = s.strip_suffix(" 字") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 字"), format!("{n} chars")));
    }
    if let Some(n) = s.strip_suffix(" 秒") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 秒"), format!("{n}s")));
    }
    if let Some(n) = s.strip_suffix(" 分钟") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 分鐘"), format!("{n} min")));
    }
    if let Some(n) = s.strip_suffix(" 小时") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 小時"), format!("{n}h")));
    }
    if let Some(n) = s.strip_suffix(" 行") && is_number_token(n) {
        return Some(pick(
            locale,
            format!("{n} 行"),
            if n == "1" {
                "1 line".into()
            } else {
                format!("{n} lines")
            },
        ));
    }
    if let Some(n) = s.strip_suffix(" 项需要处理") && is_number_token(n) {
        return Some(pick(
            locale,
            format!("{n} 項需要處理"),
            format!("{n} items need attention"),
        ));
    }
    if let Some((a, b)) = split_pattern(s, "", " / ", " 字符") {
        return Some(pick(
            locale,
            format!("{a} / {b} 字元"),
            format!("{a} / {b} chars"),
        ));
    }
    if let Some((h, m)) = split_pattern(s, "", " 小时 ", " 分") {
        return Some(pick(
            locale,
            format!("{h} 小時 {m} 分"),
            format!("{h}h {m}m"),
        ));
    }
    if let Some(n) = strip_surround(s, "·  ", " 句") {
        return Some(pick(
            locale,
            format!("·  {n} 句"),
            format!("·  {n} segments"),
        ));
    }
    if let Some(n) = strip_surround(s, "共 ", " 条字幕") {
        return Some(pick(
            locale,
            format!("共 {n} 條字幕"),
            format!("{n} subtitles"),
        ));
    }
    if let Some(n) = strip_surround(s, "管理 (", ")") {
        return Some(pick(locale, format!("管理 ({n})"), format!("Manage ({n})")));
    }
    if let Some(n) = strip_surround(s, "回收站 (", ")") {
        return Some(pick(locale, format!("回收站 ({n})"), format!("Trash ({n})")));
    }
    if let Some(n) = strip_surround(s, "模板 (", ")") {
        return Some(pick(
            locale,
            format!("模板 ({n})"),
            format!("Templates ({n})"),
        ));
    }
    if let Some(n) = strip_surround(s, "短语列表（", "）") {
        return Some(pick(
            locale,
            format!("短語列表（{n}）"),
            format!("Snippets ({n})"),
        ));
    }
    if let Some(n) = strip_surround(s, "查找替换（", " 条）") {
        return Some(pick(
            locale,
            format!("尋找取代（{n} 條）"),
            format!("Find & Replace ({n})"),
        ));
    }
    if let Some(n) = strip_surround(s, "搜索 ", " 条查找替换词条…") {
        return Some(pick(
            locale,
            format!("搜尋 {n} 條尋找取代詞條…"),
            format!("Search {n} find & replace rules…"),
        ));
    }
    if let Some(n) = strip_surround(s, "显示更多（还有 ", " 条）") {
        return Some(pick(
            locale,
            format!("顯示更多（還有 {n} 條）"),
            format!("Show more ({n} remaining)"),
        ));
    }
    if let Some(n) = strip_surround(s, "已覆写 ", " 项") {
        return Some(pick(
            locale,
            format!("已覆寫 {n} 項"),
            format!("{n} overrides"),
        ));
    }
    if let Some(n) = strip_surround(s, "连击 ", " 次") {
        return Some(pick(
            locale,
            format!("連擊 {n} 次"),
            format!("{n}× clicks"),
        ));
    }
    if let Some(n) = strip_surround(s, "左键连击 ", " 次") {
        return Some(pick(
            locale,
            format!("左鍵連擊 {n} 次"),
            format!("Left-click {n}×"),
        ));
    }
    if let Some(n) = strip_surround(s, "左键快速连击 ", " 次…") {
        return Some(pick(
            locale,
            format!("左鍵快速連擊 {n} 次…"),
            format!("Rapidly left-click {n}×…"),
        ));
    }
    if let Some(n) = s.strip_prefix("备用 ") {
        return Some(pick(
            locale,
            format!("備用 {n}"),
            format!("Alternate {n}"),
        ));
    }
    if let Some(x) = s.strip_prefix("说话人 ") {
        return Some(pick(
            locale,
            format!("說話人 {x}"),
            format!("Speaker {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("听写方案 ") {
        return Some(pick(
            locale,
            format!("聽寫方案 {x}"),
            format!("Profile {x}"),
        ));
    }
    if let Some(n) = s.strip_prefix("识别 ") {
        return Some(pick(locale, format!("辨識 {n}"), format!("ASR {n}")));
    }
    if let Some(n) = s.strip_prefix("翻译 ") {
        return Some(pick(locale, format!("翻譯 {n}"), format!("MT {n}")));
    }
    if let Some(n) = s.strip_prefix("大模型 ") {
        return Some(pick(locale, format!("大模型 {n}"), format!("LLM {n}")));
    }
    if let Some(n) = s.strip_prefix("全部 ") {
        return Some(pick(locale, format!("全部 {n}"), format!("All {n}")));
    }
    if let Some(n) = s.strip_prefix("未显示 ") {
        return Some(pick(locale, format!("未顯示 {n}"), format!("Hidden {n}")));
    }
    if let Some(n) = s.strip_prefix("＋ 添加模型 · ") {
        return Some(pick(
            locale,
            format!("＋ 新增模型 · {n}"),
            format!("+ Add Model · {n}"),
        ));
    }

    // 版本与软件更新
    if let Some(v) = strip_surround(s, "版本 ", " · 测试版") {
        return Some(pick(
            locale,
            format!("版本 {v} · 測試版"),
            format!("Version {v} · Beta"),
        ));
    }
    if let Some(v) = s.strip_prefix("版本 ")
        && !v.is_empty()
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+' | b'_'))
    {
        return Some(pick(locale, format!("版本 {v}"), format!("Version {v}")));
    }
    if let Some(v) = s.strip_prefix("说吧! v") {
        return Some(pick(
            locale,
            format!("說吧! v{v}"),
            format!("SayIt v{v}"),
        ));
    }
    if let Some(n) = strip_surround(s, "再点 ", " 次开启开发者模式") {
        return Some(pick(
            locale,
            format!("再點 {n} 次開啟開發者模式"),
            format!("Tap {n} more times to enable Developer Mode"),
        ));
    }
    if let Some((a, b)) = split_pattern(s, "当前 v", " → v", "") {
        return Some(pick(
            locale,
            format!("目前 v{a} → v{b}"),
            format!("Current v{a} → v{b}"),
        ));
    }
    if let Some(d) = s.strip_prefix("发布于 ") {
        return Some(pick(
            locale,
            format!("發佈於 {d}"),
            format!("Released {d}"),
        ));
    }
    if let Some(src) = s.strip_prefix("源：") {
        let src_t = sub(src);
        return Some(pick(
            locale,
            format!("來源：{src_t}"),
            format!("Source: {src_t}"),
        ));
    }
    if let Some(v) = s.strip_prefix("安装 v") {
        return Some(pick(
            locale,
            format!("安裝 v{v}"),
            format!("Install v{v}"),
        ));
    }
    if let Some(v) = s.strip_prefix("更新 v") {
        return Some(pick(
            locale,
            format!("更新 v{v}"),
            format!("Update v{v}"),
        ));
    }
    if let Some(v) = strip_surround(s, "新版本 v", " 安装包已校验就绪，点击立即安装") {
        return Some(pick(
            locale,
            format!("新版本 v{v} 安裝套件已驗證就緒，點擊立即安裝"),
            format!("v{v} installer verified and ready. Click to install."),
        ));
    }
    if let Some((v, pct)) = split_pattern(s, "正在下载 v", "（", "%）") {
        return Some(pick(
            locale,
            format!("正在下載 v{v}（{pct}%）"),
            format!("Downloading v{v} ({pct}%)"),
        ));
    }
    if let Some(v) = strip_surround(s, "发现新版本 v", "，点击查看更新说明并下载") {
        return Some(pick(
            locale,
            format!("發現新版本 v{v}，點擊檢視更新說明並下載"),
            format!("v{v} available — click to view release notes and download"),
        ));
    }
    if let Some((sizes, pct)) = split_pattern(s, "正在下载并校验安装包… ", "（", "%）") {
        return Some(pick(
            locale,
            format!("正在下載並驗證安裝套件… {sizes}（{pct}%）"),
            format!("Downloading & verifying installer… {sizes} ({pct}%)"),
        ));
    }

    // 输入法与插件
    if let Some(tier) = strip_surround(s, "水杉第二代 ONNX（", "）已就绪，使用本机 CPU。") {
        return Some(pick(
            locale,
            format!("水杉第二代 ONNX（{tier}）已就緒，使用本機 CPU。"),
            format!("Metasequoia v2 ONNX ({tier}) ready on local CPU."),
        ));
    }
    if let Some(err) = s.strip_prefix("水杉神经重排模型未就绪：") {
        return Some(pick(
            locale,
            format!("水杉神經重排模型未就緒：{err}"),
            format!("Metasequoia neural reranker unavailable: {err}"),
        ));
    }
    if let Some(pct) = strip_surround(s, "正在下载输入法资源（", "）") {
        return Some(pick(
            locale,
            format!("正在下載輸入法資源（{pct}）"),
            format!("Downloading IME assets ({pct})"),
        ));
    }
    if let Some((file, pct)) = split_pattern(s, "正在下载 ", "（", "）") {
        return Some(pick(
            locale,
            format!("正在下載 {file}（{pct}）"),
            format!("Downloading {file} ({pct})"),
        ));
    }
    if let Some(n) = strip_surround(s, "已保护 ", " 个 Cookie，登录会话已保存。") {
        return Some(pick(
            locale,
            format!("已保護 {n} 個 Cookie，登入工作階段已儲存。"),
            format!("Protected {n} cookies; sign-in session saved."),
        ));
    }
    if let Some(host) = s.strip_prefix("访问域名：") {
        return Some(pick(
            locale,
            format!("存取網域：{host}"),
            format!("Allowed hosts: {host}"),
        ));
    }
    if let Some(caps) = s.strip_prefix("功能：") {
        let caps_t = sub(caps);
        return Some(pick(
            locale,
            format!("功能：{caps_t}"),
            format!("Capabilities: {caps_t}"),
        ));
    }
    if let Some(perms) = s.strip_prefix("权限：") {
        let perms_t = sub(perms);
        return Some(pick(
            locale,
            format!("權限：{perms_t}"),
            format!("Permissions: {perms_t}"),
        ));
    }
    if let Some(name) = strip_surround(s, "插件将执行“", "”。是否继续？") {
        return Some(pick(
            locale,
            format!("外掛將執行「{name}」。是否繼續？"),
            format!("The plugin will run \"{name}\". Continue?"),
        ));
    }
    if let Some(name) = strip_surround(
        s,
        "确认卸载“",
        "”吗？插件代码和插件数据会被删除，非敏感配置和本地加密凭据会保留，重新安装后可继续使用。",
    ) {
        return Some(pick(
            locale,
            format!(
                "確認卸載「{name}」嗎？外掛程式碼和外掛資料會被刪除，非敏感設定和本機加密憑證會保留，重新安裝後可繼續使用。"
            ),
            format!(
                "Uninstall \"{name}\"? Plugin code and data will be removed, while non-sensitive config and encrypted credentials are kept for reinstall."
            ),
        ));
    }
    if let Some(x) = s.strip_prefix("将替换已安装的 ") {
        return Some(pick(
            locale,
            format!("將取代已安裝的 {x}"),
            format!("Will replace installed {x}"),
        ));
    }
    if let Some(x) = strip_surround(s, "使用", "已保存的密钥") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("使用{xt}已儲存的金鑰"),
            format!("Use saved key from {xt}"),
        ));
    }
    if let Some(x) = strip_surround(s, "使用已保存的 ", " 密钥") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("使用已儲存的 {xt} 金鑰"),
            format!("Use saved {xt} key"),
        ));
    }

    // 确认弹窗与状态提示
    if let Some(x) = strip_surround(s, "正在录制（", "）") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("正在錄製（{xt}）"),
            format!("Recording ({xt})"),
        ));
    }
    if let Some(x) = s.strip_prefix("系统音频 · ") {
        return Some(pick(
            locale,
            format!("系統音訊 · {x}"),
            format!("System Audio · {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("深度思考：") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("深度思考：{xt}"),
            format!("Deep Thinking: {xt}"),
        ));
    }
    if let Some(x) = s.strip_prefix("粘贴 ") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("貼上 {xt}"),
            format!("Paste {xt}"),
        ));
    }
    if let Some(x) = strip_surround(s, "获取 ", " API Key") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("取得 {xt} API Key"),
            format!("Get {xt} API Key"),
        ));
    }
    if let Some(x) = s.strip_prefix("已就绪 · ") {
        return Some(pick(
            locale,
            format!("已就緒 · {x}"),
            format!("Ready · {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("别名：") {
        return Some(pick(
            locale,
            format!("別名：{x}"),
            format!("Aliases: {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("黑名单：") {
        return Some(pick(
            locale,
            format!("黑名單：{x}"),
            format!("Exclusions: {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("削波样本：") {
        return Some(pick(
            locale,
            format!("削波樣本：{x}"),
            format!("Clipped samples: {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("当前表达偏好：") {
        return Some(pick(
            locale,
            format!("目前表達偏好：{x}"),
            format!("Active style preference: {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("待确认偏好：") {
        return Some(pick(
            locale,
            format!("待確認偏好：{x}"),
            format!("Pending preference: {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("新增常用词：") {
        return Some(pick(
            locale,
            format!("新增常用詞：{x}"),
            format!("Add hotwords: {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("更新个人背景：") {
        return Some(pick(
            locale,
            format!("更新個人背景：{x}"),
            format!("Update personal context: {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("新增自动替换：") {
        return Some(pick(
            locale,
            format!("新增自動取代：{x}"),
            format!("Add replacements: {x}"),
        ));
    }
    if let Some(x) = strip_surround(s, "使用 ", " 优化字幕") {
        return Some(pick(
            locale,
            format!("使用 {x} 最佳化字幕"),
            format!("Optimize subtitles with {x}"),
        ));
    }
    if let Some(x) = strip_surround(s, "将字幕和热词发给 ", "，可能产生费用") {
        return Some(pick(
            locale,
            format!("將字幕和熱詞發給 {x}，可能產生費用"),
            format!("Sends subtitles and hotwords to {x}; fees may apply"),
        ));
    }
    if let Some((n, key)) = split_pattern(s, "立即运行 ", " 条已启用的本地规则（", " 可撤销）") {
        return Some(pick(
            locale,
            format!("立即執行 {n} 條已啟用的本機規則（{key} 可復原）"),
            format!("Run {n} enabled local rules now ({key} to undo)"),
        ));
    }
    if let Some(m) = strip_surround(s, "包含输入文本，将在 ", " 分钟内自动关闭。") {
        return Some(pick(
            locale,
            format!("包含輸入文字，將在 {m} 分鐘內自動關閉。"),
            format!("Includes transcript text; turns off automatically within {m} min."),
        ));
    }
    if let Some(x) = s.strip_suffix(" · 添加大模型") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("{xt} · 新增大模型"),
            format!("{xt} · Add LLM"),
        ));
    }
    if let Some(x) = s.strip_suffix(" · 云端") {
        return Some(pick(locale, format!("{x} · 雲端"), format!("{x} · Cloud")));
    }
    if let Some(x) = s.strip_suffix(" · 发送可能收费") {
        return Some(pick(
            locale,
            format!("{x} · 傳送可能收費"),
            format!("{x} · Usage fees may apply"),
        ));
    }
    if let Some(x) = s.strip_suffix("（当前模型不支持）") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("{xt}（目前模型不支援）"),
            format!("{xt} (unsupported by current model)"),
        ));
    }
    if let Some(x) = s.strip_suffix("（重录）") {
        return Some(pick(
            locale,
            format!("{x}（重錄）"),
            format!("{x} (re-record)"),
        ));
    }
    if let Some(x) = s.strip_suffix("（不可用）") {
        return Some(pick(
            locale,
            format!("{x}（不可用）"),
            format!("{x} (unavailable)"),
        ));
    }
    if let Some(x) = s.strip_suffix("（副本）") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("{xt}（副本）"),
            format!("{xt} (Copy)"),
        ));
    }
    if let Some(x) = s.strip_suffix("（已恢复）") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("{xt}（已恢復）"),
            format!("{xt} (Restored)"),
        ));
    }
    if let Some(x) = s.strip_prefix("启用快捷短语 ") {
        return Some(pick(
            locale,
            format!("啟用快捷短語 {x}"),
            format!("Enable snippet {x}"),
        ));
    }
    if let Some(x) = s.strip_prefix("删除热词 ") {
        return Some(pick(
            locale,
            format!("刪除熱詞 {x}"),
            format!("Delete hotword {x}"),
        ));
    }
    if let Some(n) = strip_surround(s, "第 ", " 个热词的权重") {
        return Some(pick(
            locale,
            format!("第 {n} 個熱詞的權重"),
            format!("Weight for hotword #{n}"),
        ));
    }
    if let Some(n) = strip_surround(s, "第 ", " 个热词") {
        return Some(pick(
            locale,
            format!("第 {n} 個熱詞"),
            format!("Hotword #{n}"),
        ));
    }
    if let Some(x) = s.strip_prefix("编辑 ") {
        return Some(pick(locale, format!("編輯 {x}"), format!("Edit {x}")));
    }
    if let Some(x) = s.strip_prefix("删除 ") {
        return Some(pick(locale, format!("刪除 {x}"), format!("Delete {x}")));
    }
    if let Some(x) = s.strip_prefix("插入 ") {
        let xt = sub(x);
        return Some(pick(locale, format!("插入 {xt}"), format!("Insert {xt}")));
    }
    if let Some(x) = s.strip_prefix("增加") && !x.is_empty() && !x.starts_with(' ') {
        let xt = sub(x);
        return Some(pick(locale, format!("增加{xt}"), format!("Increase {xt}")));
    }
    if let Some(x) = s.strip_prefix("减少") && !x.is_empty() && !x.starts_with(' ') {
        let xt = sub(x);
        return Some(pick(locale, format!("減少{xt}"), format!("Decrease {xt}")));
    }
    if let Some(x) = s.strip_prefix("试听") && !x.is_empty() {
        let xt = sub(x);
        return Some(pick(locale, format!("試聽{xt}"), format!("Preview {xt}")));
    }
    if let Some(x) = s.strip_prefix("移至") && !x.is_empty() {
        let xt = sub(x);
        return Some(pick(locale, format!("移至{xt}"), format!("Move to {xt}")));
    }
    if let Some(x) = s.strip_prefix("添加软件到") && !x.is_empty() {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("新增軟體到{xt}"),
            format!("Add app to {xt}"),
        ));
    }
    if let Some(x) = s.strip_prefix("添加到") && !x.is_empty() {
        let xt = sub(x);
        return Some(pick(locale, format!("新增到{xt}"), format!("Add to {xt}")));
    }
    if let Some(g) = strip_surround(s, "跟随全局（达到 ", " 字符）") {
        return Some(pick(
            locale,
            format!("跟隨全域（達到 {g} 字元）"),
            format!("Follow global (≥ {g} chars)"),
        ));
    }
    if let Some(n) = strip_surround(
        s,
        "少于 ",
        " 个字符时只做本地处理。自动识别选区指令或在非输入区域提问时不受此限制。",
    ) {
        return Some(pick(
            locale,
            format!("少於 {n} 個字元時只做本機處理。自動辨識選區指令或在非輸入區域提問時不受此限制。"),
            format!("Uses local processing below {n} characters. Selection commands and questions outside input fields are exempt."),
        ));
    }
    if let Some(k) = strip_surround(s, "默认单击 ", " 即可开始说话，也可随时录成其他键。") {
        return Some(pick(
            locale,
            format!("預設單擊 {k} 即可開始說話，也可隨時錄成其他鍵。"),
            format!("Tap {k} by default to start dictating, or record any other key."),
        ));
    }
    if let Some(x) = strip_surround(s, "已检测到 ", "，点击下方按钮登记并探测连接") {
        return Some(pick(
            locale,
            format!("已偵測到 {x}，點擊下方按鈕登記並探測連線"),
            format!("Detected {x}. Click below to register and test connection."),
        ));
    }
    if let Some(x) = s.strip_suffix(" 需要先完成登录授权") {
        return Some(pick(
            locale,
            format!("{x} 需要先完成登入授權"),
            format!("{x} requires sign-in authorization first"),
        ));
    }
    if let Some(x) = s.strip_prefix("请先填写 ") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("請先填寫 {xt}"),
            format!("Please enter {xt}"),
        ));
    }
    if let Some(x) = s.strip_prefix("未在列表中找到，可手动添加 ") {
        return Some(pick(
            locale,
            format!("未在列表中找到，可手動新增 {x}"),
            format!("Not in list — add {x} manually"),
        ));
    }
    if let Some(x) = strip_surround(s, "确认删除“", "”吗？移入回收站后仍可找回。") {
        return Some(pick(
            locale,
            format!("確認刪除「{x}」嗎？移入回收站後仍可找回。"),
            format!("Delete \"{x}\"? You can restore it from Trash."),
        ));
    }
    if let Some(x) = strip_surround(s, "确认彻底删除“", "”吗？此操作无法撤销。") {
        return Some(pick(
            locale,
            format!("確認徹底刪除「{x}」嗎？此操作無法復原。"),
            format!("Permanently delete \"{x}\"? This cannot be undone."),
        ));
    }
    if let Some(x) = strip_surround(s, "确认恢复“", "”的默认内容吗？当前修改将丢失。") {
        return Some(pick(
            locale,
            format!("確認恢復「{x}」的預設內容嗎？目前修改將遺失。"),
            format!("Reset \"{x}\" to default? Current edits will be lost."),
        ));
    }
    if let Some(x) = strip_surround(s, "确定删除听写方案“", "”吗？此操作不可撤销。") {
        return Some(pick(
            locale,
            format!("確定刪除聽寫方案「{x}」嗎？此操作不可復原。"),
            format!("Delete dictation profile \"{x}\"? This cannot be undone."),
        ));
    }
    if let Some(x) = strip_surround(s, "确定删除“", "”吗？已保存的配置会一并移除。") {
        return Some(pick(
            locale,
            format!("確定刪除「{x}」嗎？已儲存的設定會一併移除。"),
            format!("Delete \"{x}\"? Saved settings will be removed."),
        ));
    }
    if let Some(m) = strip_surround(s, "提交后会将文本和指令发送给 ", "，可能收费。") {
        return Some(pick(
            locale,
            format!("提交後會將文字和指令傳送給 {m}，可能收費。"),
            format!("Submitting sends text and instructions to {m}. Fees may apply."),
        ));
    }
    if let Some(m) = s.strip_prefix("仅使用已选云端模型，识别会发送音频，可能收费。") {
        return Some(pick(
            locale,
            format!("僅使用已選雲端模型，辨識會傳送音訊，可能收費。{m}"),
            format!("Uses selected cloud models only; sends audio (fees may apply). {m}"),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "纯本地已生效，但尚未安装",
        "，对应能力已暂停且不会回落在线。",
    ) {
        let mt = sub(m);
        return Some(pick(
            locale,
            format!("純本機已生效，但尚未安裝{mt}，對應能力已暫停且不會回落線上。"),
            format!("Local-Only is active, but {mt} is not installed. That feature is paused without cloud fallback."),
        ));
    }
    if let Some((data, m)) = split_pattern(s, "润色时会将", "发送到", "，可能收费。") {
        let dt = sub(data);
        return Some(pick(
            locale,
            format!("潤飾時會將{dt}傳送到 {m}，可能收費。"),
            format!("Polishing sends {dt} to {m}. Fees may apply."),
        ));
    }
    if let Some((data, m)) = split_pattern(s, "开启智能润色后，", "会发送到", "，可能收费。") {
        let dt = sub(data);
        return Some(pick(
            locale,
            format!("開啟智慧潤飾後，{dt}會傳送到 {m}，可能收費。"),
            format!("When Smart Polish is on, {dt} is sent to {m}. Fees may apply."),
        ));
    }
    if let Some((sample, dir)) = split_pattern(
        s,
        "支持直接选择或输入路径（如 ",
        "），将自动在该目录下创建独立的 ",
        " 文件夹，与正式版数据完全隔离。",
    ) {
        return Some(pick(
            locale,
            format!("支援直接選擇或輸入路徑（如 {sample}），將自動在該目錄下建立獨立的 {dir} 資料夾，與正式版資料完全隔離。"),
            format!("Choose or enter a path (e.g. {sample}). An isolated {dir} folder will be created inside it, separate from stable data."),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "当前已开启「提问时允许看屏截图」。切换为支持视觉的 ",
        " 后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。",
    ) {
        return Some(pick(
            locale,
            format!("目前已開啟「提問時允許看螢幕截圖」。切換為支援視覺的 {m} 後，提問時會傳送目前視窗截圖，幫助助手直接看懂螢幕內容。"),
            format!("Screen Vision is enabled. Switching to vision-capable {m} will attach a screenshot of your active window when asking questions."),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "当前智能助手使用的是支持视觉的在线模型 ",
        "。开启后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。",
    ) {
        return Some(pick(
            locale,
            format!("目前智慧助手使用的是支援視覺的線上模型 {m}。開啟後，提問時會傳送目前視窗截圖，幫助助手直接看懂螢幕內容。"),
            format!("Assistant uses vision-capable cloud model {m}. Enabling attaches a screenshot of the active window with your questions."),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "关闭后，当前窗口中的文字会直接发送至 ",
        "，其中可能包含密钥、手机号等敏感信息。",
    ) {
        return Some(pick(
            locale,
            format!("關閉後，目前視窗中的文字會直接傳送至 {m}，其中可能包含金鑰、手機號等敏感資訊。"),
            format!("When disabled, text from the active window is sent directly to {m} without redaction, which may include keys or phone numbers."),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "听写时会截取当前输入窗口，在本机识别文字并发送给 ",
        " 润色。截图不会保存或上传。",
    ) {
        return Some(pick(
            locale,
            format!("聽寫時會擷取目前輸入視窗，在本機辨識文字並傳送給 {m} 潤飾。截圖不會儲存或上傳。"),
            format!("Captures the active input window during dictation, runs OCR locally, and sends recognized text to {m} for polishing. Screenshots are never saved or uploaded."),
        ));
    }

    // 历史统计 & 学习汇总
    if let Some(rest) = s.strip_prefix("成功 ")
        && let Some((n, rest)) = rest.split_once(" 次 · 输出 ")
        && let Some((chars, rest)) = rest.split_once(" 字 · 口述 ")
        && let Some((spoken, saved)) = rest.split_once(" · 估算节省 ")
    {
        let st = sub(spoken);
        let svt = sub(saved);
        return Some(pick(
            locale,
            format!("成功 {n} 次 · 輸出 {chars} 字 · 口述 {st} · 估算節省 {svt}"),
            format!("{n} sessions · {chars} chars · Spoken {st} · Est. saved {svt}"),
        ));
    }
    if let Some((active, rest)) = s.split_once(" 条生效规则   ·   ")
        && let Some((pending, rest)) = rest.split_once(" 条待处理   ·   ")
        && let Some((samples, entries)) = split_pattern(rest, "", " 条有效证据 / ", " 次语音输入")
    {
        return Some(pick(
            locale,
            format!("{active} 條生效規則   ·   {pending} 條待處理   ·   {samples} 條有效證據 / {entries} 次語音輸入"),
            format!("{active} active rules   ·   {pending} pending   ·   {samples} samples / {entries} dictations"),
        ));
    }

    // 同传 / 测速 / 限制提示 / 行号
    if let Some((count, secs)) = split_pattern(
        s,
        "本次共记录 ",
        " 句，译后音频约 ",
        " 秒。直接复用会话译音与分句信息生成，无需额外调用识别或对齐接口。",
    ) {
        return Some(pick(
            locale,
            format!("本次共記錄 {count} 句，譯後音訊約 {secs} 秒。直接重用工作階段譯音與分句資訊產生，無需額外呼叫辨識或對齊介面。"),
            format!("Recorded {count} segments (~{secs}s translated audio). Generated directly from session audio and segments with no extra API calls."),
        ));
    }
    if let Some(n) = strip_surround(s, "已导出 ", " 个文件") {
        return Some(pick(
            locale,
            format!("已匯出 {n} 個檔案"),
            format!("Exported {n} files"),
        ));
    }
    if let Some(n) = strip_surround(s, "同时请求，云端 ", " 次") {
        return Some(pick(
            locale,
            format!("同時請求，雲端 {n} 次"),
            format!("Concurrent, {n} cloud requests"),
        ));
    }
    if let Some((sel, req)) = split_pattern(s, "", " 个模型同时测速，共 ", " 次真实请求") {
        return Some(pick(
            locale,
            format!("{sel} 個模型同時測速，共 {req} 次真實請求"),
            format!("Benchmarking {sel} models concurrently ({req} live requests)"),
        ));
    }
    if let Some((m, val)) = split_pattern(s, "首字最快的是 ", "（", "）") {
        return Some(pick(
            locale,
            format!("首字最快的是 {m}（{val}）"),
            format!("Fastest TTFT: {m} ({val})"),
        ));
    }
    if let Some((m, r)) = split_pattern(s, "", " · 第 ", " 轮") {
        return Some(pick(
            locale,
            format!("{m} · 第 {r} 輪"),
            format!("{m} · Run {r}"),
        ));
    }
    if let Some(v) = s.strip_prefix("已连接 OBS ") {
        return Some(pick(
            locale,
            format!("已連線 OBS {v}"),
            format!("Connected to OBS {v}"),
        ));
    }
    if let Some(m) = strip_surround(s, "未找到 ", "，请在本地模型页下载") {
        return Some(pick(
            locale,
            format!("找不到 {m}，請在本機模型頁下載"),
            format!("{m} not found. Download it under Local Models."),
        ));
    }
    if let Some(code) = strip_surround(s, "模型请求失败（HTTP ", "）") {
        return Some(pick(
            locale,
            format!("模型請求失敗（HTTP {code}）"),
            format!("Model request failed (HTTP {code})"),
        ));
    }
    if let Some(code) = strip_surround(s, "下载失败（HTTP ", "）") {
        return Some(pick(
            locale,
            format!("下載失敗（HTTP {code}）"),
            format!("Download failed (HTTP {code})"),
        ));
    }
    if let Some(n) = strip_surround(s, "第 ", " 行格式错误") {
        return Some(pick(
            locale,
            format!("第 {n} 行格式錯誤"),
            format!("Line {n}: syntax error"),
        ));
    }
    if let Some(n) = strip_surround(s, "第 ", " 行：查找词至少需要包含一个有效文字或字母数字") {
        return Some(pick(
            locale,
            format!("第 {n} 行：尋找詞至少需要包含一個有效文字或英數字"),
            format!("Line {n}: find term must contain at least one letter or digit"),
        ));
    }
    if let Some((n, err)) = split_pattern(s, "第 ", " 行：", "") {
        return Some(pick(
            locale,
            format!("第 {n} 行：{err}"),
            format!("Line {n}: {err}"),
        ));
    }
    if let Some((a, b)) = split_pattern(s, "", "：", " 条") {
        let at = sub(a);
        return Some(pick(
            locale,
            format!("{at}：{b} 條"),
            format!("{at}: {b}"),
        ));
    }
    if let Some((k, h)) = split_pattern(s, "", "，", "")
        && matches!(
            h,
            "试着说一句话…"
                | "带口头语随口说一句试试润色…"
                | "直接开始说话…"
        )
    {
        let kt = sub(k);
        let ht = match h {
            "试着说一句话…" => pick(
                locale,
                "試著說一句話…".into(),
                "try saying something…".into(),
            ),
            "带口头语随口说一句试试润色…" => pick(
                locale,
                "帶口頭禪隨口說一句試試潤飾…".into(),
                "speak casually with fillers to test polish…".into(),
            ),
            _ => pick(
                locale,
                "直接開始說話…".into(),
                "start speaking…".into(),
            ),
        };
        return Some(pick(
            locale,
            format!("{kt}，{ht}"),
            format!("{kt}, {ht}"),
        ));
    }
    if let Some(p) = s.strip_prefix("粘贴原文，") {
        let pt = sub(p);
        return Some(pick(
            locale,
            format!("貼上原文，{pt}"),
            format!("Paste text, {pt}"),
        ));
    }
    if let Some(k) = s.strip_prefix("按一下 ") {
        return Some(pick(locale, format!("按一下 {k}"), format!("Press {k}")));
    }
    if let Some(k) = s.strip_prefix("按住 ") {
        return Some(pick(locale, format!("按住 {k}"), format!("Hold {k}")));
    }
    if let Some(n) = strip_surround(s, "已获取 ", " 条热词") {
        return Some(pick(
            locale,
            format!("已取得 {n} 條熱詞"),
            format!("Fetched {n} hotwords"),
        ));
    }
    if let Some(n) = strip_surround(s, "已导入 ", " 条过滤规则") {
        return Some(pick(
            locale,
            format!("已匯入 {n} 條過濾規則"),
            format!("Imported {n} filter rules"),
        ));
    }
    if let Some(n) = strip_surround(s, "最多支持创建 ", " 条听写方案") {
        return Some(pick(
            locale,
            format!("最多支援建立 {n} 條聽寫方案"),
            format!("Up to {n} dictation profiles supported"),
        ));
    }
    if let Some(n) = strip_surround(s, "单条方案最多添加 ", " 个应用") {
        return Some(pick(
            locale,
            format!("單條方案最多新增 {n} 個應用"),
            format!("Up to {n} apps per profile"),
        ));
    }
    if let Some(n) = strip_surround(s, "最多支持 ", " 条方案同时绑定专属快捷键。") {
        return Some(pick(
            locale,
            format!("最多支援 {n} 條方案同時綁定專屬快捷鍵。"),
            format!("Up to {n} profiles can bind dedicated shortcuts at once."),
        ));
    }
    if let Some(n) = strip_surround(s, "可选短文本（最多 ", " 字），自动拼入本次上下文供模型参考。") {
        return Some(pick(
            locale,
            format!("選填短文字（最多 {n} 字），自動拼入本次上下文供模型參考。"),
            format!("Optional note (up to {n} chars) appended to context for the model."),
        ));
    }
    if let Some(n) = strip_surround(s, "热词最多 ", " 个") {
        return Some(pick(
            locale,
            format!("熱詞最多 {n} 個"),
            format!("Up to {n} hotwords"),
        ));
    }
    if let Some(n) = strip_surround(s, "已达上限，最多保留 ", " 个热词") {
        return Some(pick(
            locale,
            format!("已達上限，最多保留 {n} 個熱詞"),
            format!("Limit reached (max {n} hotwords)"),
        ));
    }
    if let Some(n) = strip_surround(s, "最多支持 ", " 条快捷短语") {
        return Some(pick(
            locale,
            format!("最多支援 {n} 條快捷短語"),
            format!("Up to {n} quick snippets supported"),
        ));
    }
    if let Some(n) = strip_surround(s, "单条快捷短语正文不能超过 ", " 个字符") {
        return Some(pick(
            locale,
            format!("單條快捷短語正文不能超過 {n} 個字元"),
            format!("Snippet content cannot exceed {n} characters"),
        ));
    }
    if let Some(n) = strip_surround(s, "字幕过滤规则最多 ", " 条") {
        return Some(pick(
            locale,
            format!("字幕過濾規則最多 {n} 條"),
            format!("Up to {n} subtitle filter rules"),
        ));
    }

    // 常见前缀错误 / 状态消息（"<中文前缀>：<详情>"）
    const ERROR_PREFIXES: &[(&str, &str, &str)] = &[
        ("同步失败：", "同步失敗：", "Sync failed: "),
        ("获取失败：", "取得失敗：", "Fetch failed: "),
        ("获取热词失败：", "取得熱詞失敗：", "Failed to fetch hotwords: "),
        ("清除云端词表失败：", "清除雲端詞表失敗：", "Failed to clear cloud vocabulary: "),
        ("忽略建议失败：", "忽略建議失敗：", "Failed to dismiss proposal: "),
        ("导出失败：", "匯出失敗：", "Export failed: "),
        ("迁移失败：", "遷移失敗：", "Migration failed: "),
        ("重置失败：", "重設失敗：", "Reset failed: "),
        ("偏好保存失败：", "偏好儲存失敗：", "Failed to save preferences: "),
        ("偏好编码失败：", "偏好編碼失敗：", "Failed to encode preferences: "),
        ("检测连接失败：", "偵測連線失敗：", "Connection check failed: "),
        ("检测 Agent 失败：", "偵測 Agent 失敗：", "Failed to detect agent: "),
        ("启动登录失败：", "啟動登入失敗：", "Failed to launch sign-in: "),
        ("启动登录终端失败：", "啟動登入終端機失敗：", "Failed to launch sign-in terminal: "),
        ("启动插件管理失败：", "啟動外掛管理失敗：", "Failed to start plugin manager: "),
        ("选择目录失败：", "選擇目錄失敗：", "Failed to choose folder: "),
        ("录音失败：", "錄音失敗：", "Recording failed: "),
        ("处理失败：", "處理失敗：", "Processing failed: "),
        ("播放失败：", "播放失敗：", "Playback failed: "),
        ("无法播放音频：", "無法播放音訊：", "Unable to play audio: "),
        ("检查麦克风失败：", "檢查麥克風失敗：", "Microphone check failed: "),
        ("无法读取自定义提示音：", "無法讀取自訂提示音：", "Failed to read custom cue: "),
        ("无法使用麦克风：", "無法使用麥克風：", "Unable to use microphone: "),
        ("鼠标手势不可用：", "滑鼠手勢不可用：", "Mouse gestures unavailable: "),
        ("无法读取听写历史，已暂停保存：", "無法讀取聽寫歷史，已暫停儲存：", "Failed to load history; saving paused: "),
        ("历史保存失败：", "歷史儲存失敗：", "Failed to save history: "),
        ("读取文件失败：", "讀取檔案失敗：", "Failed to read file: "),
        ("导入规则失败：", "匯入規則失敗：", "Failed to import rules: "),
        ("导出规则失败：", "匯出規則失敗：", "Failed to export rules: "),
        ("读取正在运行的软件失败：", "讀取正在執行的軟體失敗：", "Failed to list running apps: "),
        ("选择软件失败：", "選擇軟體失敗：", "Failed to select app: "),
        ("文稿文件不可用：", "文稿檔案不可用：", "Script file unavailable: "),
        ("读取 UTF-8 文稿失败：", "讀取 UTF-8 文稿失敗：", "Failed to read UTF-8 script: "),
        ("不支持的服务类型：", "不支援的服務類型：", "Unsupported service type: "),
        ("读取启动设置失败：", "讀取啟動設定失敗：", "Failed to read startup setting: "),
        ("保存启动设置失败：", "儲存啟動設定失敗：", "Failed to save startup setting: "),
        ("试运行失败：", "試執行失敗：", "Test run failed: "),
        ("关联音视频失败：", "關聯音視訊失敗：", "Failed to link media: "),
        ("读取字幕失败：", "讀取字幕失敗：", "Failed to load subtitles: "),
        ("无法创建日志目录：", "無法建立日誌目錄：", "Failed to create logs folder: "),
        ("无法打开日志目录：", "無法開啟日誌目錄：", "Failed to open logs folder: "),
        ("写入诊断包失败：", "寫入診斷包失敗：", "Failed to write diagnostic archive: "),
        ("无法打开录音文件夹：", "無法開啟錄音資料夾：", "Failed to open recordings folder: "),
        ("在线润色失败，已使用识别结果：", "線上潤飾失敗，已使用辨識結果：", "Cloud polish failed; raw transcript used: "),
        ("已保留无标点识别结果：", "已保留無標點辨識結果：", "Kept unpunctuated transcript: "),
        ("本地字幕服务已中断：", "本機字幕服務已中斷：", "Local subtitle server interrupted: "),
        ("JSON 格式无效：", "JSON 格式無效：", "Invalid JSON: "),
    ];
    for &(zh_p, hant_p, en_p) in ERROR_PREFIXES {
        if let Some(detail) = s.strip_prefix(zh_p) {
            let dt = sub(detail);
            return Some(pick(
                locale,
                format!("{hant_p}{dt}"),
                format!("{en_p}{dt}"),
            ));
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_strictly_sorted_for_binary_search() {
        assert!(!CATALOG.is_empty());
        for pair in CATALOG.windows(2) {
            assert!(
                pair[0].0 < pair[1].0,
                "CATALOG must be strictly sorted: {:?} >= {:?}",
                pair[0].0,
                pair[1].0
            );
        }
    }

    #[test]
    fn resolves_locale_preferences() {
        assert_eq!(resolve("zh-Hans"), Locale::ZhHans);
        assert_eq!(resolve("zh-CN"), Locale::ZhHans);
        assert_eq!(resolve("zh"), Locale::ZhHans);
        assert_eq!(resolve("zh-Hant"), Locale::ZhHant);
        assert_eq!(resolve("zh-TW"), Locale::ZhHant);
        assert_eq!(resolve("zh_HK"), Locale::ZhHant);
        assert_eq!(resolve("en"), Locale::En);
        assert_eq!(resolve("en-US"), Locale::En);
    }

    #[test]
    fn translates_official_extra_and_formatted_strings() {
        // 官方前端三语表
        assert_eq!(t_for(Locale::ZhHans, "语音输入"), "语音输入");
        assert_eq!(t_for(Locale::ZhHant, "语音输入"), "語音輸入");
        assert_eq!(t_for(Locale::En, "语音输入"), "Dictation");
        assert_eq!(t_for(Locale::En, "通用与外观"), "General & Appearance");
        // 原生补充表
        assert_eq!(t_for(Locale::ZhHant, "说吧输入法"), "說吧輸入法");
        assert_eq!(t_for(Locale::En, "说吧输入法"), "SayIt Input Method");
        // 动态格式化文案
        assert_eq!(t_for(Locale::En, "共 12 条字幕"), "12 subtitles");
        assert_eq!(t_for(Locale::ZhHant, "共 12 条字幕"), "共 12 條字幕");
        assert_eq!(
            t_for(Locale::En, "当前 v2.2.0 → v2.3.0-beta.1"),
            "Current v2.2.0 → v2.3.0-beta.1"
        );
        assert_eq!(t_for(Locale::En, "管理 (5)"), "Manage (5)");
        assert_eq!(t_for(Locale::En, "说话人 2"), "Speaker 2");
        assert_eq!(
            t_for(Locale::En, "同步失败：网络超时"),
            "Sync failed: 网络超时"
        );
        assert_eq!(
            t_for(Locale::En, "成功 1 次 · 输出 9 字 · 口述 0 分钟 · 估算节省 0 分钟"),
            "1 sessions · 9 chars · Spoken 0 min · Est. saved 0 min"
        );
        assert_eq!(
            t_for(Locale::En, "版本 0.1.0-nsh-beta"),
            "Version 0.1.0-nsh-beta"
        );
        // 未知用户内容原样保留
        assert_eq!(
            t_for(Locale::En, "明天下午三点在会议室讨论"),
            "明天下午三点在会议室讨论"
        );
        assert_eq!(t_for(Locale::En, "版本 很有意思"), "版本 很有意思");
    }
}
