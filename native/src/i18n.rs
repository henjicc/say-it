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

pub fn active_tag() -> &'static str {
    match current() {
        Locale::ZhHans => "zh-CN",
        Locale::ZhHant => "zh-TW",
        Locale::En => "en",
    }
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
            // 0x01 = zh-TW, 0x03 = zh-HK, 0x05 = zh-MO, 0x1F = 中性 zh-Hant (0x7C04)
            if matches!(sub, 0x01 | 0x03 | 0x05 | 0x1F) {
                Locale::ZhHant
            } else {
                Locale::ZhHans
            }
        } else {
            Locale::En
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(tag) = macos_preferred_language() {
            return resolve(&tag);
        }
        detect_locale_from_env()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        detect_locale_from_env()
    }
}

#[cfg(not(windows))]
fn detect_locale_from_env() -> Locale {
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

#[cfg(target_os = "macos")]
fn macos_preferred_language() -> Option<String> {
    use std::ffi::{CStr, c_char, c_void};
    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let result = (|| -> Option<String> {
            let cls = objc_getClass(c"NSLocale".as_ptr());
            if cls.is_null() {
                return None;
            }
            let send_obj: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let send_str: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char =
                std::mem::transmute(objc_msgSend as *const ());
            let langs = send_obj(cls, sel_registerName(c"preferredLanguages".as_ptr()));
            if langs.is_null() {
                return None;
            }
            let first = send_obj(langs, sel_registerName(c"firstObject".as_ptr()));
            if first.is_null() {
                return None;
            }
            let utf8 = send_str(first, sel_registerName(c"UTF8String".as_ptr()));
            if utf8.is_null() {
                return None;
            }
            let s = CStr::from_ptr(utf8).to_str().ok()?.trim();
            (!s.is_empty()).then(|| s.to_owned())
        })();
        objc_autoreleasePoolPop(pool);
        result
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

fn is_one(n: &str) -> bool {
    n == "1"
}

fn en_unit(n: &str, singular: &str, plural: &str) -> String {
    format!("{n} {}", if is_one(n) { singular } else { plural })
}

fn localize_model_suffixes(locale: Locale, s: &str) -> Option<String> {
    let has_marker = s.contains("（内置）")
        || s.contains("（轻量）")
        || s.contains("（均衡）")
        || s.contains("（旗舰）")
        || s.contains("（实时）")
        || s.contains("（非实时）")
        || s.contains("（无标点）")
        || s.contains("（插件失败已回退）")
        || s.contains(" 文件识别")
        || s.contains(" 整句")
        || s.contains("中英标点")
        || s.contains("中英双语")
        || s.contains("多语种")
        || s.starts_with("本地 ");
    if !has_marker {
        return None;
    }
    let out = match locale {
        Locale::En => {
            let mut r = s
                .replace("（内置）", " (Built-in)")
                .replace("（轻量）", " (Light)")
                .replace("（均衡）", " (Balanced)")
                .replace("（旗舰）", " (Pro)")
                .replace("（实时）", " (Realtime)")
                .replace("（非实时）", " (Offline)")
                .replace("（无标点）", " (No Punctuation)")
                .replace("（插件失败已回退）", " (Plugin failed; fell back)")
                .replace(" 文件识别", " File ASR")
                .replace(" 整句", " Sentence")
                .replace("中英标点", "ZH/EN Punctuation")
                .replace("中英双语", "ZH/EN Bilingual")
                .replace("多语种", "Multilingual");
            if let Some(rest) = r.strip_prefix("本地 ") {
                r = format!("Local {rest}");
            }
            r
        }
        Locale::ZhHant => {
            let mut r = s
                .replace("（内置）", "（內建）")
                .replace("（轻量）", "（輕量）")
                .replace("（均衡）", "（均衡）")
                .replace("（旗舰）", "（旗艦）")
                .replace("（实时）", "（即時）")
                .replace("（非实时）", "（非即時）")
                .replace("（无标点）", "（無標點）")
                .replace("（插件失败已回退）", "（外掛失敗已回退）")
                .replace(" 文件识别", " 檔案辨識")
                .replace("中英标点", "中英標點")
                .replace("中英双语", "中英雙語")
                .replace("多语种", "多語種");
            if let Some(rest) = r.strip_prefix("本地 ") {
                r = format!("本機 {rest}");
            }
            r
        }
        Locale::ZhHans => s.to_owned(),
    };
    (out != s).then_some(out)
}

fn translate_formatted(locale: Locale, s: &str) -> Option<String> {
    let sub = |inner: &str| t_for(locale, inner).into_owned();
    let sub_name = |raw: &str| -> String {
        let direct = sub(raw);
        if direct != raw {
            return direct;
        }
        if raw.contains(" / ") {
            return raw.split(" / ").map(sub).collect::<Vec<_>>().join(" / ");
        }
        if raw.contains(" · ") {
            return raw.split(" · ").map(sub).collect::<Vec<_>>().join(" · ");
        }
        if raw.contains(" + ") {
            return raw.split(" + ").map(sub).collect::<Vec<_>>().join(" + ");
        }
        if raw.contains('、') {
            let sep = if locale == Locale::En { ", " } else { "、" };
            return raw.split('、').map(sub).collect::<Vec<_>>().join(sep);
        }
        direct
    };
    if let Some(size) = strip_surround(s, "此包仅含模型清单，还需下载 ", " 的权重文件。") {
        return Some(pick(locale, format!("此套件僅含模型清單，還需下載 {size} 的權重檔案。"), format!("This package contains only the manifest. Download {size} of model weights to install it.")));
    }
    if let Some(name) = s.strip_suffix(" 已安装") {
        let nt = sub_name(name);
        return Some(pick(locale, format!("{nt} 已安裝"), format!("{nt} is already installed")));
    }

    // 常见计数与单位短语（仅匹配纯数字前缀，避免劫持以单位结尾的整句）
    if let Some(n) = s.strip_suffix(" 个") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 個"), n.to_owned()));
    }
    if let Some(n) = s.strip_suffix(" 个软件") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 個軟體"), en_unit(n, "app", "apps")));
    }
    if let Some(n) = s.strip_suffix(" 条") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 條"), en_unit(n, "item", "items")));
    }
    if let Some(n) = s.strip_suffix(" 字") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 字"), en_unit(n, "char", "chars")));
    }
    if let Some(n) = s.strip_suffix(" 毫秒") && is_number_token(n) {
        return Some(pick(locale, format!("{n} 毫秒"), format!("{n} ms")));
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
        return Some(pick(locale, format!("{n} 行"), en_unit(n, "line", "lines")));
    }
    if let Some(n) = s.strip_suffix(" 项需要处理") && is_number_token(n) {
        return Some(pick(
            locale,
            format!("{n} 項需要處理"),
            if is_one(n) {
                "1 item needs attention".into()
            } else {
                format!("{n} items need attention")
            },
        ));
    }
    if let Some(n) = s.strip_suffix(" 项核心权限待授权") && is_number_token(n) {
        return Some(pick(
            locale,
            format!("{n} 項核心權限待授權"),
            if is_one(n) {
                "1 core permission needed".into()
            } else {
                format!("{n} core permissions needed")
            },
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
            format!("·  {}", en_unit(n, "segment", "segments")),
        ));
    }
    if let Some(n) = strip_surround(s, "共 ", " 条字幕") {
        return Some(pick(
            locale,
            format!("共 {n} 條字幕"),
            en_unit(n, "subtitle", "subtitles"),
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
            format!("Search {}…", en_unit(n, "find & replace rule", "find & replace rules")),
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
            en_unit(n, "override", "overrides"),
        ));
    }
    if let Some(n) = strip_surround(s, "连击 ", " 次") {
        return Some(pick(
            locale,
            format!("連擊 {n} 次"),
            if is_one(n) {
                "1× click".into()
            } else {
                format!("{n}× clicks")
            },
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
    if let Some(n) = s.strip_prefix("备用快捷键 ") {
        return Some(pick(
            locale,
            format!("備用快速鍵 {n}"),
            format!("Alternate Shortcut {n}"),
        ));
    }
    if let Some(n) = s.strip_prefix("备用 ") {
        return Some(pick(
            locale,
            format!("備用 {n}"),
            format!("Alternate {n}"),
        ));
    }
    if let Some(owner) = strip_surround(s, "麦克风正被「", "」占用，结束后再试") {
        return Some(pick(
            locale,
            format!("麥克風正被「{}」佔用，結束後再試", sub(owner)),
            format!(
                "Microphone is in use by \"{}\". Finish that task and try again.",
                sub(owner)
            ),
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
    if let Some(n) = strip_surround(s, "再点 ", " 次开启开发者模式") {
        return Some(pick(
            locale,
            format!("再點 {n} 次開啟開發者模式"),
            if is_one(n) {
                "Tap 1 more time to enable Developer Mode".into()
            } else {
                format!("Tap {n} more times to enable Developer Mode")
            },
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
    if let Some(v) = strip_surround(s, "新版本 v", " 安装包已校验就绪，点击打开安装包") {
        return Some(pick(
            locale,
            format!("新版本 v{v} 安裝套件已驗證就緒，點擊開啟安裝套件"),
            format!("v{v} installer verified and ready. Click to open installer."),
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
            format!("Protected {}; sign-in session saved.", en_unit(n, "cookie", "cookies")),
        ));
    }
    if let Some(host) = s.strip_prefix("访问域名：") {
        let host_en = host.replace('、', ", ");
        return Some(pick(
            locale,
            format!("存取網域：{host}"),
            format!("Allowed hosts: {host_en}"),
        ));
    }
    if let Some(caps) = s.strip_prefix("功能：") {
        let caps_t = sub_name(caps);
        return Some(pick(
            locale,
            format!("功能：{caps_t}"),
            format!("Capabilities: {caps_t}"),
        ));
    }
    if let Some(perms) = s.strip_prefix("权限：") {
        let perms_t = sub_name(perms);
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
    if let Some((w, h)) = split_pattern(s, "已就绪 · ", " × ", "") {
        return Some(pick(
            locale,
            format!("已就緒 · {w} × {h}"),
            format!("Ready · {w} × {h}"),
        ));
    }
    if let Some(x) = s.strip_prefix("已就绪 · ") {
        let xt = sub(x);
        return Some(pick(
            locale,
            format!("已就緒 · {xt}"),
            format!("Ready · {xt}"),
        ));
    }
    if let Some(x) = s.strip_prefix("别名：") {
        let xt_en = x.replace('、', ", ");
        return Some(pick(
            locale,
            format!("別名：{x}"),
            format!("Aliases: {xt_en}"),
        ));
    }
    if let Some(x) = s.strip_prefix("黑名单：") {
        let xt_en = x.replace('、', ", ");
        return Some(pick(
            locale,
            format!("黑名單：{x}"),
            format!("Exclusions: {xt_en}"),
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
        let xt_en = x.replace('、', ", ");
        return Some(pick(
            locale,
            format!("新增常用詞：{x}"),
            format!("Add hotwords: {xt_en}"),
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
        let xt_en = x.replace('；', "; ");
        return Some(pick(
            locale,
            format!("新增自動取代：{x}"),
            format!("Add replacements: {xt_en}"),
        ));
    }
    if let Some(x) = strip_surround(s, "使用 ", " 优化字幕") {
        let xt = sub_name(x);
        return Some(pick(
            locale,
            format!("使用 {xt} 最佳化字幕"),
            format!("Optimize subtitles with {xt}"),
        ));
    }
    if let Some(x) = strip_surround(s, "将字幕和热词发给 ", "，可能产生费用") {
        let xt = sub_name(x);
        return Some(pick(
            locale,
            format!("將字幕和熱詞發給 {xt}，可能產生費用"),
            format!("Sends subtitles and hotwords to {xt}; fees may apply"),
        ));
    }
    if let Some((n, key)) = split_pattern(s, "立即运行 ", " 条已启用的本地规则（", " 可撤销）") {
        return Some(pick(
            locale,
            format!("立即執行 {n} 條已啟用的本機規則（{key} 可復原）"),
            format!(
                "Run {} now ({key} to undo)",
                en_unit(n, "enabled local rule", "enabled local rules")
            ),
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
        let xt = sub_name(x);
        return Some(pick(locale, format!("{xt} · 雲端"), format!("{xt} · Cloud")));
    }
    if let Some(x) = s.strip_suffix(" · 发送可能收费") {
        let xt = sub_name(x);
        return Some(pick(
            locale,
            format!("{xt} · 傳送可能收費"),
            format!("{xt} · Usage fees may apply"),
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
    if let Some(x) = s.strip_suffix("（不可用）") {
        let xt = sub_name(x);
        return Some(pick(
            locale,
            format!("{xt}（不可用）"),
            format!("{xt} (unavailable)"),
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
        let xt = sub_name(x);
        return Some(pick(
            locale,
            format!("確定刪除「{xt}」嗎？已儲存的設定會一併移除。"),
            format!("Delete \"{xt}\"? Saved settings will be removed."),
        ));
    }
    if let Some(m) = strip_surround(s, "提交后会将文本和指令发送给 ", "，可能收费。") {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("提交後會將文字和指令傳送給 {mt}，可能收費。"),
            format!("Submitting sends text and instructions to {mt}. Fees may apply."),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "纯本地已生效，但未安装或未启用",
        "，对应能力已暂停且不会回落在线。",
    )
    .or_else(|| {
        strip_surround(
            s,
            "纯本地已生效，但尚未安装",
            "，对应能力已暂停且不会回落在线。",
        )
    }) {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("純本機已生效，但未安裝或未啟用{mt}，對應能力已暫停且不會回落線上。"),
            format!("Local-Only is active, but {mt} is not installed or enabled. That feature is paused without cloud fallback."),
        ));
    }
    if let Some((data, m)) = split_pattern(s, "润色时会将", "发送到", "，可能收费。") {
        let dt = sub(data);
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("潤飾時會將{dt}傳送到 {mt}，可能收費。"),
            format!("Polishing sends {dt} to {mt}. Fees may apply."),
        ));
    }
    if let Some((data, m)) = split_pattern(s, "开启智能润色后，", "会发送到", "，可能收费。") {
        let dt = sub(data);
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("開啟智慧潤飾後，{dt}會傳送到 {mt}，可能收費。"),
            format!("When Smart Polish is on, {dt} is sent to {mt}. Fees may apply."),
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
        "当前已开启「提问时允许看屏截图」。切换至支持视觉的 ",
        " 后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。",
    )
    .or_else(|| {
        strip_surround(
            s,
            "当前已开启「提问时允许看屏截图」。切换为支持视觉的 ",
            " 后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。",
        )
    }) {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("目前已開啟「提問時允許看螢幕截圖」。切換至支援視覺的 {mt} 後，提問時會傳送目前視窗截圖，幫助助手直接看懂螢幕內容。"),
            format!("Screen Vision is enabled. Switching to vision-capable {mt} will attach a screenshot of your active window when asking questions."),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "当前智能助手使用的是支持视觉的在线模型 ",
        "。开启后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。",
    ) {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("目前智慧助手使用的是支援視覺的線上模型 {mt}。開啟後，提問時會傳送目前視窗截圖，幫助助手直接看懂螢幕內容。"),
            format!("Assistant uses vision-capable cloud model {mt}. Enabling attaches a screenshot of the active window with your questions."),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "关闭后，当前窗口中的文字会直接发送至 ",
        "，其中可能包含密钥、手机号等敏感信息。",
    ) {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("關閉後，目前視窗中的文字會直接傳送至 {mt}，其中可能包含金鑰、手機號等敏感資訊。"),
            format!("When disabled, text from the active window is sent directly to {mt} without redaction, which may include keys or phone numbers."),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "听写时会截取当前输入窗口，在本机识别文字并发送给 ",
        " 润色。截图不会保存或上传。",
    ) {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("聽寫時會擷取目前輸入視窗，在本機辨識文字並傳送給 {mt} 潤飾。截圖不會儲存或上傳。"),
            format!("Captures the active input window during dictation, runs OCR locally, and sends recognized text to {mt} for polishing. Screenshots are never saved or uploaded."),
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
            format!(
                "{} · {} · Spoken {st} · Est. saved {svt}",
                en_unit(n, "session", "sessions"),
                en_unit(chars, "char", "chars")
            ),
        ));
    }
    if let Some((active, rest)) = s.split_once(" 条生效规则   ·   ")
        && let Some((pending, rest)) = rest.split_once(" 条待处理   ·   ")
        && let Some((samples, entries)) = split_pattern(rest, "", " 条有效证据 / ", " 次语音输入")
    {
        return Some(pick(
            locale,
            format!("{active} 條生效規則   ·   {pending} 條待處理   ·   {samples} 條有效證據 / {entries} 次語音輸入"),
            format!(
                "{}   ·   {pending} pending   ·   {} / {}",
                en_unit(active, "active rule", "active rules"),
                en_unit(samples, "sample", "samples"),
                en_unit(entries, "dictation", "dictations")
            ),
        ));
    }

    // 同传 / 测速 / 限制提示 / 行号
    if let Some((count, dur)) = split_pattern(
        s,
        "本次共记录 ",
        " 句，译后音频时长 ",
        "。直接复用会话译音与分句信息生成，无需额外调用识别或对齐接口。",
    ) {
        return Some(pick(
            locale,
            format!("本次共記錄 {count} 句，譯後音訊時長 {dur}。直接重用工作階段譯音與分句資訊產生，無需額外呼叫辨識或對齊介面。"),
            format!(
                "Recorded {} (translated audio {dur}). Generated directly from session audio and segments with no extra API calls.",
                en_unit(count, "segment", "segments")
            ),
        ));
    }
    if let Some(count) = strip_surround(
        s,
        "本次共记录 ",
        " 句文字（未录到译后音频），可导出字幕与纯文本。",
    ) {
        return Some(pick(
            locale,
            format!("本次共記錄 {count} 句文字（未錄到譯後音訊），可匯出字幕與純文字。"),
            format!(
                "Recorded {} (no translated audio captured). You can export subtitles and plain text.",
                en_unit(count, "text segment", "text segments")
            ),
        ));
    }
    if let Some((count, secs)) = split_pattern(
        s,
        "本次共记录 ",
        " 句，译后音频约 ",
        " 秒。直接复用会话译音与分句信息生成，无需额外调用识别或对齐接口。",
    ) {
        return Some(pick(
            locale,
            format!("本次共記錄 {count} 句，譯後音訊約 {secs} 秒。直接重用工作階段譯音與分句資訊產生，無需額外呼叫辨識或對齊介面。"),
            format!(
                "Recorded {} (~{secs}s translated audio). Generated directly from session audio and segments with no extra API calls.",
                en_unit(count, "segment", "segments")
            ),
        ));
    }
    if let Some(n) = strip_surround(s, "已导出 ", " 个文件") {
        return Some(pick(
            locale,
            format!("已匯出 {n} 個檔案"),
            format!("Exported {}", en_unit(n, "file", "files")),
        ));
    }
    if let Some(n) = strip_surround(s, "同时请求，云端 ", " 次") {
        return Some(pick(
            locale,
            format!("同時請求，雲端 {n} 次"),
            format!("Concurrent, {}", en_unit(n, "cloud request", "cloud requests")),
        ));
    }
    if let Some((sel, req)) = split_pattern(s, "", " 个模型同时测速，共 ", " 次真实请求") {
        return Some(pick(
            locale,
            format!("{sel} 個模型同時測速，共 {req} 次真實請求"),
            format!(
                "Benchmarking {} concurrently ({})",
                en_unit(sel, "model", "models"),
                en_unit(req, "live request", "live requests")
            ),
        ));
    }
    if let Some((first_part, rate_part)) = s.split_once("，生成最快的是 ")
        && let Some((a_name, a_ms)) = split_pattern(first_part, "首字最快的是 ", "（", "）")
        && let Some((b_name, b_rate)) = split_pattern(rate_part, "", "（", " token/秒）")
    {
        let an = sub_name(a_name);
        let at = sub(a_ms);
        let bn = sub_name(b_name);
        return Some(pick(
            locale,
            format!("首字最快的是 {an}（{at}），生成最快的是 {bn}（{b_rate} token/秒）"),
            format!("Fastest TTFT: {an} ({at}), fastest throughput: {bn} ({b_rate} tok/s)"),
        ));
    }
    if let Some((m, val)) = split_pattern(s, "首字最快的是 ", "（", "）") {
        let mt = sub_name(m);
        let vt = sub(val);
        return Some(pick(
            locale,
            format!("首字最快的是 {mt}（{vt}）"),
            format!("Fastest TTFT: {mt} ({vt})"),
        ));
    }
    if let Some((m, r)) = split_pattern(s, "", " · 第 ", " 轮") {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("{mt} · 第 {r} 輪"),
            format!("{mt} · Run {r}"),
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
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("找不到 {mt}，請在本機模型頁下載"),
            format!("{mt} not found. Download it under Local Models."),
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
        let et = sub(err);
        return Some(pick(
            locale,
            format!("第 {n} 行：{et}"),
            format!("Line {n}: {et}"),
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
    if let Some(p) = s.strip_prefix("选中文字，") {
        let pt = sub(p);
        return Some(pick(
            locale,
            format!("選取文字，{pt}"),
            format!("Select text, {pt}"),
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
        let kt = sub(k);
        return Some(pick(locale, format!("按一下 {kt}"), format!("Press {kt}")));
    }
    if let Some(k) = s.strip_prefix("按住 ") {
        let kt = sub(k);
        return Some(pick(locale, format!("按住 {kt}"), format!("Hold {kt}")));
    }
    if let Some(n) = strip_surround(s, "已获取 ", " 条热词") {
        return Some(pick(
            locale,
            format!("已取得 {n} 條熱詞"),
            format!("Fetched {}", en_unit(n, "hotword", "hotwords")),
        ));
    }
    if let Some(n) = strip_surround(s, "已导入 ", " 条过滤规则") {
        return Some(pick(
            locale,
            format!("已匯入 {n} 條過濾規則"),
            format!("Imported {}", en_unit(n, "filter rule", "filter rules")),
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
    if let Some((max, cur)) = split_pattern(s, "字幕过滤规则最多 ", " 条（当前 ", " 条），请删减后再保存。") {
        return Some(pick(
            locale,
            format!("字幕過濾規則最多 {max} 條（目前 {cur} 條），請刪減後再儲存。"),
            format!("Up to {max} subtitle filter rules (currently {cur}). Remove some before saving."),
        ));
    }
    if let Some(n) = strip_surround(s, "规则文件体积超出上限（", " KB）") {
        return Some(pick(
            locale,
            format!("規則檔案體積超出上限（{n} KB）"),
            format!("Rule file exceeds size limit ({n} KB)"),
        ));
    }
    if let Some(n) = strip_surround(s, "已达 ", " 条规则上限，未导入新规则") {
        return Some(pick(
            locale,
            format!("已達 {n} 條規則上限，未匯入新規則"),
            format!("Reached {n}-rule limit; no new rules imported"),
        ));
    }
    if let Some((applied, rest)) = split_pattern(s, "已导入 ", " 条过滤规则（达 ", " 条）")
        && let Some((max, skipped)) = rest.split_once(" 条上限，略过 ")
    {
        return Some(pick(
            locale,
            format!("已匯入 {applied} 條過濾規則（達 {max} 條上限，略過 {skipped} 條）"),
            format!(
                "Imported {} (limit {max}; skipped {skipped})",
                en_unit(applied, "rule", "rules")
            ),
        ));
    }
    if let Some((lufs, rest)) = split_pattern(s, "LUFS ", "｜RMS ", " dB")
        && let Some((rms, peak)) = rest.split_once(" dB｜峰值 ")
    {
        return Some(pick(
            locale,
            format!("LUFS {lufs}｜RMS {rms} dB｜峰值 {peak} dB"),
            format!("LUFS {lufs} | RMS {rms} dB | Peak {peak} dB"),
        ));
    }
    if let Some(n) = strip_surround(s, "最近 ", " 次成功的语音输入") {
        return Some(pick(
            locale,
            format!("最近 {n} 次成功的語音輸入"),
            format!("Latest {}", en_unit(n, "successful dictation", "successful dictations")),
        ));
    }
    if let Some(err) = s.strip_prefix("实时翻译失败，原文字幕继续运行。") {
        let et = sub(err);
        return Some(pick(
            locale,
            format!("即時翻譯失敗，原文字幕繼續執行。{et}"),
            format!("Live translation failed; source subtitles continue. {et}"),
        ));
    }
    if let Some((model, count)) = split_pattern(
        s,
        "将向 ",
        " 发送以下 ",
        " 条局部修改，可能产生费用。请确认没有私人内容。",
    ) {
        let mt = sub_name(model);
        return Some(pick(
            locale,
            format!("將向 {mt} 傳送以下 {count} 條局部修改，可能產生費用。請確認沒有私人內容。"),
            if is_one(count) {
                format!("Will send this 1 local edit to {mt} (fees may apply). Confirm there is no private content.")
            } else {
                format!("Will send these {count} local edits to {mt} (fees may apply). Confirm there is no private content.")
            },
        ));
    }
    if let Some(name) = strip_surround(
        s,
        "要立即释放“",
        "”占用的内存和显存吗？模型文件会保留，下次使用时重新加载。正在使用的识别模型会在任务结束后释放。",
    ) {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("要立即釋放「{nt}」佔用的記憶體和顯示記憶體嗎？模型檔案會保留，下次使用時重新載入。正在使用的辨識模型會在任務結束後釋放。"),
            format!("Release RAM/VRAM used by \"{nt}\" now? Model files remain on disk and reload on next use. Active ASR models release after the task ends."),
        ));
    }
    if let Some(name) = strip_surround(
        s,
        "要立即释放“",
        "”占用的统一内存吗？模型文件会保留，下次使用时重新加载。正在使用的识别模型会在任务结束后释放。",
    ) {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("要立即釋放「{nt}」佔用的統一記憶體嗎？模型檔案會保留，下次使用時重新載入。正在使用的辨識模型會在任務結束後釋放。"),
            format!("Release unified memory used by \"{nt}\" now? Model files remain on disk and reload on next use. Active ASR models release after the task ends."),
        ));
    }
    if let Some(rest) = s.strip_prefix("合计约占 ") {
        let (main, eased_dot, eased_paren) = if let Some((a, b)) = rest.split_once(" · ") {
            (a, Some(b), None)
        } else if let Some((a, b)) = rest.split_once("（") {
            (a, None, Some(b.trim_end_matches('）')))
        } else {
            (rest, None, None)
        };
        let (size, mem) = match main.rsplit_once(' ') {
            Some((sz, m)) => (sz, m),
            None => (main, ""),
        };
        let mem_t = sub(mem);
        let translate_dot = |e: &str| {
            let prefixed = format!(" · {e}");
            let direct = sub(&prefixed);
            if direct != prefixed {
                direct
            } else {
                format!(" · {}", sub(e))
            }
        };
        let tail_hant = if let Some(e) = eased_dot {
            translate_dot(e)
        } else if let Some(e) = eased_paren {
            format!("（{}）", sub(e))
        } else {
            String::new()
        };
        let tail_en = if let Some(e) = eased_dot {
            translate_dot(e)
        } else if let Some(e) = eased_paren {
            format!(" ({})", sub(e))
        } else {
            String::new()
        };
        return Some(pick(
            locale,
            format!("合計約佔 {size} {mem_t}{tail_hant}"),
            format!("Total ~{size} {mem_t}{tail_en}"),
        ));
    }
    if let Some((model, count)) = split_pattern(
        s,
        "将使用 ",
        " 基于最近 ",
        " 条修改证据总结你的表达偏好草稿（本地接口、不产生费用），生成后需你确认才会生效。",
    ) {
        let mt = sub_name(model);
        return Some(pick(
            locale,
            format!("將使用 {mt} 基於最近 {count} 條修改證據總結你的表達偏好草稿（本機介面、不產生費用），產生後需你確認才會生效。"),
            format!(
                "Will summarize your expression profile draft with {mt} from {} (local endpoint, free). Review required before activating.",
                en_unit(count, "recent edit", "recent edits")
            ),
        ));
    }
    if let Some((model, count)) = split_pattern(
        s,
        "将使用 ",
        " 基于最近 ",
        " 条修改证据总结你的表达偏好草稿（可能产生少量费用），生成后需你确认才会生效。",
    ) {
        let mt = sub_name(model);
        return Some(pick(
            locale,
            format!("將使用 {mt} 基於最近 {count} 條修改證據總結你的表達偏好草稿（可能產生少量費用），產生後需你確認才會生效。"),
            format!(
                "Will summarize your expression profile draft with {mt} from {} (small fee may apply). Review required before activating.",
                en_unit(count, "recent edit", "recent edits")
            ),
        ));
    }
    if let Some(count) = strip_surround(
        s,
        "将使用本机整理模型基于最近 ",
        " 条修改证据总结你的表达偏好草稿（不联网、不产生费用），生成后需你确认才会生效。",
    ) {
        return Some(pick(
            locale,
            format!("將使用本機整理模型基於最近 {count} 條修改證據總結你的表達偏好草稿（不連網、不產生費用），產生後需你確認才會生效。"),
            format!(
                "Will summarize your expression profile draft locally from {} (offline, free). Review required before activating.",
                en_unit(count, "recent edit", "recent edits")
            ),
        ));
    }
    if let Some(cnt) = s.strip_suffix(" 次证据")
        && is_number_token(cnt)
    {
        return Some(pick(
            locale,
            format!("{cnt} 次證據"),
            format!("{cnt} samples"),
        ));
    }
    if let Some((scope, rest)) = s.split_once(" · ")
        && let Some((cnt, status)) = rest.split_once(" 次 · ")
        && matches!(status, "生效中" | "候选" | "已停用")
    {
        let st = sub(scope);
        let stat_t = sub(status);
        return Some(pick(
            locale,
            format!("{st} · {cnt} 次 · {stat_t}"),
            format!("{st} · {cnt}× · {stat_t}"),
        ));
    }
    if let Some((n, tail)) = split_pattern(s, "发现 ", " 个官方插件", "")
        && is_number_token(n)
        && tail.contains("可更新")
        && !s.ends_with("可更新，点击「查看更新」前往升级")
    {
        let tail_t = sub(tail.trim());
        return Some(pick(
            locale,
            format!("發現 {n} 個官方外掛 {tail_t}"),
            format!(
                "{} available",
                en_unit(n, "official plugin update", "official plugin updates")
            ),
        ));
    }
    if let Some(name) = strip_surround(
        s,
        "确定移除“",
        "”吗？移除后将从模型来源隐藏（已保存的凭据会保留，可随时重新添加）。",
    ) {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("確定移除「{nt}」嗎？移除後將從模型來源隱藏（已儲存的憑證會保留，可隨時重新新增）。"),
            format!("Remove \"{nt}\"? It will be hidden from model sources (saved credentials remain and can be re-added anytime)."),
        ));
    }
    if let Some(name) = strip_surround(
        s,
        "确定要卸载「",
        "」吗？卸载后会删除本地模型文件，下次使用需重新下载。",
    ) {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("確定要解除安裝「{nt}」嗎？解除安裝後會刪除本機模型檔案，下次使用需重新下載。"),
            format!("Uninstall \"{nt}\"? Local model files will be deleted and must be re-downloaded next time."),
        ));
    }
    if let Some(n) = strip_surround(s, "最多只能为 ", " 个听写方案设置专属快捷键") {
        return Some(pick(
            locale,
            format!("最多只能為 {n} 個聽寫方案設定專屬快捷鍵"),
            format!("At most {n} dictation profiles can have dedicated shortcuts"),
        ));
    }
    if let Some((key, rest)) = split_pattern(s, "快捷键「", "」（", "冲突")
        && let Some((mode, owner)) = rest.split_once("）与")
    {
        let mt = sub(mode);
        let ot = sub(owner);
        return Some(pick(
            locale,
            format!("快捷鍵「{key}」（{mt}）與{ot}衝突"),
            format!("Shortcut \"{key}\" ({mt}) conflicts with {ot}"),
        ));
    }
    if let Some((key, owner)) = split_pattern(s, "快捷键「", "」与", "冲突") {
        let ot = sub(owner);
        return Some(pick(
            locale,
            format!("快捷鍵「{key}」與{ot}衝突"),
            format!("Shortcut \"{key}\" conflicts with {ot}"),
        ));
    }
    if let Some(name) = strip_surround(s, "听写方案「", "」") {
        return Some(pick(
            locale,
            format!("聽寫方案「{name}」"),
            format!("Dictation profile \"{name}\""),
        ));
    }
    if let Some(name) = strip_surround(s, "约 ", " GB") {
        return Some(pick(
            locale,
            format!("約 {name} GB"),
            format!("~{name} GB"),
        ));
    }
    if let Some(name) = strip_surround(s, "约 ", " MB") {
        return Some(pick(
            locale,
            format!("約 {name} MB"),
            format!("~{name} MB"),
        ));
    }
    if let Some(name) = s.strip_suffix(" 已停用，请在本地模型页启用") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("{nt} 已停用，請在本機模型頁啟用"),
            format!("{nt} is disabled. Enable it under Local Models."),
        ));
    }
    if let Some((total, rest)) = split_pattern(s, "采样 ", " 次，认出指向 ", " ms")
        && let Some((hits, rest)) = rest.split_once(" 次；取控件中位 ")
        && let Some((med, max)) = rest.split_once(" ms，最慢 ")
    {
        return Some(pick(
            locale,
            format!("取樣 {total} 次，認出指向 {hits} 次；取控制項中位 {med} ms，最慢 {max} ms"),
            format!("Sampled {total}×, resolved {hits}×; median {med} ms, max {max} ms"),
        ));
    }
    if let Some(ms_v) = strip_surround(s, "没取到（", " ms）") {
        return Some(pick(
            locale,
            format!("沒取到（{ms_v} ms）"),
            format!("Not found ({ms_v} ms)"),
        ));
    }
    if let Some(before_ms) = s.strip_suffix(" ms）")
        && let Some((head, ms_v)) = before_ms.rsplit_once('，')
        && is_number_token(ms_v)
        && let Some((val, src)) = head.rsplit_once('（')
        && matches!(src, "按坐标取行" | "控件名称" | "截图识别" | "")
    {
        let src_t = if src.is_empty() {
            String::new()
        } else {
            sub(src)
        };
        return Some(pick(
            locale,
            if src_t.is_empty() {
                format!("{val}（{ms_v} ms）")
            } else {
                format!("{val}（{src_t}，{ms_v} ms）")
            },
            if src_t.is_empty() {
                format!("{val} ({ms_v} ms)")
            } else {
                format!("{val} ({src_t}, {ms_v} ms)")
            },
        ));
    }
    if let Some((n, rest)) = split_pattern(s, "第 ", " 次 · ", "")
        && let Some((sec, app)) = rest.split_once(" 秒 · ")
        && is_number_token(n)
        && is_number_token(sec)
    {
        return Some(pick(
            locale,
            format!("第 {n} 次 · {sec} 秒 · {app}"),
            format!("#{n} · {sec}s · {app}"),
        ));
    }
    if let Some((n, sec)) = split_pattern(s, "第 ", " 次 · ", " 秒") {
        return Some(pick(
            locale,
            format!("第 {n} 次 · {sec} 秒"),
            format!("#{n} · {sec}s"),
        ));
    }
    if let Some(err) = s.strip_prefix("取不到：") {
        let et = sub(err);
        return Some(pick(
            locale,
            format!("取不到：{et}"),
            format!("Unavailable: {et}"),
        ));
    }
    if let Some((idx, line_txt)) = split_pattern(s, "第 ", " 个字 ｜ ", "") {
        return Some(pick(
            locale,
            format!("第 {idx} 個字 ｜ {line_txt}"),
            format!("Char #{idx} | {line_txt}"),
        ));
    }
    if let Some((w, h)) = split_pattern(s, "控件 ", "×", "")
        && is_number_token(w)
        && is_number_token(h)
    {
        return Some(pick(
            locale,
            format!("控制項 {w}×{h}"),
            format!("Control {w}×{h}"),
        ));
    }
    if let Some((label, pct)) = split_pattern(s, "", "（覆盖 ", "%）") {
        return Some(pick(
            locale,
            format!("{label}（覆蓋 {pct}%）"),
            format!("{label} ({pct}% coverage)"),
        ));
    }
    if let Some(time) = s.strip_prefix("删除于 ") {
        let tt = sub(time);
        return Some(pick(
            locale,
            format!("刪除於 {tt}"),
            format!("Deleted {tt}"),
        ));
    }
    if let Some((name, oldest)) = split_pattern(
        s,
        "确定删除“",
        "”吗？回收站已满，将永久清除最早删除的“",
        "”。",
    ) {
        return Some(pick(
            locale,
            format!("確定刪除「{name}」嗎？回收站已滿，將永久清除最早刪除的「{oldest}」。"),
            format!("Delete \"{name}\"? Trash is full; the oldest item \"{oldest}\" will be permanently removed."),
        ));
    }
    if let Some(name) = strip_surround(s, "确定删除“", "”吗？删除后可在下方回收站找回。") {
        return Some(pick(
            locale,
            format!("確定刪除「{name}」嗎？刪除後可在下方回收站找回。"),
            format!("Delete \"{name}\"? You can restore it from Trash below."),
        ));
    }
    if let Some(name) = strip_surround(s, "将把“", "”恢复为内置内容，当前改动会被覆盖。") {
        return Some(pick(
            locale,
            format!("將把「{name}」恢復為內建內容，目前改動會被覆蓋。"),
            format!("Reset \"{name}\" to built-in content? Current changes will be overwritten."),
        ));
    }
    if let Some(count) = strip_surround(s, "只看重点 (", ")") {
        return Some(pick(
            locale,
            format!("只看重點 ({count})"),
            format!("Highlights ({count})"),
        ));
    }
    if let Some(name) = s.strip_prefix("已隐藏原默认模型 ") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("已隱藏原預設模型 {nt}"),
            format!("Hidden previous default model {nt}"),
        ));
    }
    if let Some(name) = s.strip_prefix("已隐藏 ") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("已隱藏 {nt}"),
            format!("Hidden {nt}"),
        ));
    }
    if let Some(n) = s.strip_prefix("同声传译 ") {
        return Some(pick(
            locale,
            format!("同步口譯 {n}"),
            format!("Interpret {n}"),
        ));
    }
    if let Some(n) = strip_surround(s, "修正 ", " 处") {
        return Some(pick(
            locale,
            format!("修正 {n} 處"),
            format!("{n} corrected"),
        ));
    }
    if let Some((total, ratio)) = split_pattern(s, "共 ", " 句 · 匹配度 ", "%") {
        return Some(pick(
            locale,
            format!("共 {total} 句 · 符合度 {ratio}%"),
            format!("{} · {ratio}% match", en_unit(total, "segment", "segments")),
        ));
    }
    if let Some(name) = s.strip_prefix("录音已保存：") {
        return Some(pick(
            locale,
            format!("錄音已儲存：{name}"),
            format!("Recording saved: {name}"),
        ));
    }
    if let Some(n) = strip_surround(s, "已载入 ", " 行") {
        return Some(pick(
            locale,
            format!("已載入 {n} 行"),
            format!("Loaded {}", en_unit(n, "line", "lines")),
        ));
    }
    if let Some(rem) = strip_surround(s, "包含输入文本，剩余 ", " 自动关闭。") {
        return Some(pick(
            locale,
            format!("包含輸入文字，剩餘 {rem} 自動關閉。"),
            format!("Includes transcript text; auto-disables in {rem}."),
        ));
    }
    if let Some(name) = strip_surround(
        s,
        "确定要卸载「",
        "」吗？卸载后会立即释放内存/显存并删除本地模型文件，下次使用需重新下载。",
    ) {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("確定要卸載「{nt}」嗎？卸載後會立即釋放記憶體/顯示記憶體並刪除本機模型檔案，下次使用需重新下載。"),
            format!("Uninstall \"{nt}\"? This frees RAM/VRAM and deletes local files; re-download is required for future use."),
        ));
    }
    if let Some(name) = s.strip_prefix("已卸载 ") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("已卸載 {nt}"),
            format!("Uninstalled {nt}"),
        ));
    }
    if let Some(ver) = s.strip_prefix("发现新版本 ") {
        return Some(pick(
            locale,
            format!("發現新版本 {ver}"),
            format!("New version {ver} available"),
        ));
    }
    if let Some(ver) = s.strip_prefix("当前版本 v") {
        return Some(pick(
            locale,
            format!("目前版本 v{ver}"),
            format!("Current version v{ver}"),
        ));
    }
    if let Some(n) = strip_surround(s, "查看 ", " 项更新") {
        return Some(pick(
            locale,
            format!("檢視 {n} 項更新"),
            format!("View {}", en_unit(n, "update", "updates")),
        ));
    }
    if let Some(extra) = strip_surround(s, "发现 ", " 可更新，点击「查看更新」前往升级") {
        let parts: Vec<String> = extra
            .split('、')
            .map(|part| {
                if let Some(n) = part.strip_suffix(" 个模型") {
                    pick(locale, format!("{n} 個模型"), en_unit(n, "model", "models"))
                } else if let Some(n) = part.strip_suffix(" 个官方插件") {
                    pick(
                        locale,
                        format!("{n} 個官方外掛"),
                        en_unit(n, "official plugin", "official plugins"),
                    )
                } else if let Some(n) = part.strip_suffix(" 个插件") {
                    pick(locale, format!("{n} 個外掛"), en_unit(n, "plugin", "plugins"))
                } else {
                    sub(part)
                }
            })
            .collect();
        let joined_hant = parts.join("、");
        let joined_en = parts.join(" & ");
        return Some(pick(
            locale,
            format!("發現 {joined_hant} 可更新，點擊「檢視更新」前往升級"),
            format!("Updates available for {joined_en}; click \"View Updates\" to upgrade"),
        ));
    }
    if let Some(n) = s.strip_suffix(" 个官方插件") && is_number_token(n) {
        return Some(pick(
            locale,
            format!("{n} 個官方外掛"),
            en_unit(n, "official plugin", "official plugins"),
        ));
    }
    if let Some(n) = s.strip_suffix(" 个本地模型") && is_number_token(n) {
        return Some(pick(
            locale,
            format!("{n} 個本機模型"),
            en_unit(n, "local model", "local models"),
        ));
    }
    if let Some(n) = s.strip_suffix(" 个插件") && is_number_token(n) {
        return Some(pick(
            locale,
            format!("{n} 個外掛"),
            en_unit(n, "plugin", "plugins"),
        ));
    }
    if let Some(n) = s.strip_suffix(" 个热词") && is_number_token(n) {
        return Some(pick(
            locale,
            format!("{n} 個熱詞"),
            en_unit(n, "hotword", "hotwords"),
        ));
    }
    if let Some(n) = strip_surround(s, "模型（已选 ", "）") {
        return Some(pick(
            locale,
            format!("模型（已選 {n}）"),
            format!("Models ({n} selected)"),
        ));
    }
    if let Some(t_str) = strip_surround(s, "已预载（加载耗时 ", "）") {
        return Some(pick(
            locale,
            format!("已預載（載入耗時 {t_str}）"),
            format!("Preloaded (load time {t_str})"),
        ));
    }
    if let Some(r) = strip_surround(s, "已驻留就绪（", "）") {
        return Some(pick(
            locale,
            format!("已駐留就緒（{r}）"),
            format!("Resident & ready ({r})"),
        ));
    }
    if let Some(ts) = s.strip_prefix("上次同步 ") {
        return Some(pick(
            locale,
            format!("上次同步 {ts}"),
            format!("Last synced {ts}"),
        ));
    }
    if let Some(n) = strip_surround(s, "已同步 ", " 个远端模型") {
        return Some(pick(
            locale,
            format!("已同步 {n} 個遠端模型"),
            format!("Synced {}", en_unit(n, "remote model", "remote models")),
        ));
    }
    if let Some((total, rest)) = split_pattern(s, "共 ", " / ", " 项")
        && let Some((limit, trash)) = rest.split_once(" 个模板 · 回收站 ")
    {
        return Some(pick(
            locale,
            format!("共 {total} / {limit} 個模板 · 回收站 {trash} 項"),
            format!("{total} / {limit} templates · {trash} in Trash"),
        ));
    }
    if let Some(name) = s.strip_prefix("当前生效：") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("目前生效：{nt}"),
            format!("Active: {nt}"),
        ));
    }
    if let Some((mem, rest)) = split_pattern(s, "这台电脑的", "不够，建议至少 ", "")
        && let Some((gb, mem2)) = rest.split_once(" GB ")
    {
        let mt = sub(mem);
        let mt2 = sub(mem2);
        return Some(pick(
            locale,
            format!("這台電腦的{mt}不夠，建議至少 {gb} GB {mt2}"),
            format!("Insufficient {mt} on this device; at least {gb} GB {mt2} recommended"),
        ));
    }
    if let Some(mem) = strip_surround(s, "这台电脑的", "偏小，能用，但可能比较慢") {
        let mt = sub(mem);
        return Some(pick(
            locale,
            format!("這台電腦的{mt}偏小，能用，但可能比較慢"),
            format!("Limited {mt} on this device; works but may be slow"),
        ));
    }
    if let Some(m) = strip_surround(s, "纯云端已生效，但尚未配置", "，对应能力暂不可用。") {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("純雲端已生效，但尚未設定{mt}，對應能力暫不可用。"),
            format!("Cloud-Only is active, but {mt} is not configured. That feature is unavailable."),
        ));
    }
    if let Some(m) = strip_surround(s, "当前使用 DeepSeek（", "），已按能力自动接入配套服务") {
        return Some(pick(
            locale,
            format!("目前使用 DeepSeek（{m}），已按能力自動接入配套服務"),
            format!("Using DeepSeek ({m}); companion services are linked automatically"),
        ));
    }
    if let Some(rest) = s.strip_prefix("· ") {
        let inner = sub(rest);
        if inner != rest {
            return Some(format!("· {inner}"));
        }
    }
    if let Some(w) = strip_surround(s, "松开后等待偏长（", "），建议检查识别与润色模型耗时占比。") {
        return Some(pick(
            locale,
            format!("放開後等待偏長（{w}），建議檢查辨識與潤飾模型耗時佔比。"),
            format!("Long post-release wait ({w}); check ASR and polish model breakdown."),
        ));
    }
    if let Some(p_ms) = strip_surround(
        s,
        "智能处理耗时 ",
        "，可考虑关闭思考档位或切换更快的模型。",
    ) {
        return Some(pick(
            locale,
            format!("智慧處理耗時 {p_ms}，可考慮關閉思考檔位或切換更快的模型。"),
            format!("Smart processing took {p_ms}; consider lowering reasoning effort or using a faster model."),
        ));
    }
    if let Some(m) = s.strip_prefix("本次处理模型：") {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("本次處理模型：{mt}"),
            format!("Model used: {mt}"),
        ));
    }
    if let Some((head, tail)) = s.split_once("，总耗时 ") {
        let head_t = sub(head);
        let tail_clean = tail.trim_end_matches('。');
        if let Some((tot, wait)) = tail_clean.split_once("，松开后等待 ") {
            let tt = sub(tot);
            let wt = sub(wait);
            return Some(pick(
                locale,
                format!("{head_t}，總耗時 {tt}，放開後等待 {wt}。"),
                format!("{head_t}, total {tt}, post-release {wt}."),
            ));
        }
        let tc = sub(tail_clean);
        return Some(pick(
            locale,
            format!("{head_t}，總耗時 {tc}。"),
            format!("{head_t}, total {tc}."),
        ));
    }
    if let Some(p) = s.strip_prefix("已融入补充：") {
        return Some(pick(
            locale,
            format!("已融入補充：{p}"),
            format!("Context applied: {p}"),
        ));
    }
    if let Some(head) = s.strip_suffix("（失败）") {
        let head_t = sub(head);
        return Some(pick(
            locale,
            format!("{head_t}（失敗）"),
            format!("{head_t} (Failed)"),
        ));
    }
    if let Some((fmt, count)) = split_pattern(s, "", " · ", " 条字幕") {
        return Some(pick(
            locale,
            format!("{fmt} · {count} 條字幕"),
            format!("{fmt} · {}", en_unit(count, "subtitle", "subtitles")),
        ));
    }
    if let Some(k) = s.strip_prefix("全局听写 · ") {
        return Some(pick(
            locale,
            format!("全域聽寫 · {k}"),
            format!("Global Dictation · {k}"),
        ));
    }
    if let Some((a, b)) = split_pattern(s, "", "提示音：", "") {
        let at = sub(a);
        let bt = sub(b);
        return Some(pick(
            locale,
            format!("{at}提示音：{bt}"),
            format!("{at} cue: {bt}"),
        ));
    }
    if let Some((hint, tok)) = split_pattern(s, "", "（插入 ", "）") {
        let ht = sub(hint);
        return Some(pick(
            locale,
            format!("{ht}（插入 {tok}）"),
            format!("{ht} (insert {tok})"),
        ));
    }
    if let Some((first, extra)) = split_pattern(s, "", "  (+", " 行)") {
        return Some(pick(
            locale,
            format!("{first}  (+{extra} 行)"),
            format!("{first}  (+{})", en_unit(extra, "line", "lines")),
        ));
    }
    if let Some(name) = s.strip_prefix("显示 ") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("顯示 {nt}"),
            format!("Show {nt}"),
        ));
    }
    if let Some(name) = s.strip_prefix("移除 ") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("移除 {nt}"),
            format!("Remove {nt}"),
        ));
    }
    if let Some(err) = strip_surround(s, "屏幕文字插件识别失败（", "），已降级为内置文字识别") {
        return Some(pick(
            locale,
            format!("螢幕文字外掛辨識失敗（{err}），已降級為內建文字辨識"),
            format!("Screen Text plugin failed ({err}); fell back to built-in OCR"),
        ));
    }
    if let Some(code) = strip_surround(s, "拉取远端模型列表失败（HTTP ", "）") {
        return Some(pick(
            locale,
            format!("拉取遠端模型列表失敗（HTTP {code}）"),
            format!("Failed to fetch remote models (HTTP {code})"),
        ));
    }
    if let Some(pct) = strip_surround(s, "已暂停 ", "%") {
        return Some(pick(
            locale,
            format!("已暫停 {pct}%"),
            format!("Paused {pct}%"),
        ));
    }
    if let Some(name) = s.strip_prefix("无法安全迁移 ") {
        return Some(pick(
            locale,
            format!("無法安全遷移 {name}"),
            format!("Unable to safely migrate {name}"),
        ));
    }
    if let Some((name, err)) = split_pattern(s, "备份目标目录已有文件失败（", "）：", "") {
        return Some(pick(
            locale,
            format!("備份目標目錄已有檔案失敗（{name}）：{err}"),
            format!("Failed to back up existing target file ({name}): {err}"),
        ));
    }
    if let Some(name) = s.strip_suffix(" 校验和不一致，请重新下载") {
        return Some(pick(
            locale,
            format!("{name} 校驗和不一致，請重新下載"),
            format!("{name} checksum mismatch; please download again"),
        ));
    }
    if let Some((name, err)) = split_pattern(s, "校验 ", " 失败：", "") {
        return Some(pick(
            locale,
            format!("校驗 {name} 失敗：{err}"),
            format!("Failed to verify {name}: {err}"),
        ));
    }
    if let Some(code) = strip_surround(s, "读取官方模型目录失败（HTTP ", "）") {
        return Some(pick(
            locale,
            format!("讀取官方模型目錄失敗（HTTP {code}）"),
            format!("Failed to fetch official model catalog (HTTP {code})"),
        ));
    }

    // 模型价格文案（约 ¥.../时、¥.../时、... 起）
    if let Some(p) = strip_surround(s, "约 ", "/时") {
        return Some(pick(
            locale,
            format!("約 {p}/時"),
            format!("Approx. {p}/hr"),
        ));
    }
    if let Some(p) = s.strip_suffix("/时")
        && (p.starts_with('¥') || p.starts_with('$') || p.chars().next().is_some_and(|c| c.is_ascii_digit()))
    {
        return Some(pick(locale, format!("{p}/時"), format!("{p}/hr")));
    }
    if let Some(p) = s.strip_suffix(" 起") {
        let pt = sub(p);
        return Some(pick(locale, format!("{pt} 起"), format!("From {pt}")));
    }

    // 侧栏更新提示后缀
    if let Some(lbl) = s.strip_suffix("（有可用更新）") {
        let lt = sub(lbl);
        return Some(pick(
            locale,
            format!("{lt}（有可用更新）"),
            format!("{lt} (Updates available)"),
        ));
    }

    // 右下角更新悬浮卡片（UpdateFloatingCard）
    if let Some((v, extras)) = split_pattern(s, "发现软件 ", " 及 ", "更新") {
        let mut total_items: u64 = 0;
        let parts: Vec<String> = extras
            .split('、')
            .map(|part| {
                if let Some(n) = part.strip_suffix(" 个模型") {
                    total_items += n.trim().parse::<u64>().unwrap_or(2);
                    pick(locale, format!("{n} 個模型"), en_unit(n, "model", "models"))
                } else if let Some(n) = part.strip_suffix(" 个插件") {
                    total_items += n.trim().parse::<u64>().unwrap_or(2);
                    pick(locale, format!("{n} 個外掛"), en_unit(n, "plugin", "plugins"))
                } else {
                    total_items += 2;
                    sub(part)
                }
            })
            .collect();
        let joined_hant = parts.join("、");
        let joined_en = parts.join(" & ");
        let noun = if total_items == 1 {
            "update"
        } else {
            "updates"
        };
        return Some(pick(
            locale,
            format!("發現軟體 {v} 及 {joined_hant}更新"),
            format!("SayIt {v} and {joined_en} {noun} available"),
        ));
    }
    if let Some(names) = s.strip_suffix(" 也有新版本可升级") {
        let items: Vec<String> = names.split('、').map(sub_name).collect();
        let joined_hant = items.join("、");
        let joined_en = items.join(", ");
        let en_clause = if items.len() == 1 {
            format!("{joined_en} also has an update available")
        } else {
            format!("{joined_en} also have updates available")
        };
        return Some(pick(
            locale,
            format!("{joined_hant} 也有新版本可升級"),
            en_clause,
        ));
    }
    if let Some(v) = strip_surround(s, "软件 ", " 已就绪") {
        return Some(pick(
            locale,
            format!("軟體 {v} 已就緒"),
            format!("SayIt {v} is ready"),
        ));
    }
    if let Some(sz) = s.strip_suffix(" · 点击查看更新内容并下载") {
        return Some(pick(
            locale,
            format!("{sz} · 點擊檢視更新內容並下載"),
            format!("{sz} · Click to view release notes and download"),
        ));
    }
    if let Some(v) = s.strip_prefix("发现软件新版本 ") {
        return Some(pick(
            locale,
            format!("發現軟體新版本 {v}"),
            format!("New version {v} available"),
        ));
    }
    if let Some((cur, sz)) = split_pattern(s, "当前 ", " · ", "") {
        let szt = sub_name(sz);
        return Some(pick(
            locale,
            format!("目前 {cur} · {szt}"),
            format!("Current {cur} · {szt}"),
        ));
    }
    if let Some(cur) = s.strip_prefix("当前 ")
        && cur.starts_with('v')
    {
        return Some(pick(
            locale,
            format!("目前 {cur}"),
            format!("Current {cur}"),
        ));
    }
    if let Some((name, ver)) = split_pattern(s, "", " 可更新至 ", "") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("{nt} 可更新至 {ver}"),
            format!("{nt} can update to {ver}"),
        ));
    }
    if let Some((m, p)) = split_pattern(s, "", " 个本地模型与 ", " 个插件有更新") {
        return Some(pick(
            locale,
            format!("{m} 個本機模型與 {p} 個外掛有更新"),
            format!(
                "{} & {} have updates",
                en_unit(m, "local model", "local models"),
                en_unit(p, "plugin", "plugins")
            ),
        ));
    }
    if let Some(n) = s.strip_suffix(" 个官方插件有更新") {
        return Some(pick(
            locale,
            format!("{n} 個官方外掛有更新"),
            format!(
                "{} available",
                en_unit(n, "official plugin update", "official plugin updates")
            ),
        ));
    }
    if let Some(n) = s.strip_suffix(" 个本地模型有更新") {
        return Some(pick(
            locale,
            format!("{n} 個本機模型有更新"),
            format!(
                "{} available",
                en_unit(n, "local model update", "local model updates")
            ),
        ));
    }

    // 在线看屏 / 软件上下文切换 & 第三方 OCR 确认
    if let Some(m) = strip_surround(
        s,
        "当前同时开启了「看屏识词」与「提问时允许看屏截图」。切换默认大模型为 ",
        " 后，听写时会发送本机识别的窗口文字，提问时会附带当前窗口截图。",
    ) {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("目前同時開啟了「看螢幕識詞」與「提問時允許看螢幕截圖」。切換預設大型模型為 {mt} 後，聽寫時會傳送本機辨識的視窗文字，提問時會附帶目前視窗截圖。"),
            format!("Both Screen Context and Screen Vision are enabled. Switching the default model to {mt} will send local window text during dictation and attach window screenshots for questions."),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "当前已开启「软件上下文」。切换至 ",
        " 后，提问时会将本机识别的当前窗口文字发送给该在线模型（截图不会上传）。",
    ) {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("目前已開啟「軟體上下文」。切換至 {mt} 後，提問時會將本機辨識的目前視窗文字傳送給該線上模型（截圖不會上傳）。"),
            format!("App Context is enabled. Switching to {mt} will send locally recognized window text to this cloud model when asking questions (screenshots are not uploaded)."),
        ));
    }
    if let Some(m) = strip_surround(
        s,
        "当前已开启「软件上下文 / 看屏识词」。切换至 ",
        " 后，本机识别的当前窗口文字会发送给该在线模型（截图不会上传）。",
    ) {
        let mt = sub_name(m);
        return Some(pick(
            locale,
            format!("目前已開啟「軟體上下文 / 看螢幕識詞」。切換至 {mt} 後，本機辨識的目前視窗文字會傳送給該線上模型（截圖不會上傳）。"),
            format!("App Context / Screen Context is enabled. Switching to {mt} will send locally recognized window text to this cloud model (screenshots are not uploaded)."),
        ));
    }
    if let Some(lbl) = strip_surround(
        s,
        "选择“",
        "”后，场景感知会把当前窗口截图发送给该第三方供应商进行识别。确认后才会保存选择并发送截图。",
    ) {
        return Some(pick(
            locale,
            format!("選擇「{lbl}」後，場景感知會把目前視窗截圖傳送給該第三方供應商進行辨識。確認後才會儲存選擇並傳送截圖。"),
            format!("Selecting \"{lbl}\" sends active window screenshots to this third-party provider for OCR. Confirm to save this choice and allow sending screenshots."),
        ));
    }

    // 引导向导 Agent 状态 & 快捷键占用
    if let Some(name) = s.strip_suffix(" 已安装，需先完成登录") {
        return Some(pick(
            locale,
            format!("{name} 已安裝，需先完成登入"),
            format!("{name} is installed; please sign in first"),
        ));
    }
    if let Some(name) = s.strip_suffix(" 未就绪，请检查安装与登录状态") {
        return Some(pick(
            locale,
            format!("{name} 未就緒，請檢查安裝與登入狀態"),
            format!("{name} is not ready; check installation and sign-in status"),
        ));
    }
    if let Some(name) = s.strip_suffix(" 未返回可用模型，请检查安装状态") {
        return Some(pick(
            locale,
            format!("{name} 未傳回可用模型，請檢查安裝狀態"),
            format!("{name} returned no available models; check installation"),
        ));
    }
    if let Some((key, owner)) = split_pattern(s, "快捷键「", "」已被", "占用") {
        let ot = sub(owner);
        return Some(pick(
            locale,
            format!("快速鍵「{key}」已被{ot}佔用"),
            format!("Shortcut \"{key}\" is already used by {ot}"),
        ));
    }

    // 离线模型包安装进度与确认文案
    if let Some(display) = strip_surround(s, "已安装 ", "，正在下载缺失的权重文件…") {
        let dt = sub_name(display);
        return Some(pick(
            locale,
            format!("已安裝 {dt}，正在下載缺失的權重檔案…"),
            format!("Installed {dt}; downloading missing weight files…"),
        ));
    }
    if let Some(rest) = s.strip_prefix("已安装离线模型包 ") {
        let rt = sub_name(rest);
        return Some(pick(
            locale,
            format!("已安裝離線模型套件 {rt}"),
            format!("Installed offline model pack {rt}"),
        ));
    }
    if let Some(sz) = strip_surround(
        s,
        "此离线包已内嵌全部模型权重（",
        "），确认后将校验并直接安装到本地模型目录。",
    ) {
        return Some(pick(
            locale,
            format!("此離線套件已內嵌全部模型權重（{sz}），確認後將校驗並直接安裝到本機模型目錄。"),
            format!("This offline package bundles all model weights ({sz}). Confirm to verify and install directly to the local models folder."),
        ));
    }
    if let Some(sz) = strip_surround(s, "此包已内嵌部分模型权重，安装后还将下载 ", " 的缺失文件。") {
        return Some(pick(
            locale,
            format!("此套件已內嵌部分模型權重，安裝後還將下載 {sz} 的缺失檔案。"),
            format!("This package bundles partial weights; {sz} of remaining files will be downloaded after install."),
        ));
    }
    if let Some(sz) = strip_surround(
        s,
        "此包仅含模型清单，不含权重文件。安装清单后还需联网下载 ",
        " 的权重，或拖入内嵌权重的离线 .sayit 模型包。",
    ) {
        return Some(pick(
            locale,
            format!("此套件僅含模型清單，不含權重檔案。安裝清單後還需連網下載 {sz} 的權重，或拖入內嵌權重的離線 .sayit 模型套件。"),
            format!("This package contains only the manifest without weights. Installing it will download {sz} online, or drop an offline .sayit package with bundled weights."),
        ));
    }

    // 模板删除回收站、本地模型语种、添加模型弹窗标题
    if let Some((name, oldest)) = split_pattern(
        s,
        "确认删除“",
        "”吗？移入回收站后仍可找回。回收站已满，将永久清除“",
        "”。",
    ) {
        return Some(pick(
            locale,
            format!("確認刪除「{name}」嗎？移入回收站後仍可找回。回收站已滿，將永久清除「{oldest}」。"),
            format!("Delete \"{name}\"? You can restore it from Trash. Trash is full; \"{oldest}\" will be permanently removed."),
        ));
    }
    if let Some(lang) = strip_surround(s, "本地模型不支持", "，请选择其他语言或翻译模型。") {
        let lt = sub(lang);
        return Some(pick(
            locale,
            format!("本機模型不支援{lt}，請選擇其他語言或翻譯模型。"),
            format!("Local model does not support {lt}. Choose another language or translation model."),
        ));
    }
    if let Some(pname) = s.strip_suffix(" · 添加识别模型") {
        let pt = sub(pname);
        return Some(pick(
            locale,
            format!("{pt} · 新增辨識模型"),
            format!("{pt} · Add Speech Model"),
        ));
    }

    // 时间轴对齐低匹配统计
    if let Some((total, rest)) = split_pattern(s, "共 ", " 句 · 匹配度 ", " 句偏低")
        && let Some((ratio, low)) = rest.split_once("% · ")
    {
        return Some(pick(
            locale,
            format!("共 {total} 句 · 符合度 {ratio}% · {low} 句偏低"),
            format!(
                "{} · {ratio}% match · {low} low",
                en_unit(total, "segment", "segments")
            ),
        ));
    }

    // 字幕一键本地清理结果
    if let Some(lbl) = s.strip_suffix("：未发现需要清理的内容") {
        let lt = sub(lbl);
        return Some(pick(
            locale,
            format!("{lt}：未發現需要清理的內容"),
            format!("{lt}: nothing to clean"),
        ));
    }
    if let Some((lbl, rest)) = split_pattern(s, "", "完成：调整 ", " 可撤销）")
        && let Some((changed_part, key)) = rest.rsplit_once("（")
    {
        let lt = sub(lbl);
        if let Some((changed, removed)) =
            split_pattern(changed_part, "", " 条（移除 ", " 条空句）")
        {
            return Some(pick(
                locale,
                format!("{lt}完成：調整 {changed} 條（移除 {removed} 條空句）（{key} 可復原）"),
                format!("{lt} complete: adjusted {changed}, removed {removed} empty ({key} to undo)"),
            ));
        }
        let changed = changed_part.trim_end_matches(" 条");
        return Some(pick(
            locale,
            format!("{lt}完成：調整 {changed} 條（{key} 可復原）"),
            format!("{lt} complete: adjusted {changed} ({key} to undo)"),
        ));
    }

    // 词库提案清理失败 / 上下文模板上限 / 测速来源 / 录音与文件保存 / 开发者试跑横幅
    if let Some(err) = strip_surround(s, "应用建议失败：无法清理提案文件（", "）") {
        return Some(pick(
            locale,
            format!("套用建議失敗：無法清理提案檔案（{err}）"),
            format!("Failed to apply proposal: could not remove proposal file ({err})"),
        ));
    }
    if let Some(max) = strip_surround(s, "上下文模板已接近 ", " 字符上限") {
        return Some(pick(
            locale,
            format!("上下文範本已接近 {max} 字元上限"),
            format!("Context template is approaching the {max}-character limit"),
        ));
    }
    if let Some(rest) = s.strip_prefix("最近听写来源：") {
        if let Some((app, scene)) = rest.split_once(" · 场景：") {
            let at = sub(app);
            let st = sub(scene);
            return Some(pick(
                locale,
                format!("最近聽寫來源：{at} · 場景：{st}"),
                format!("Last dictation source: {at} · Scene: {st}"),
            ));
        }
        let at = sub(rest);
        return Some(pick(
            locale,
            format!("最近聽寫來源：{at}"),
            format!("Last dictation source: {at}"),
        ));
    }
    if let Some((filename, warning)) = split_pattern(s, "录音已保存（", "），", "") {
        let wt = sub(warning);
        return Some(pick(
            locale,
            format!("錄音已儲存（{filename}），{wt}"),
            format!("Recording saved ({filename}), {wt}"),
        ));
    }
    if let Some(name) = s.strip_prefix("已保存到 ") {
        return Some(pick(
            locale,
            format!("已儲存到 {name}"),
            format!("Saved to {name}"),
        ));
    }
    if let Some((tpl, model)) = split_pattern(
        s,
        "当前模板「",
        "」· 模型「",
        "」（云端请求可能产生费用）。",
    ) {
        let tpl_t = sub(tpl);
        let model_t = sub_name(model);
        return Some(pick(
            locale,
            format!("目前範本「{tpl_t}」· 模型「{model_t}」（雲端請求可能產生費用）。"),
            format!("Template \"{tpl_t}\" · Model \"{model_t}\" (cloud requests may incur fees)."),
        ));
    }
    if let Some((tpl, model)) =
        split_pattern(s, "当前模板「", "」· 模型「", "」，仅在本机运行。")
    {
        let tpl_t = sub(tpl);
        let model_t = sub_name(model);
        return Some(pick(
            locale,
            format!("目前範本「{tpl_t}」· 模型「{model_t}」，僅在本機執行。"),
            format!("Template \"{tpl_t}\" · Model \"{model_t}\", running locally only."),
        ));
    }
    if let Some(word) = s.strip_prefix("已加入热词：") {
        return Some(pick(
            locale,
            format!("已加入熱詞：{word}"),
            format!("Added to hotwords: {word}"),
        ));
    }
    if let Some(pname) = strip_surround(s, "已安装 ", "，配置密钥后即可使用") {
        let pt = sub_name(pname);
        return Some(pick(
            locale,
            format!("已安裝 {pt}，設定金鑰後即可使用"),
            format!("Installed {pt}. Configure its API key to use it."),
        ));
    }
    if let Some(pname) = s.strip_prefix("已安装 ") {
        let pt = sub_name(pname);
        return Some(pick(
            locale,
            format!("已安裝 {pt}"),
            format!("Installed {pt}"),
        ));
    }
    if let Some(pname) = s.strip_prefix("已更新 ") {
        let pt = sub_name(pname);
        return Some(pick(
            locale,
            format!("已更新 {pt}"),
            format!("Updated {pt}"),
        ));
    }
    if let Some((model, n)) = split_pattern(s, "", "（", " 次）")
        && is_number_token(n)
    {
        let mt = sub_name(model);
        return Some(pick(
            locale,
            format!("{mt}（{n} 次）"),
            format!("{mt} ({})", en_unit(n, "run", "runs")),
        ));
    }
    if let Some((title, n)) = split_pattern(s, "", "（", " 字符）")
        && is_number_token(n)
    {
        let tt = sub(title);
        return Some(pick(
            locale,
            format!("{tt}（{n} 字元）"),
            format!("{tt} ({})", en_unit(n, "char", "chars")),
        ));
    }
    if let Some((dims, max_side)) = split_pattern(s, "", "（长边上限 ", "）")
        && is_number_token(max_side)
    {
        return Some(pick(
            locale,
            format!("{dims}（長邊上限 {max_side}）"),
            format!("{dims} (max side {max_side})"),
        ));
    }
    if let Some(backup) = s.strip_prefix("历史数据库异常，已自动重建空库并将原文件备份为 ") {
        return Some(pick(
            locale,
            format!("歷史資料庫異常，已自動重建空庫並將原檔案備份為 {backup}"),
            format!("History database was corrupted; rebuilt an empty database and backed up the original file to {backup}"),
        ));
    }
    if let Some(task) = s.strip_suffix("内容过长")
        && !task.is_empty()
    {
        let tt = sub(task);
        return Some(pick(
            locale,
            format!("{tt}內容過長"),
            format!("{tt} payload is too large"),
        ));
    }
    if let Some(rest) = s.strip_prefix("本地模型 · ") {
        let rt = sub_name(rest);
        return Some(pick(
            locale,
            format!("本機模型 · {rt}"),
            format!("Local Model · {rt}"),
        ));
    }
    if let Some(rest) = s.strip_prefix("专用翻译模型 · ") {
        let rt = sub_name(rest);
        return Some(pick(
            locale,
            format!("專用翻譯模型 · {rt}"),
            format!("Dedicated Translation · {rt}"),
        ));
    }
    if let Some((first, rest)) = split_pattern(s, "首字 ", " · 速率 ", "")
        && let Some((rate, total)) = rest.split_once(" tok/s · 总计 ")
    {
        let ft = sub(first);
        let tt = sub(total);
        return Some(pick(
            locale,
            format!("首字 {ft} · 速率 {rate} tok/s · 總計 {tt}"),
            format!("TTFT {ft} · {rate} tok/s · Total {tt}"),
        ));
    }
    if let Some((name, r)) = split_pattern(s, "生成最快的是 ", "（", " token/秒）") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("生成最快的是 {nt}（{r} token/秒）"),
            format!("Fastest throughput: {nt} ({r} tok/s)"),
        ));
    }
    if let Some(n) = strip_surround(s, "", " 个模型有失败的轮次，详情见每轮明细")
        && is_number_token(n)
    {
        return Some(pick(
            locale,
            format!("{n} 個模型有失敗的輪次，詳情見每輪明細"),
            format!(
                "{} had failed rounds — see per-round details",
                en_unit(n, "model", "models")
            ),
        ));
    }
    if let Some(model_name) = strip_surround(s, "说吧 AI 自动重排当前使用专用模型：", "。") {
        let mt = sub_name(model_name);
        return Some(pick(
            locale,
            format!("說吧 AI 自動重排目前使用專用模型：{mt}。"),
            format!("SayIt AI rerank currently uses dedicated model: {mt}."),
        ));
    }
    if let Some(mb) = strip_surround(s, "当前模型单次仅支持不超过 ", " MB 的文件") {
        return Some(pick(
            locale,
            format!("目前模型單次僅支援不超過 {mb} MB 的檔案"),
            format!("Current model supports files up to {mb} MB"),
        ));
    }
    if let Some(exts) = strip_surround(s, "当前模型仅支持 ", " 格式") {
        let is_multi = exts.contains('/') || exts.contains('、') || exts.contains(',');
        let word = if is_multi { "formats" } else { "format" };
        return Some(pick(
            locale,
            format!("目前模型僅支援 {exts} 格式"),
            format!("Current model only supports {exts} {word}"),
        ));
    }
    if let Some((avail, req)) = split_pattern(
        s,
        "这台 Mac 的内存偏小，显卡最多可用 ",
        "，建议至少 ",
        "",
    ) {
        return Some(pick(
            locale,
            format!("這台 Mac 的記憶體偏小，顯示卡最多可用 {avail}，建議至少 {req}"),
            format!("This Mac has limited memory ({avail} max GPU memory; at least {req} recommended)"),
        ));
    }
    if let Some(fname) = s.strip_prefix("文件：") {
        return Some(pick(
            locale,
            format!("檔案：{fname}"),
            format!("File: {fname}"),
        ));
    }
    if let Some(models) = s.strip_prefix("包含模型：") {
        let mt = sub_name(models);
        return Some(pick(
            locale,
            format!("包含模型：{mt}"),
            format!("Included models: {mt}"),
        ));
    }
    if let Some((base, warns)) = split_pattern(
        s,
        "",
        "（但旧目录部分文件未能清理：",
        "，可稍后手动删除）",
    ) {
        let bt = sub(base);
        let wt_en = warns.replace('、', ", ");
        return Some(pick(
            locale,
            format!("{bt}（但舊目錄部分檔案未能清理：{warns}，可稍後手動刪除）"),
            format!("{bt} (Some files in the old folder could not be cleaned up: {wt_en}; you can remove them manually later)"),
        ));
    }
    if let Some(warns) = strip_surround(
        s,
        "数据目录已切换，但旧目录部分文件未能清理（",
        "），可稍后手动删除。",
    ) {
        let wt_en = warns.replace('、', ", ");
        return Some(pick(
            locale,
            format!("資料目錄已切換，但舊目錄部分檔案未能清理（{warns}），可稍後手動刪除。"),
            format!("Data directory switched, but some files in the old folder could not be cleaned up ({wt_en}); you can remove them manually later."),
        ));
    }
    if let Some((copied, total)) = split_pattern(s, "", "/", " 个文件")
        && is_number_token(copied)
        && is_number_token(total)
    {
        return Some(pick(
            locale,
            format!("{copied}/{total} 個檔案"),
            format!("{copied}/{total} files"),
        ));
    }
    if let Some(name) = strip_surround(s, "填入 ", " 密钥") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("填入 {nt} 金鑰"),
            format!("Enter {nt} API Key"),
        ));
    }
    if let Some((n, label)) = split_pattern(s, "第 ", " 步：", "")
        && is_number_token(n)
    {
        let lt = sub(label);
        return Some(pick(
            locale,
            format!("第 {n} 步：{lt}"),
            format!("Step {n}: {lt}"),
        ));
    }
    if let Some((pid, expected)) = split_pattern(
        s,
        "更新资产归属产品（",
        "）与原生测试版（",
        "）不一致，已拒绝",
    ) {
        return Some(pick(
            locale,
            format!("更新資產歸屬產品（{pid}）與原生測試版（{expected}）不一致，已拒絕"),
            format!("Update asset product ({pid}) does not match native beta ({expected}); rejected"),
        ));
    }
    if let Some((pid, expected)) = split_pattern(
        s,
        "更新资产归属产品（",
        "）与当前应用（",
        "）不一致，已拒绝",
    ) {
        return Some(pick(
            locale,
            format!("更新資產歸屬產品（{pid}）與目前應用（{expected}）不一致，已拒絕"),
            format!("Update asset product ({pid}) does not match current app ({expected}); rejected"),
        ));
    }
    if let Some((ch, expected)) = split_pattern(
        s,
        "更新通道「",
        "」不属于原生测试版独立通道（",
        "），已拒绝",
    ) {
        return Some(pick(
            locale,
            format!("更新通道「{ch}」不屬於原生測試版獨立通道（{expected}），已拒絕"),
            format!("Update channel \"{ch}\" does not belong to native beta channel ({expected}); rejected"),
        ));
    }
    if let Some(ch) = strip_surround(s, "更新通道「", "」无效，已拒绝") {
        return Some(pick(
            locale,
            format!("更新通道「{ch}」無效，已拒絕"),
            format!("Update channel \"{ch}\" is invalid; rejected"),
        ));
    }
    if let Some(fname) = strip_surround(
        s,
        "安装包「",
        "」不是原生测试版专属资产（可能属于正式版），已拒绝操作",
    ) {
        return Some(pick(
            locale,
            format!("安裝套件「{fname}」不是原生測試版專屬資產（可能屬於正式版），已拒絕操作"),
            format!("Installer \"{fname}\" is not a native beta asset (may belong to stable); operation rejected"),
        ));
    }
    if let Some(fname) = strip_surround(
        s,
        "安装包「",
        "」与正式版资产命名规则不匹配，已拒绝操作",
    ) {
        return Some(pick(
            locale,
            format!("安裝套件「{fname}」與正式版資產命名規則不符，已拒絕操作"),
            format!("Installer \"{fname}\" does not match stable release naming rules; operation rejected"),
        ));
    }
    if let Some(code) = strip_surround(s, "打开安装包失败（退出码 ", "）") {
        return Some(pick(
            locale,
            format!("開啟安裝套件失敗（結束碼 {code}）"),
            format!("Failed to open installer (exit code {code})"),
        ));
    }
    if let Some((dir, err)) = split_pattern(s, "读取目录 ", " 失败：", "") {
        return Some(pick(
            locale,
            format!("讀取目錄 {dir} 失敗：{err}"),
            format!("Failed to read folder {dir}: {err}"),
        ));
    }
    if let Some((dir, err)) = split_pattern(s, "遍历目录 ", " 失败：", "") {
        return Some(pick(
            locale,
            format!("遍歷目錄 {dir} 失敗：{err}"),
            format!("Failed to traverse folder {dir}: {err}"),
        ));
    }
    if let Some((path, err)) = split_pattern(s, "读取文件属性 ", " 失败：", "") {
        return Some(pick(
            locale,
            format!("讀取檔案屬性 {path} 失敗：{err}"),
            format!("Failed to read file metadata for {path}: {err}"),
        ));
    }
    if let Some((rel, err)) = split_pattern(s, "备份目标目录已有文件失败（", "）：", "") {
        return Some(pick(
            locale,
            format!("備份目標目錄已有檔案失敗（{rel}）：{err}"),
            format!("Failed to back up existing target file ({rel}): {err}"),
        ));
    }
    if let Some((got, exp)) = split_pattern(s, "校验失败：已复制文件数 ", " 与源端 ", " 不一致") {
        return Some(pick(
            locale,
            format!("驗證失敗：已複製檔案數 {got} 與來源端 {exp} 不一致"),
            format!("Verification failed: copied file count {got} does not match source {exp}"),
        ));
    }
    if let Some((path, err)) = split_pattern(s, "校验失败：无法读取目标文件 ", "（", "）") {
        return Some(pick(
            locale,
            format!("驗證失敗：無法讀取目標檔案 {path}（{err}）"),
            format!("Verification failed: unable to read target file {path} ({err})"),
        ));
    }
    if let Some((path, rest)) = split_pattern(s, "校验失败：文件 ", " 字节数 ", " 不一致")
        && let Some((actual, exp)) = rest.split_once(" 与源端 ")
    {
        return Some(pick(
            locale,
            format!("驗證失敗：檔案 {path} 位元組數 {actual} 與來源端 {exp} 不一致"),
            format!("Verification failed: file {path} size {actual} does not match source {exp}"),
        ));
    }
    if let Some((got, exp)) = split_pattern(s, "校验失败：目标字节数 ", " 与源端 ", " 不一致") {
        return Some(pick(
            locale,
            format!("驗證失敗：目標位元組數 {got} 與來源端 {exp} 不一致"),
            format!("Verification failed: target byte count {got} does not match source {exp}"),
        ));
    }
    if let Some(backup) = s.strip_prefix(
        "测试版数据目录已切换并立即生效；默认目录中原有的同名旧文件已安全备份至 ",
    ) {
        return Some(pick(
            locale,
            format!("測試版資料目錄已切換並立即生效；預設目錄中原有的同名舊檔案已安全備份至 {backup}"),
            format!("Beta data directory switched and applied; conflicting files in the default folder were safely backed up to {backup}"),
        ));
    }
    if let Some(backup) = s.strip_prefix(
        "数据目录已切换并立即生效；默认目录中原有的同名旧文件已安全备份至 ",
    ) {
        return Some(pick(
            locale,
            format!("資料目錄已切換並立即生效；預設目錄中原有的同名舊檔案已安全備份至 {backup}"),
            format!("Data directory switched and applied; conflicting files in the default folder were safely backed up to {backup}"),
        ));
    }
    if let Some(name) = strip_surround(
        s,
        "确认卸载“",
        "”吗？卸载后会立即释放内存/显存并删除本地模型文件，下次使用需重新下载。",
    ) {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("確認卸載「{nt}」嗎？卸載後會立即釋放記憶體/顯示卡記憶體並刪除本機模型檔案，下次使用需重新下載。"),
            format!("Uninstall \"{nt}\"? This frees RAM/VRAM and deletes local files; re-download is required for future use."),
        ));
    }
    if let Some(name) = strip_surround(
        s,
        "确认卸载“",
        "”吗？卸载后会立即释放统一内存并删除本地模型文件，下次使用需重新下载。",
    ) {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("確認卸載「{nt}」嗎？卸載後會立即釋放統一記憶體並刪除本機模型檔案，下次使用需重新下載。"),
            format!("Uninstall \"{nt}\"? This frees unified memory and deletes local files; re-download is required for future use."),
        ));
    }
    if let Some(name) = strip_surround(
        s,
        "确认卸载“",
        "”吗？模型文件与该模型包的设置会被删除。",
    ) {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("確認卸載「{nt}」嗎？模型檔案與該模型套件的設定會被刪除。"),
            format!("Uninstall \"{nt}\"? Model files and pack settings will be removed."),
        ));
    }

    // 用途页诊断、运行模式切换 Toast、插件扫描、字幕/目录迁移与上下文调试诊断
    if let Some(name) = s.strip_suffix(" 还没有填写密钥。") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("{nt} 還沒有填寫金鑰。"),
            format!("{nt} is missing its API key."),
        ));
    }
    if let Some(name) = s.strip_suffix(" 的该识别模型已隐藏或不可用。") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("{nt} 的該辨識模型已隱藏或不可用。"),
            format!("This recognition model for {nt} is hidden or unavailable."),
        ));
    }
    if let Some(name) = s.strip_suffix(" 的该模型已隐藏或不可用。") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("{nt} 的該模型已隱藏或不可用。"),
            format!("This model for {nt} is hidden or unavailable."),
        ));
    }
    if let Some(name) = s.strip_suffix(" 尚未就绪或未登录。") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("{nt} 尚未就緒或未登入。"),
            format!("{nt} is not connected or signed in yet."),
        ));
    }
    if let Some(name) = s.strip_suffix("已关闭，请重新选择或") {
        let nt = sub_name(name);
        return Some(pick(
            locale,
            format!("{nt}已關閉，請重新選擇或"),
            format!("{nt} is turned off. Select another or"),
        ));
    }
    if let Some(missing) = strip_surround(s, "已切换至纯本地（缺少", "，可在「本地模型」安装）")
    {
        let mt = sub_name(missing);
        return Some(pick(
            locale,
            format!("已切換至純本機（缺少{mt}，可在「本機模型」安裝）"),
            format!("Switched to Local Only (missing {mt}; install under Local Models)"),
        ));
    }
    if let Some(missing) = strip_surround(s, "已切换至纯云端（尚未配置", "密钥）") {
        let mt = sub_name(missing);
        return Some(pick(
            locale,
            format!("已切換至純雲端（尚未設定{mt}金鑰）"),
            format!("Switched to Cloud Only (no {mt} key configured yet)"),
        ));
    }
    if let Some((n, e)) = split_pattern(s, "已重新扫描插件（发现 ", " 个，", " 项存在问题）") {
        return Some(pick(
            locale,
            format!("已重新掃描外掛（發現 {n} 個，{e} 項存在問題）"),
            format!(
                "Rescanned plugins ({n} found, {} with issues)",
                en_unit(e, "item", "items")
            ),
        ));
    }
    if let Some(n) = strip_surround(s, "已重新扫描插件（共 ", " 个已安装）") {
        return Some(pick(
            locale,
            format!("已重新掃描外掛（共 {n} 個已安裝）"),
            format!("Rescanned plugins ({n} installed)"),
        ));
    }
    if let Some((port, err)) = split_pattern(s, "本地字幕服务无法监听端口 ", "：", "") {
        let et = sub(err);
        return Some(pick(
            locale,
            format!("本機字幕服務無法監聽連接埠 {port}：{et}"),
            format!("Local caption server failed to listen on port {port}: {et}"),
        ));
    }
    if let Some(dir) = strip_surround(s, "目标目录 ", " 非空，请选择空目录或其他位置") {
        return Some(pick(
            locale,
            format!("目標目錄 {dir} 非空，請選擇空目錄或其他位置"),
            format!("Target directory {dir} is not empty. Choose an empty directory or another location."),
        ));
    }
    for kind in ["UIA", "AX"] {
        let prefix = format!("{kind} 读取耗时 ");
        if let Some((ms, rest)) = split_pattern(s, &prefix, " ms（选区 ", " 字）")
            && let Some((a, rest)) = rest.split_once(" 字 / 焦点 ")
            && let Some((b, rest)) = rest.split_once(" 字 / 光标 ")
            && let Some((c, d)) = rest.split_once(" 字 / 文档 ")
        {
            return Some(pick(
                locale,
                format!("{kind} 讀取耗時 {ms} ms（選區 {a} 字 / 焦點 {b} 字 / 游標 {c} 字 / 文件 {d} 字）"),
                format!("{kind} read took {ms} ms (selection {a} / focus {b} / caret {c} / document {d} chars)"),
            ));
        }
    }
    if let Some((wh, rest)) = split_pattern(s, "窗口截图 ", "（长边上限 ", " ms")
        && let Some((side, ms)) = rest.split_once("）耗时 ")
    {
        return Some(pick(
            locale,
            format!("視窗截圖 {wh}（長邊上限 {side}）耗時 {ms} ms"),
            format!("Window capture {wh} (max side {side}) took {ms} ms"),
        ));
    }
    if let Some((src, rest)) = split_pattern(s, "OCR 引擎「", "」耗时 ", " 字")
        && let Some((ms, rest)) = rest.split_once(" ms，识别 ")
        && let Some((blocks, chars)) = rest.split_once(" 块 / ")
    {
        let st = sub_name(src);
        return Some(pick(
            locale,
            format!("OCR 引擎「{st}」耗時 {ms} ms，辨識 {blocks} 塊 / {chars} 字"),
            format!(
                "OCR engine \"{st}\" took {ms} ms ({} / {})",
                en_unit(blocks, "block", "blocks"),
                en_unit(chars, "char", "chars")
            ),
        ));
    }
    match s {
        "敏感保护已拦截" => {
            return Some(pick(
                locale,
                "敏感保護已攔截".into(),
                "Blocked by privacy protection".into(),
            ));
        }
        "敏感应用、密码框或隐私黑名单拦截" => {
            return Some(pick(
                locale,
                "敏感應用、密碼框或隱私黑名單攔截".into(),
                "Blocked by sensitive app, password field, or privacy blocklist".into(),
            ));
        }
        "密码框保护已拦截" => {
            return Some(pick(
                locale,
                "密碼框保護已攔截".into(),
                "Blocked by password field protection".into(),
            ));
        }
        "已切换至纯本地模式（数据不上传云端）" => {
            return Some(pick(
                locale,
                "已切換至純本機模式（資料不上傳雲端）".into(),
                "Switched to Local Only mode (no cloud uploads)".into(),
            ));
        }
        "已切换至纯云端模式" => {
            return Some(pick(
                locale,
                "已切換至純雲端模式".into(),
                "Switched to Cloud Only mode".into(),
            ));
        }
        "已切回自定义模式，原模型搭配已还原" => {
            return Some(pick(
                locale,
                "已切回自訂模式，原模型搭配已還原".into(),
                "Switched back to Custom mode; previous setup restored".into(),
            ));
        }
        _ => {}
    }

    // 常见前缀错误 / 状态消息（"<中文前缀>：<详情>"）
    if s.contains("tccutil ") && s.contains('；') {
        let parts: Vec<String> = s.split('；').map(sub).collect();
        let joined = parts.join(if locale == Locale::En { "; " } else { "；" });
        if joined != s {
            return Some(joined);
        }
    }
    if let Some((svc, err)) =
        split_pattern(s, "启动 tccutil 清理失效 ", " 权限记录失败：", "")
    {
        let et = sub(err);
        return Some(pick(
            locale,
            format!("啟動 tccutil 清理失效 {svc} 權限紀錄失敗：{et}"),
            format!("Failed to launch tccutil to reset stale {svc} permission: {et}"),
        ));
    }
    if let Some((svc, status)) =
        split_pattern(s, "tccutil 清理失效 ", " 权限记录返回失败状态：", "")
    {
        return Some(pick(
            locale,
            format!("tccutil 清理失效 {svc} 權限紀錄傳回失敗狀態：{status}"),
            format!("tccutil failed to reset stale {svc} permission ({status})"),
        ));
    }
    if let Some(svc) = strip_surround(s, "tccutil 清理失效 ", " 权限记录超时") {
        return Some(pick(
            locale,
            format!("tccutil 清理失效 {svc} 權限紀錄逾時"),
            format!("tccutil timed out resetting stale {svc} permission"),
        ));
    }
    if let Some((svc, err)) = split_pattern(s, "等待 tccutil 清理 ", " 退出失败：", "") {
        let et = sub(err);
        return Some(pick(
            locale,
            format!("等待 tccutil 清理 {svc} 結束失敗：{et}"),
            format!("Failed waiting for tccutil to reset {svc}: {et}"),
        ));
    }

    const ERROR_PREFIXES: &[(&str, &str, &str)] = &[
        ("macOS 系统音频采集已停止：", "macOS 系統音訊擷取已停止：", "macOS system audio capture stopped: "),
        ("实时翻译配置无效：", "即時翻譯設定無效：", "Invalid live translation config: "),
        ("单句翻译失败，后续将自动重试：", "單句翻譯失敗，後續將自動重試：", "Segment translation failed; will retry automatically: "),
        ("目标目录不可写：", "目標目錄無法寫入：", "Target directory is not writable: "),
        ("窗口截图失败：", "視窗截圖失敗：", "Window capture failed: "),
        ("解码窗口截图失败：", "解碼視窗截圖失敗：", "Failed to decode window screenshot: "),
        ("解码 macOS 窗口截图失败：", "解碼 macOS 視窗截圖失敗：", "Failed to decode macOS window screenshot: "),
        ("编码窗口截图失败：", "編碼視窗截圖失敗：", "Failed to encode window screenshot: "),
        ("文字识别失败：", "文字辨識失敗：", "OCR failed: "),
        ("同步失败：", "同步失敗：", "Sync failed: "),
        ("获取失败：", "取得失敗：", "Fetch failed: "),
        ("获取热词失败：", "取得熱詞失敗：", "Failed to fetch hotwords: "),
        ("清除云端词表失败：", "清除雲端詞表失敗：", "Failed to clear cloud vocabulary: "),
        ("忽略建议失败：", "忽略建議失敗：", "Failed to dismiss proposal: "),
        ("导出失败：", "匯出失敗：", "Export failed: "),
        ("迁移失败：", "遷移失敗：", "Migration failed: "),
        ("重置失败：", "重設失敗：", "Reset failed: "),
        ("偏好读取失败，已暂停自动保存：", "偏好讀取失敗，已暫停自動儲存：", "Failed to load preferences; auto-save paused: "),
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
        ("播放历史录音失败：", "播放歷史錄音失敗：", "Failed to play history audio: "),
        ("启动录音回放失败：", "啟動錄音回放失敗：", "Failed to start audio playback: "),
        ("读取音频输出配置失败：", "讀取音訊輸出設定失敗：", "Failed to read audio output config: "),
        ("检查麦克风失败：", "檢查麥克風失敗：", "Microphone check failed: "),
        ("无法读取自定义提示音：", "無法讀取自訂提示音：", "Failed to read custom cue: "),
        ("无法使用麦克风：", "無法使用麥克風：", "Unable to use microphone: "),
        ("鼠标手势不可用：", "滑鼠手勢不可用：", "Mouse gestures unavailable: "),
        ("鼠标手势暂不可用：", "滑鼠手勢暫不可用：", "Mouse gestures unavailable: "),
        ("未生效：", "未生效：", "Not active: "),
        ("读取官方模型列表失败：", "讀取官方模型列表失敗：", "Failed to fetch official model catalog: "),
        ("学习记忆保存失败：", "學習記憶儲存失敗：", "Failed to save learning memory: "),
        ("清空使用统计失败：", "清空使用統計失敗：", "Failed to clear usage stats: "),
        ("删除历史失败：", "刪除歷史失敗：", "Failed to delete history: "),
        ("抓拍失败：", "抓拍失敗：", "Capture failed: "),
        ("抓拍任务异常：", "抓拍工作異常：", "Capture task error: "),
        ("无法创建记录目录：", "無法建立記錄目錄：", "Failed to create traces folder: "),
        ("启动 llama-server 失败：", "啟動 llama-server 失敗：", "Failed to start llama-server: "),
        ("本地微调模型请求失败：", "本機微調模型請求失敗：", "Local fine-tuned model request failed: "),
        ("历史保存失败：", "歷史儲存失敗：", "Failed to save history: "),
        ("打开历史数据库失败：", "開啟歷史資料庫失敗：", "Failed to open history database: "),
        ("保存历史记录失败：", "儲存歷史紀錄失敗：", "Failed to save history entry: "),
        ("删除历史记录失败：", "刪除歷史紀錄失敗：", "Failed to delete history entry: "),
        ("保存使用统计失败：", "儲存使用統計失敗：", "Failed to save usage stats: "),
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
        ("保存字幕过滤配置失败：", "儲存字幕過濾設定失敗：", "Failed to save subtitle filter settings: "),
        ("重启应用失败：", "重新啟動應用失敗：", "Failed to restart app: "),
        ("试运行失败：", "試執行失敗：", "Test run failed: "),
        ("关联音视频失败：", "關聯音視訊失敗：", "Failed to link media: "),
        ("读取字幕失败：", "讀取字幕失敗：", "Failed to load subtitles: "),
        ("无法创建日志目录：", "無法建立日誌目錄：", "Failed to create logs folder: "),
        ("无法打开日志目录：", "無法開啟日誌目錄：", "Failed to open logs folder: "),
        ("无法打开数据目录：", "無法開啟資料目錄：", "Failed to open data folder: "),
        ("写入诊断包失败：", "寫入診斷包失敗：", "Failed to write diagnostic archive: "),
        ("无法打开录音文件夹：", "無法開啟錄音資料夾：", "Failed to open recordings folder: "),
        ("在线润色失败，已使用识别结果：", "線上潤飾失敗，已使用辨識結果：", "Cloud polish failed; raw transcript used: "),
        ("本地整理失败，已使用识别结果：", "本機整理失敗，已使用辨識結果：", "Local polish failed; raw transcript used: "),
        ("本地规则处理失败，已使用识别结果：", "本機規則處理失敗，已使用辨識結果：", "Local rules failed; raw transcript used: "),
        ("意图执行失败，已按普通听写处理：", "意圖執行失敗，已按普通聽寫處理：", "Intent action failed; fell back to dictation: "),
        ("已保留无标点识别结果：", "已保留無標點辨識結果：", "Kept unpunctuated transcript: "),
        ("常驻加载失败：", "常駐載入失敗：", "Failed to preload resident model: "),
        ("重新扫描失败：", "重新掃描失敗：", "Rescan failed: "),
        ("卸载模型失败（请确认模型未在使用中）：", "卸載模型失敗（請確認模型未在使用中）：", "Failed to uninstall model (make sure it is not in use): "),
        ("请先配置插件密钥字段：", "請先設定外掛金鑰欄位：", "Please configure plugin secret field: "),
        ("测试版数据目录不可写：", "測試版資料目錄不可寫入：", "Beta data directory is not writable: "),
        ("重置失败：", "重設失敗：", "Reset failed: "),
        ("磁盘数据已清理，但重置偏好写入失败：", "磁碟資料已清理，但重設偏好寫入失敗：", "Disk data cleared, but saving reset preferences failed: "),
        ("请求辅助功能权限失败：", "請求輔助使用權限失敗：", "Failed to request Accessibility permission: "),
        ("无法打开浏览器：", "無法開啟瀏覽器：", "Unable to open browser: "),
        ("重新扫描失败：", "重新掃描失敗：", "Rescan failed: "),
        ("目标目录写入校验失败：", "目標目錄寫入驗證失敗：", "Target folder write check failed: "),
        ("无法检查目标目录内容：", "無法檢查目標目錄內容：", "Unable to inspect target folder contents: "),
        ("数据目录包含不允许迁移的符号链接：", "資料目錄包含不允許遷移的符號連結：", "Data folder contains a symlink that cannot be migrated: "),
        ("无法查询目标磁盘剩余空间：", "無法查詢目標磁碟剩餘空間：", "Unable to check free disk space on target: "),
        ("检查备份目录属性失败：", "檢查備份目錄屬性失敗：", "Failed to inspect backup folder metadata: "),
        ("创建恢复备份目录失败：", "建立復原備份目錄失敗：", "Failed to create backup folder: "),
        ("检查目标文件失败：", "檢查目標檔案失敗：", "Failed to inspect target file: "),
        ("目标中存在无法安全备份的符号链接或目录碰撞：", "目標中存在無法安全備份的符號連結或目錄衝突：", "Target contains a symlink or folder conflict that cannot be safely backed up: "),
        ("创建备份子目录失败：", "建立備份子目錄失敗：", "Failed to create backup subfolder: "),
        ("创建目录失败：", "建立目錄失敗：", "Failed to create folder: "),
        ("打开源文件失败：", "開啟來源檔案失敗：", "Failed to open source file: "),
        ("创建目标文件失败：", "建立目標檔案失敗：", "Failed to create target file: "),
        ("读取源文件失败：", "讀取來源檔案失敗：", "Failed to read source file: "),
        ("写入目标文件失败：", "寫入目標檔案失敗：", "Failed to write target file: "),
        ("落盘目标文件失败：", "寫入磁碟目標檔案失敗：", "Failed to flush target file to disk: "),
        ("校验失败：目标缺少文件 ", "驗證失敗：目標缺少檔案 ", "Verification failed: target is missing file "),
        ("读取日志目录失败：", "讀取日誌目錄失敗：", "Failed to read log folder: "),
        ("枚举日志文件失败：", "列舉日誌檔案失敗：", "Failed to list log files: "),
        ("删除日志文件失败：", "刪除日誌檔案失敗：", "Failed to delete log file: "),
        ("测试版数据目录写入校验失败：", "測試版資料目錄寫入驗證失敗：", "Beta data directory write check failed: "),
        ("安装包文件名非法：", "安裝套件檔案名稱非法：", "Invalid installer filename: "),
        ("安装包扩展名与当前平台不匹配：", "安裝套件副檔名與目前平台不相符：", "Installer extension does not match current platform: "),
        ("读取安装包文件失败：", "讀取安裝套件檔案失敗：", "Failed to read installer file: "),
        ("校验安装包失败：", "驗證安裝套件失敗：", "Failed to verify installer: "),
        ("启动安装程序失败：", "啟動安裝程式失敗：", "Failed to launch installer: "),
        ("打开安装包失败：", "開啟安裝套件失敗：", "Failed to open installer: "),
        ("创建软件播放音频流失败：", "建立軟體播放音訊串流失敗：", "Failed to create audio playback stream: "),
        ("读取播放设备音频配置失败：", "讀取播放裝置音訊設定失敗：", "Failed to read playback device audio config: "),
        ("播放设备使用暂不支持的采样格式：", "播放裝置使用暫不支援的取樣格式：", "Playback device uses an unsupported sample format: "),
        ("无法启动软件音频播放线程：", "無法啟動軟體音訊播放執行緒：", "Failed to start audio playback thread: "),
        ("本地字幕服务已中断：", "本機字幕服務已中斷：", "Local subtitle server interrupted: "),
        ("快捷键抓拍注册失败：", "快捷鍵抓拍註冊失敗：", "Failed to register capture hotkey: "),
        ("启动服务进程失败：", "啟動服務程序失敗：", "Failed to start service process: "),
        ("大语言模型请求失败：", "大型語言模型請求失敗：", "LLM request failed: "),
        ("无法打开系统设置：", "無法開啟系統設定：", "Unable to open System Settings: "),
        ("重置权限失败：", "重設權限失敗：", "Failed to reset permissions: "),
        ("无法启动指向测试：", "無法啟動指向測試：", "Failed to start pointer probe: "),
        ("无效的 macOS Bundle ID：", "無效的 macOS Bundle ID：", "Invalid macOS Bundle ID: "),
        ("不支持重置的 macOS 权限服务：", "不支援重設的 macOS 權限服務：", "Unsupported macOS permission service for reset: "),
        ("模型调用失败：", "模型呼叫失敗：", "Model request failed: "),
        ("网络请求失败：", "網路請求失敗：", "Network request failed: "),
        ("插件执行失败：", "外掛執行失敗：", "Plugin execution failed: "),
        ("识别失败：", "辨識失敗：", "Recognition failed: "),
        ("翻译失败：", "翻譯失敗：", "Translation failed: "),
        ("同传失败：", "同步口譯失敗：", "Interpretation failed: "),
        ("连接失败：", "連線失敗：", "Connection failed: "),
        ("请求失败：", "請求失敗：", "Request failed: "),
        ("读取失败：", "讀取失敗：", "Read failed: "),
        ("保存失败：", "儲存失敗：", "Save failed: "),
        ("未知的胶囊状态：", "未知的膠囊狀態：", "Unknown capsule state: "),
        ("未知的悬浮球状态：", "未知的懸浮球狀態：", "Unknown orb state: "),
        ("JSON 格式无效：", "JSON 格式無效：", "Invalid JSON: "),
        ("失败：", "失敗：", "Failed: "),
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

    if let Some(localized) = localize_model_suffixes(locale, s) {
        return Some(localized);
    }

    for sep in [" / ", " · "] {
        if s.contains(sep) {
            let parts: Vec<String> = s.split(sep).map(sub).collect();
            let joined = parts.join(sep);
            if joined != s {
                return Some(joined);
            }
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
            t_for(Locale::En, "同步失败：模型加载失败"),
            "Sync failed: Failed to load model"
        );
        assert_eq!(
            t_for(Locale::En, "发现 1 个本地模型、2 个官方插件 可更新，点击「查看更新」前往升级"),
            "Updates available for 1 local model & 2 official plugins; click \"View Updates\" to upgrade"
        );
        assert_eq!(
            t_for(Locale::En, "阿里云百炼 / qwen4-max"),
            "Alibaba DashScope / qwen4-max"
        );
        assert_eq!(
            t_for(Locale::En, "3/10 个文件"),
            "3/10 files"
        );
        assert_eq!(
            t_for(Locale::En, "成功 1 次 · 输出 9 字 · 口述 0 分钟 · 估算节省 0 分钟"),
            "1 session · 9 chars · Spoken 0 min · Est. saved 0 min"
        );
        assert_eq!(
            t_for(Locale::En, "版本 0.1.0-nsh-beta"),
            "Version 0.1.0-nsh-beta"
        );
        assert_eq!(
            t_for(Locale::En, "只看重点 (3)"),
            "Highlights (3)"
        );
        assert_eq!(
            t_for(Locale::En, "修正 5 处"),
            "5 corrected"
        );
        assert_eq!(
            t_for(Locale::En, "共 20 句 · 匹配度 85%"),
            "20 segments · 85% match"
        );
        assert_eq!(
            t_for(Locale::En, "LUFS -18.2｜RMS -21.0 dB｜峰值 -3.4 dB"),
            "LUFS -18.2 | RMS -21.0 dB | Peak -3.4 dB"
        );
        assert_eq!(
            t_for(Locale::En, "· 本次处理模型：deepseek-chat"),
            "· Model used: deepseek-chat"
        );
        assert_eq!(
            t_for(Locale::En, "成功，总耗时 1.2 秒，松开后等待 300 毫秒。"),
            "Success, total 1.2s, post-release 300 ms."
        );
        assert_eq!(
            t_for(Locale::En, "包含输入文本，将在 15 分钟内自动关闭。"),
            "Includes transcript text; turns off automatically within 15 min."
        );
        assert_eq!(
            t_for(
                Locale::En,
                "合计约占 1.2 GB 内存 · 当前空闲偏少，已选更轻的组合"
            ),
            "Total ~1.2 GB RAM · Low free memory; lighter combo selected"
        );
        assert_eq!(
            t_for(
                Locale::En,
                "本次共记录 3 句，译后音频时长 00:12。直接复用会话译音与分句信息生成，无需额外调用识别或对齐接口。"
            ),
            "Recorded 3 segments (translated audio 00:12). Generated directly from session audio and segments with no extra API calls."
        );
        assert_eq!(
            t_for(
                Locale::En,
                "确定要卸载「Paraformer」吗？卸载后会立即释放内存/显存并删除本地模型文件，下次使用需重新下载。"
            ),
            "Uninstall \"Paraformer\"? This frees RAM/VRAM and deletes local files; re-download is required for future use."
        );
        assert_eq!(
            t_for(Locale::En, "快捷键「Ctrl+Shift+D」（按住）与全局听写冲突"),
            "Shortcut \"Ctrl+Shift+D\" (Hold) conflicts with Global Dictation"
        );
        // D6 定价、D11 侧栏更新后缀、D12 修复规则、D13 更新浮卡、D15 动态提示
        assert_eq!(t_for(Locale::En, "约 ¥0.36/时"), "Approx. ¥0.36/hr");
        assert_eq!(t_for(Locale::ZhHant, "约 ¥0.36/时"), "約 ¥0.36/時");
        assert_eq!(t_for(Locale::En, "¥1.2/时"), "¥1.2/hr");
        assert_eq!(t_for(Locale::En, "¥0.5 / ¥2 起"), "From ¥0.5 / ¥2");
        assert_eq!(t_for(Locale::En, "本地免费"), "Local Free");
        assert_eq!(t_for(Locale::En, "系统内置"), "System Built-in");
        assert_eq!(
            t_for(Locale::En, "设置（有可用更新）"),
            "Settings (Updates available)"
        );
        assert_eq!(
            t_for(
                Locale::En,
                "纯本地已生效，但未安装或未启用本地语音识别，对应能力已暂停且不会回落在线。"
            ),
            "Local-Only is active, but Local ASR is not installed or enabled. That feature is paused without cloud fallback."
        );
        assert_eq!(
            t_for(
                Locale::En,
                "当前已开启「提问时允许看屏截图」。切换至支持视觉的 GPT-4o 后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。"
            ),
            "Screen Vision is enabled. Switching to vision-capable GPT-4o will attach a screenshot of your active window when asking questions."
        );
        assert_eq!(
            t_for(Locale::En, "发现软件 v2.3.0 及 1 个模型、2 个插件更新"),
            "SayIt v2.3.0 and 1 model & 2 plugins updates available"
        );
        assert_eq!(
            t_for(Locale::En, "2 个本地模型与 1 个插件有更新"),
            "2 local models & 1 plugin have updates"
        );
        assert_eq!(
            t_for(Locale::En, "快捷键「Alt+Q」已被「智能助手」占用"),
            "Shortcut \"Alt+Q\" is already used by \"Voice Assistant\""
        );
        assert_eq!(
            t_for(Locale::En, "选中文字，按一下 Ctrl+E"),
            "Select text, Press Ctrl+E"
        );
        assert_eq!(
            t_for(Locale::En, "共 10 句 · 匹配度 75% · 2 句偏低"),
            "10 segments · 75% match · 2 low"
        );
        assert_eq!(
            t_for(
                Locale::En,
                "当前模板「日常」· 模型「DeepSeek」（云端请求可能产生费用）。"
            ),
            "Template \"Daily\" · Model \"DeepSeek\" (cloud requests may incur fees)."
        );
        assert_eq!(
            t_for(
                Locale::En,
                "发现 2 个模型、1 个插件 可更新，点击「查看更新」前往升级"
            ),
            "Updates available for 2 models & 1 plugin; click \"View Updates\" to upgrade"
        );
        // 供应商、本地 ASR、单复数与调试文案三语回归断言
        assert_eq!(t_for(Locale::ZhHant, "硅基流动"), "矽基流動");
        assert_eq!(t_for(Locale::En, "硅基流动"), "SiliconFlow");
        assert_eq!(
            t_for(Locale::En, "Cohere Transcribe 2 文件识别"),
            "Cohere Transcribe 2 File ASR"
        );
        assert_eq!(
            t_for(Locale::ZhHant, "Cohere Transcribe 2 文件识别"),
            "Cohere Transcribe 2 檔案辨識"
        );
        assert_eq!(
            t_for(Locale::En, "Qwen3-ASR-1.7B 整句"),
            "Qwen3-ASR-1.7B Sentence"
        );
        assert_eq!(
            t_for(Locale::En, "Fun-ASR-Nano CTC 整句 INT8（无标点）"),
            "Fun-ASR-Nano CTC Sentence INT8 (No Punctuation)"
        );
        assert_eq!(
            t_for(Locale::En, "已就绪 · 1920 × 1080"),
            "Ready · 1920 × 1080"
        );
        assert_eq!(
            t_for(Locale::En, "已就绪 · 本地模型"),
            "Ready · Local Models"
        );
        assert_eq!(t_for(Locale::En, "1 项需要处理"), "1 item needs attention");
        assert_eq!(t_for(Locale::En, "查看 1 项更新"), "View 1 update");
        assert_eq!(t_for(Locale::En, "已导出 1 个文件"), "Exported 1 file");
        assert_eq!(t_for(Locale::En, "已载入 1 行"), "Loaded 1 line");
        assert_eq!(t_for(Locale::En, "1 个热词"), "1 hotword");
        assert_eq!(
            t_for(Locale::En, "1280×720（长边上限 1600）"),
            "1280×720 (max side 1600)"
        );
        assert_eq!(
            t_for(Locale::En, "System Prompt（42 字符）"),
            "System Prompt (42 chars)"
        );
        assert_eq!(
            t_for(Locale::En, "全局 · 3 次 · 生效中"),
            "Global · 3× · Active"
        );
        assert_eq!(
            t_for(Locale::En, "管理快捷键、模型与历史记录"),
            "Manage shortcuts, models, and history"
        );
        assert_eq!(
            t_for(
                Locale::En,
                "Caps Lock 全局快捷键需要授予「输入监控」权限"
            ),
            "Caps Lock global shortcut requires Input Monitoring permission"
        );
        assert_eq!(t_for(Locale::En, "当前版本 v2.2.12"), "Current version v2.2.12");
        assert_eq!(t_for(Locale::En, "已加入热词：Antigravity"), "Added to hotwords: Antigravity");
        assert_eq!(t_for(Locale::En, "deepseek-chat（4 次）"), "deepseek-chat (4 runs)");
        assert_eq!(
            t_for(Locale::En, "首字 120 毫秒 · 速率 45 tok/s · 总计 1.20 秒"),
            "TTFT 120 ms · 45 tok/s · Total 1.20s"
        );
        assert_eq!(
            t_for(Locale::En, "当前模型单次仅支持不超过 25 MB 的文件"),
            "Current model supports files up to 25 MB"
        );
        assert_eq!(
            t_for(Locale::En, "当前模型仅支持 wav / mp3 格式"),
            "Current model only supports wav / mp3 formats"
        );
        assert_eq!(
            t_for(Locale::En, "这台 Mac 的内存偏小，显卡最多可用 10.5 GB，建议至少 16 GB"),
            "This Mac has limited memory (10.5 GB max GPU memory; at least 16 GB recommended)"
        );
        assert_eq!(
            t_for(Locale::En, "这台电脑的显卡不够，建议至少 8 GB 显存"),
            "Insufficient GPU on this device; at least 8 GB VRAM recommended"
        );
        assert_eq!(
            t_for(Locale::En, "说吧 AI 自动重排当前使用专用模型：Qwen3-1.7B。"),
            "SayIt AI rerank currently uses dedicated model: Qwen3-1.7B."
        );
        assert_eq!(t_for(Locale::En, "听写失败"), "Dictation Failed");
        // Batch 18D (D-18..D-22) 回归断言
        assert_eq!(
            t_for(
                Locale::En,
                "首字最快的是 阿里云百炼 / qwen-plus（120 毫秒），生成最快的是 DeepSeek / deepseek-chat（45 token/秒）"
            ),
            "Fastest TTFT: Alibaba DashScope / qwen-plus (120 ms), fastest throughput: DeepSeek / deepseek-chat (45 tok/s)"
        );
        assert_eq!(
            t_for(Locale::En, "首字最快的是 阿里云百炼 / qwen-plus（120 毫秒）"),
            "Fastest TTFT: Alibaba DashScope / qwen-plus (120 ms)"
        );
        assert_eq!(
            t_for(Locale::En, "阿里云百炼 还没有填写密钥。"),
            "Alibaba DashScope is missing its API key."
        );
        assert_eq!(
            t_for(Locale::En, "硅基流动 的该识别模型已隐藏或不可用。"),
            "This recognition model for SiliconFlow is hidden or unavailable."
        );
        assert_eq!(
            t_for(Locale::En, "阿里云百炼 的该模型已隐藏或不可用。"),
            "This model for Alibaba DashScope is hidden or unavailable."
        );
        assert_eq!(
            t_for(
                Locale::En,
                "纯本地已生效，但未安装或未启用本地语音识别、本地润色模型，对应能力已暂停且不会回落在线。"
            ),
            "Local-Only is active, but Local ASR, Local Polish is not installed or enabled. That feature is paused without cloud fallback."
        );
        assert_eq!(
            t_for(
                Locale::En,
                "纯云端已生效，但尚未配置云端识别模型、默认大模型，对应能力暂不可用。"
            ),
            "Cloud-Only is active, but Cloud ASR Model, Default LLM is not configured. That feature is unavailable."
        );
        assert_eq!(
            t_for(Locale::En, "功能：语音识别、大模型"),
            "Capabilities: Speech Recognition, LLMs"
        );
        assert_eq!(
            t_for(Locale::En, "访问域名：api.example.com、auth.example.com"),
            "Allowed hosts: api.example.com, auth.example.com"
        );
        assert_eq!(
            t_for(Locale::En, "新增常用词：Rust、Tauri"),
            "Add hotwords: Rust, Tauri"
        );
        assert_eq!(
            t_for(Locale::En, "新增自动替换：foo → bar；baz → qux"),
            "Add replacements: foo → bar; baz → qux"
        );
        assert_eq!(
            t_for(Locale::En, "Claude Code 尚未就绪或未登录。"),
            "Claude Code is not connected or signed in yet."
        );
        assert_eq!(
            t_for(Locale::En, "Qwen3.5-0.8B（轻量）已关闭，请重新选择或"),
            "Qwen3.5-0.8B (Light) is turned off. Select another or"
        );
        assert_eq!(
            t_for(
                Locale::En,
                "已切换至纯本地（缺少本地语音识别、本地润色模型，可在「本地模型」安装）"
            ),
            "Switched to Local Only (missing Local ASR, Local Polish; install under Local Models)"
        );
        assert_eq!(
            t_for(Locale::En, "已切换至纯云端（尚未配置云端识别模型、默认大模型密钥）"),
            "Switched to Cloud Only (no Cloud ASR Model, Default LLM key configured yet)"
        );
        assert_eq!(
            t_for(Locale::En, "已重新扫描插件（发现 3 个，1 项存在问题）"),
            "Rescanned plugins (3 found, 1 item with issues)"
        );
        assert_eq!(
            t_for(Locale::En, "已重新扫描插件（共 2 个已安装）"),
            "Rescanned plugins (2 installed)"
        );
        assert_eq!(
            t_for(Locale::En, "本地字幕服务无法监听端口 57322：地址已被占用"),
            "Local caption server failed to listen on port 57322: 地址已被占用"
        );
        assert_eq!(
            t_for(Locale::En, "目标目录 C:\\tmp 非空，请选择空目录或其他位置"),
            "Target directory C:\\tmp is not empty. Choose an empty directory or another location."
        );
        assert_eq!(
            t_for(Locale::En, "UIA 读取耗时 12 ms（选区 0 字 / 焦点 5 字 / 光标 10 字 / 文档 20 字）"),
            "UIA read took 12 ms (selection 0 / focus 5 / caret 10 / document 20 chars)"
        );
        assert_eq!(
            t_for(Locale::En, "窗口截图 1280×720（长边上限 1600）耗时 18 ms"),
            "Window capture 1280×720 (max side 1600) took 18 ms"
        );
        assert_eq!(
            t_for(Locale::En, "OCR 引擎「UIA + PP-OCRv6 Tiny（内置）」耗时 25 ms，识别 1 块 / 12 字"),
            "OCR engine \"UIA + PP-OCRv6 Tiny (Built-in)\" took 25 ms (1 block / 12 chars)"
        );
        assert_eq!(
            t_for(Locale::En, "CT-Transformer 中英标点 INT8"),
            "CT-Transformer ZH/EN Punctuation INT8"
        );
        assert_eq!(
            t_for(Locale::En, "Paraformer Online 中英双语 INT8"),
            "Paraformer Online ZH/EN Bilingual INT8"
        );
        assert_eq!(
            t_for(Locale::En, "SenseVoice Small 多语种 INT8"),
            "SenseVoice Small Multilingual INT8"
        );
        assert_eq!(
            t_for(Locale::En, "发现软件 v2.3.0 及 1 个模型更新"),
            "SayIt v2.3.0 and 1 model update available"
        );
        assert_eq!(
            t_for(Locale::En, "Paraformer Online 中英双语 INT8 也有新版本可升级"),
            "Paraformer Online ZH/EN Bilingual INT8 also has an update available"
        );
        assert_eq!(
            t_for(Locale::En, "当前模型仅支持 wav 格式"),
            "Current model only supports wav format"
        );
        assert_eq!(
            t_for(Locale::En, "未生效：快捷键冲突"),
            "Not active: Shortcut Conflict"
        );
        assert_eq!(
            t_for(Locale::En, "读取官方模型列表失败：timeout"),
            "Failed to fetch official model catalog: timeout"
        );
        assert_eq!(
            t_for(Locale::En, "缺少必选占位符 {{text}}"),
            "Missing required placeholder {{text}}"
        );
        assert_eq!(
            t_for(Locale::En, "麦克风正被「音频调校」占用，结束后再试"),
            "Microphone is in use by \"Audio Tuning\". Finish that task and try again."
        );
        assert_eq!(
            t_for(Locale::En, "数据目录不存在或无法访问"),
            "Data directory does not exist or cannot be accessed"
        );
        assert_eq!(
            t_for(Locale::En, "正在执行工具（失败）"),
            "Running tool (Failed)"
        );
        assert_eq!(
            t_for(Locale::ZhHant, "正在执行工具（失败）"),
            "正在執行工具（失敗）"
        );
        assert_eq!(
            t_for(Locale::En, "松开以导入字幕文件"),
            "Release to import subtitle file"
        );
        assert_eq!(
            t_for(Locale::En, "用于模型对比识别"),
            "For model comparison"
        );
        assert_eq!(
            t_for(Locale::En, "后台听写任务异常中止"),
            "Background dictation task aborted unexpectedly"
        );
        // 跨代防双开与首次升级落地提示卡三语回归断言
        assert_eq!(
            t_for(
                Locale::ZhHant,
                "检测到旧版「说吧！」仍在运行，请先从系统托盘退出旧版后再启动新版，以避免数据冲突。"
            ),
            "偵測到舊版「說吧！」仍在執行，請先從系統匣結束舊版後再啟動新版，以避免資料衝突。"
        );
        assert_eq!(
            t_for(
                Locale::En,
                "检测到旧版「说吧！」仍在运行，请先从系统托盘退出旧版后再启动新版，以避免数据冲突。"
            ),
            "An older version of SayIt is still running. Please quit it from the system tray before launching the new version to avoid data conflicts."
        );
        assert_eq!(
            t_for(
                Locale::En,
                "检测到旧版「说吧！」仍在运行，请先从状态栏退出旧版后再启动新版，以避免数据冲突。"
            ),
            "An older version of SayIt is still running. Please quit it from the menu bar before launching the new version to avoid data conflicts."
        );
        assert_eq!(
            t_for(Locale::ZhHant, "已升级至全新原生版「说吧！」"),
            "已升級至全新原生版「說吧！」"
        );
        assert_eq!(
            t_for(Locale::En, "已升级至全新原生版「说吧！」"),
            "Upgraded to the new native SayIt"
        );
        assert_eq!(
            t_for(
                Locale::ZhHant,
                "你的设置、密钥、历史与模型已全部自动迁移保留。全新原生架构带来更低的内存占用与更顺滑的响应体验。"
            ),
            "你的設定、金鑰、歷史與模型已全部自動遷移保留。全新原生架構帶來更低的記憶體佔用與更順滑的回應體驗。"
        );
        assert_eq!(
            t_for(
                Locale::En,
                "你的设置、密钥、历史与模型已全部自动迁移保留。全新原生架构带来更低的内存占用与更顺滑的响应体验。"
            ),
            "Your settings, API keys, history, and models have all been migrated automatically. The new native architecture uses less memory and responds faster."
        );
        assert_eq!(
            t_for(Locale::ZhHant, "应用设置加载失败，已进入只读保护"),
            "應用設定載入失敗，已進入唯讀保護"
        );
        assert_eq!(
            t_for(Locale::En, "应用设置加载失败，已进入只读保护"),
            "Settings failed to load (Read-Only)"
        );
        assert_eq!(
            t_for(Locale::ZhHant, "用于全局快捷键与文字自动上屏"),
            "用於全域快捷鍵與文字自動輸入"
        );
        assert_eq!(
            t_for(Locale::En, "用于全局快捷键与文字自动上屏"),
            "For global shortcuts and auto-typing text"
        );
        assert_eq!(
            t_for(Locale::ZhHant, "用于看屏识词与系统音频字幕"),
            "用於看螢幕識詞與系統音訊字幕"
        );
        assert_eq!(
            t_for(Locale::En, "用于看屏识词与系统音频字幕"),
            "For Screen Context and system audio captions"
        );
        assert_eq!(
            t_for(Locale::ZhHant, "缺少核心权限，暂无法正常使用"),
            "缺少核心權限，暫無法正常使用"
        );
        assert_eq!(
            t_for(Locale::En, "缺少核心权限，暂无法正常使用"),
            "Core permissions required"
        );
        assert_eq!(
            t_for(Locale::ZhHant, "1 项核心权限待授权"),
            "1 項核心權限待授權"
        );
        assert_eq!(
            t_for(Locale::En, "1 项核心权限待授权"),
            "1 core permission needed"
        );
        assert_eq!(
            t_for(Locale::En, "2 项核心权限待授权"),
            "2 core permissions needed"
        );
        assert_eq!(t_for(Locale::ZhHant, "权限已就绪"), "權限已就緒");
        assert_eq!(t_for(Locale::En, "权限已就绪"), "Permissions ready");
        assert_eq!(
            t_for(
                Locale::ZhHant,
                "由于原生版变更了程序签名，macOS 需重新确认以下权限（后续更新不再需要）："
            ),
            "由於原生版變更了程式簽名，macOS 需重新確認以下權限（後續更新不再需要）："
        );
        assert_eq!(
            t_for(
                Locale::En,
                "由于原生版变更了程序签名，macOS 需重新确认以下权限（后续更新不再需要）："
            ),
            "Because the native edition uses a new code signature, macOS needs you to confirm these permissions once (future updates will keep them):"
        );
        assert_eq!(t_for(Locale::ZhHant, "重新授权"), "重新授權");
        assert_eq!(t_for(Locale::En, "重新授权"), "Re-authorize");
        assert_eq!(t_for(Locale::ZhHant, "打开备份目录"), "開啟備份目錄");
        assert_eq!(t_for(Locale::En, "打开备份目录"), "Open Backup Folder");
        assert_eq!(t_for(Locale::ZhHant, "反馈与诊断"), "回饋與診斷");
        assert_eq!(t_for(Locale::En, "反馈与诊断"), "Feedback & Diagnostics");
        assert_eq!(
            t_for(Locale::ZhHant, "无法打开数据目录：权限不足"),
            "無法開啟資料目錄：權限不足"
        );
        assert_eq!(
            t_for(Locale::En, "无法打开数据目录：权限不足"),
            "Failed to open data folder: Permission denied"
        );
        assert_eq!(
            t_for(Locale::En, "第 1 次 · 2.5 秒 · Safari"),
            "#1 · 2.5s · Safari"
        );
        assert_eq!(
            t_for(Locale::En, "提交（按坐标取行，14 ms）"),
            "提交 (Line by coords, 14 ms)"
        );
        assert_eq!(
            t_for(Locale::ZhHant, "提交（按坐标取行，14 ms）"),
            "提交（依座標取行，14 ms）"
        );
        assert_eq!(t_for(Locale::En, "控件 240×32"), "Control 240×32");
        assert_eq!(t_for(Locale::ZhHant, "控件 240×32"), "控制項 240×32");
        assert_eq!(
            t_for(Locale::En, "无法启动指向测试：权限不足"),
            "Failed to start pointer probe: Permission denied"
        );
        assert_eq!(t_for(Locale::En, "按住 快捷键"), "Hold Shortcuts");
        assert_eq!(t_for(Locale::ZhHant, "按住 快捷键"), "按住 快捷鍵");
        assert_eq!(t_for(Locale::En, "按一下 快捷键"), "Press Shortcuts");
        assert_eq!(
            t_for(Locale::En, "指向测试状态锁失败"),
            "Failed to lock pointer probe state"
        );
        assert_eq!(
            t_for(Locale::En, "指向测试正在进行"),
            "Pointer probe is already running"
        );
        assert_eq!(
            t_for(Locale::En, "当前进程未以 .app 应用包运行，缺少有效 Bundle ID"),
            "App is not running from a .app bundle; valid Bundle ID is missing"
        );
        assert_eq!(
            t_for(Locale::En, "tccutil 清理失效 Accessibility 权限记录超时"),
            "tccutil timed out resetting stale Accessibility permission"
        );
        assert_eq!(
            t_for(Locale::En, "新版本 v1.2.3 安装包已校验就绪，点击打开安装包"),
            "v1.2.3 installer verified and ready. Click to open installer."
        );
        assert_eq!(
            t_for(Locale::En, "打开安装包失败（退出码 1）"),
            "Failed to open installer (exit code 1)"
        );
        assert_eq!(
            t_for(
                Locale::En,
                "确认卸载“Paraformer”吗？卸载后会立即释放统一内存并删除本地模型文件，下次使用需重新下载。"
            ),
            "Uninstall \"Paraformer\"? This frees unified memory and deletes local files; re-download is required for future use."
        );
        assert_eq!(
            t_for(
                Locale::En,
                "要立即释放“Paraformer”占用的统一内存吗？模型文件会保留，下次使用时重新加载。正在使用的识别模型会在任务结束后释放。"
            ),
            "Release unified memory used by \"Paraformer\" now? Model files remain on disk and reload on next use. Active ASR models release after the task ends."
        );
        assert_eq!(
            t_for(Locale::En, "这台电脑的统一内存不够，建议至少 16 GB 统一内存"),
            "Insufficient Unified Memory on this device; at least 16 GB Unified Memory recommended"
        );
        // 未知用户内容原样保留
        assert_eq!(
            t_for(Locale::En, "明天下午三点在会议室讨论"),
            "明天下午三点在会议室讨论"
        );
        assert_eq!(t_for(Locale::En, "版本 很有意思"), "版本 很有意思");
    }
}
