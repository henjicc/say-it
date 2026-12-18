use super::*;
use application::ImeSettings;
use picker::{Picker, dropdown};

pub const TAB: usize = 7;
pub const ICON: &str = "M2 5h20v14H2zM6 9h1m2 0h1m2 0h1m2 0h1m-9 5h10";
const MSIME_REPO: &str = "https://github.com/metasequoiaime/msime";

pub(crate) struct PinyinScheme {
    pub(crate) value: &'static str,
    pub(crate) label: &'static str,
    pub(crate) shuangpin: Option<&'static str>,
}

pub(crate) const PINYIN_SCHEMES: [PinyinScheme; 8] = [
    PinyinScheme {
        value: "full",
        label: "全拼",
        shuangpin: None,
    },
    PinyinScheme {
        value: "double_pinyin_flypy",
        label: "小鹤双拼",
        shuangpin: Some("double_pinyin_flypy"),
    },
    PinyinScheme {
        value: "double_pinyin",
        label: "自然码双拼",
        shuangpin: Some("double_pinyin"),
    },
    PinyinScheme {
        value: "double_pinyin_mspy",
        label: "微软双拼",
        shuangpin: Some("double_pinyin_mspy"),
    },
    PinyinScheme {
        value: "double_pinyin_sogou",
        label: "搜狗双拼",
        shuangpin: Some("double_pinyin_sogou"),
    },
    PinyinScheme {
        value: "double_pinyin_abc",
        label: "智能 ABC 双拼",
        shuangpin: Some("double_pinyin_abc"),
    },
    PinyinScheme {
        value: "double_pinyin_ziguang",
        label: "紫光双拼",
        shuangpin: Some("double_pinyin_ziguang"),
    },
    PinyinScheme {
        value: "double_pinyin_jiajia",
        label: "拼音加加双拼",
        shuangpin: Some("double_pinyin_jiajia"),
    },
];

pub(crate) const RANKING_MODES: [(&str, &str); 4] = [
    ("basic", "基础排序"),
    ("msime", "水杉神经重排"),
    ("sayit", "说吧 AI 语义重排"),
    ("hybrid", "混合增强"),
];

pub(crate) const PAGE_SIZES: [u8; 7] = [3, 4, 5, 6, 7, 8, 9];

pub(crate) fn scheme_label(ime: &ImeSettings) -> &'static str {
    let key = ime.scheme_key();
    PINYIN_SCHEMES
        .iter()
        .find(|o| o.value == key)
        .map_or("全拼", |o| o.label)
}

pub(crate) fn ranking_label(ime: &ImeSettings) -> &'static str {
    RANKING_MODES
        .iter()
        .find(|(v, _)| *v == ime.ranking_mode)
        .map_or("水杉神经重排", |(_, l)| *l)
}

/// 仅以只读 `KEY_READ` 探测宿主机 Windows TSF 注册状态，绝不写入注册表、不启动 IPC、不触碰正式版文件。
pub(crate) fn probe_host_tsf_registered() -> bool {
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    const CLSID: &str = "{7C4A91E2-8D35-4F0B-9A6E-2E5B1C8D4A10}";
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let clsid_key = format!(r"SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32");
    let tip_key = format!(r"SOFTWARE\Microsoft\CTF\TIP\{CLSID}");
    hklm.open_subkey_with_flags(&clsid_key, KEY_READ).is_ok()
        && hklm.open_subkey_with_flags(&tip_key, KEY_READ).is_ok()
}

pub(crate) fn beta_pill() -> View {
    let t = theme();
    view()
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(t.line))
        .bg(rgb(t.surface))
        .px(px(6.))
        .py(px(1.))
        .child(line("Beta", 10.5, t.muted).font_weight(FontWeight::MEDIUM))
}

fn status_pill(enabled: bool) -> View {
    let t = theme();
    let (label, bg_color, border_color, fg_color) = if enabled {
        let tint = blend(t.bg, t.success, 14);
        let fg = if dark() { t.success } else { 0x047857 };
        ("已启用", tint, tint, fg)
    } else {
        ("未启用", t.surface, t.line, t.muted)
    };
    view()
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(border_color))
        .bg(rgb(bg_color))
        .px(px(8.))
        .py(px(2.))
        .child(line(label, 11.5, fg_color).font_weight(FontWeight::MEDIUM))
}

fn ranking_status_note(ime: &ImeSettings, preview: bool) -> Option<String> {
    let neural = matches!(ime.ranking_mode.as_str(), "msime" | "hybrid");
    let semantic = matches!(ime.ranking_mode.as_str(), "sayit" | "hybrid");
    let mut parts = Vec::new();
    if neural {
        if preview {
            parts.push("水杉第二代 ONNX（128×4）已就绪，使用本机 CPU。");
        } else {
            parts.push("水杉神经重排由正式版 TSF 输入法运行时在本地 CPU 加载，测试版仅保存排序偏好。");
        }
    }
    if semantic {
        parts.push("说吧 AI 自动重排需要已加载的本地 GPU 模型。");
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

pub fn panel(s: Studio) -> View {
    let t = theme();
    let host_registered = stored(if s.preview {
        false
    } else {
        probe_host_tsf_registered()
    });

    view()
        .gap(px(20.))
        .child(
            view()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .pt(px(4.))
                        .pb(px(6.))
                        .child(group("说吧输入法（可选 · Beta）").pt(px(0.)).pb(px(0.)))
                        .child(dynamic(move || status_pill(s.prefs.with(|p| p.ime.enabled)))),
                )
                .child(
                    row(
                        "启用说吧输入法",
                        switch(
                            "启用说吧输入法",
                            move || s.prefs.with(|p| p.ime.enabled),
                            move || {
                                let next = !s.prefs.with_untracked(|p| p.ime.enabled);
                                s.prefs.update(|p| p.ime.enabled = next);
                                if next {
                                    s.message.set(
                                        "已开启测试版输入法偏好；为避免影响正式版，原生测试版不修改 Windows 系统 TSF 输入法注册"
                                            .into(),
                                    );
                                }
                            },
                        ),
                    )
                    .tooltip(line(
                        "默认关闭的可选功能。开启后将下载拼音词库并请求一次 Windows 管理员授权，无需重启即可在语言栏切换；关闭后自动移除语言栏条目。",
                        12.,
                        t.fg,
                    )),
                )
                .child(dynamic(move || {
                    let enabled = s.prefs.with(|p| p.ime.enabled);
                    let registered = host_registered.get();
                    let note: Option<&'static str> = if enabled {
                        if s.preview {
                            Some("水杉引擎已就绪，按 Win + 空格切换到「说吧输入法」")
                        } else if registered {
                            Some("检测到本机已注册说吧系统输入法；原生测试版保持隔离，仅保存测试版独立偏好，不会改动系统输入法注册或正式版词库。")
                        } else {
                            Some("原生测试版不执行 Windows 系统 TSF 输入法注册（需正式版管理员授权安装），以下偏好将保存在测试版独立配置中。")
                        }
                    } else if registered && !s.preview {
                        Some("检测到本机正式版已注册说吧系统输入法；原生测试版保持完全隔离，不会读写正式版状态。")
                    } else {
                        None
                    };
                    match note {
                        Some(msg) => text(msg)
                            .font_family(FONT)
                            .text_size(px(12.))
                            .line_height(nsh_core::LineHeight::Multiple(1.5))
                            .text_color(rgb(t.subtle))
                            .pt(px(2.))
                            .into_element(),
                        None => view().into_element(),
                    }
                })),
        )
        .child(when(
            move || s.prefs.with(|p| p.ime.enabled),
            move || {
                slide(
                    view()
                        .gap(px(20.))
                        .child(
                            view()
                                .child(group("输入方案").pt(px(0.)))
                                .child(dropdown(s, Picker::ImeScheme).tooltip(line(
                                    "支持全拼与主流双拼布局，切换后实时生效。",
                                    12.,
                                    t.fg,
                                )))
                                .child(
                                    toggle(
                                        "选词学习",
                                        move || s.prefs.with(|p| p.ime.learning_enabled),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.learning_enabled = !p.ime.learning_enabled
                                            })
                                        },
                                    )
                                    .tooltip(line(
                                        "水杉在本机学习组词习惯。同一拼音下重复选中一个词后，它会逐步靠前。关闭后保留已有记录。",
                                        12.,
                                        t.fg,
                                    )),
                                )
                                .child(
                                    toggle(
                                        "拼音自动纠错",
                                        move || s.prefs.with(|p| p.ime.autocorrect_enabled),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.autocorrect_enabled =
                                                    !p.ime.autocorrect_enabled
                                            })
                                        },
                                    )
                                    .tooltip(line(
                                        "输入时为相邻键误触、字母颠倒、多打或漏打提供纠错候选。",
                                        12.,
                                        t.fg,
                                    )),
                                )
                                .child(
                                    toggle(
                                        "模糊音",
                                        move || s.prefs.with(|p| p.ime.fuzzy_pinyin),
                                        move || {
                                            s.prefs
                                                .update(|p| p.ime.fuzzy_pinyin = !p.ime.fuzzy_pinyin)
                                        },
                                    )
                                    .tooltip(line(
                                        "开启后对前后鼻音（ang/an、eng/en、ing/in、ian/iang、uan/uang）进行容错匹配；不混同平翘舌与 l/n，避免高频误词。",
                                        12.,
                                        t.fg,
                                    )),
                                )
                                .child(
                                    toggle(
                                        "Shift 切换中英文",
                                        move || s.prefs.with(|p| p.ime.shift_toggle_en),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.shift_toggle_en = !p.ime.shift_toggle_en
                                            })
                                        },
                                    )
                                    .tooltip(line(
                                        "轻按 Shift 键在中文与英文直通模式间快速切换。",
                                        12.,
                                        t.fg,
                                    )),
                                )
                                .child(dropdown(s, Picker::ImePageSize).tooltip(line(
                                    "单页候选条展示的词条个数（3 至 9 个）。",
                                    12.,
                                    t.fg,
                                ))),
                        )
                        .child(
                            view()
                                .child(group("屏幕与 AI 增强").pt(px(0.)))
                                .child(
                                    toggle(
                                        "屏幕动态热词",
                                        move || s.prefs.with(|p| p.ime.screen_hotwords_enabled),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.screen_hotwords_enabled =
                                                    !p.ime.screen_hotwords_enabled
                                            })
                                        },
                                    )
                                    .tooltip(line(
                                        "窗口切换时提取当前屏幕中的专有名词、人名与代码标识符，零延迟展示在候选栏第 2~3 位；密码框与隐私黑名单应用内自动静默。",
                                        12.,
                                        t.fg,
                                    )),
                                )
                                .child(
                                    view()
                                        .child(dropdown(s, Picker::ImeRanking).tooltip(line(
                                            "基础排序使用水杉词库和选词习惯。水杉神经重排结合上文逐键排序。说吧 AI 在停顿时结合上文和屏幕内容重排。混合增强先用水杉，仅在有上下文的长句停顿时追加 AI 判断。",
                                            12.,
                                            t.fg,
                                        )))
                                        .child(dynamic(move || {
                                            let note = s.prefs.with(|p| {
                                                ranking_status_note(&p.ime, s.preview)
                                            });
                                            match note {
                                                Some(msg) => text(msg)
                                                    .font_family(FONT)
                                                    .text_size(px(12.))
                                                    .line_height(nsh_core::LineHeight::Multiple(1.5))
                                                    .text_color(rgb(t.subtle))
                                                    .pb(px(4.))
                                                    .into_element(),
                                                None => view().into_element(),
                                            }
                                        })),
                                )
                                .child(
                                    toggle(
                                        "错拼整句纠错（Ctrl + Enter）",
                                        move || s.prefs.with(|p| p.ime.ai_correction_enabled),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.ai_correction_enabled =
                                                    !p.ime.ai_correction_enabled
                                            })
                                        },
                                    )
                                    .tooltip(line(
                                        "处于拼音组合状态时按 Ctrl + Enter，针对漏字母、错序或同音专词生成整句纠错建议；非输入拼音时不拦截软件原有快捷键。",
                                        12.,
                                        t.fg,
                                    )),
                                ),
                        )
                        .child(
                            view()
                                .child(group("状态与维护").pt(px(0.)))
                                .child(
                                    row(
                                        "重新部署与修复注册",
                                        action("重新部署", move || {
                                            s.message.set(
                                                "原生测试版已与系统输入法隔离，不修改 Windows TSF 注册与正式版词库；如需重新部署请使用正式版。"
                                                    .into(),
                                            );
                                        })
                                        .gap(px(5.))
                                        .px(px(8.))
                                        .child(glyph(
                                            "M21 12a9 9 0 1 1-2.64-6.36M21 3v6h-6",
                                            t.muted,
                                            13.,
                                        ))
                                        .child(line("重新部署", 12.5, t.fg)),
                                    )
                                    .tooltip(line(
                                        "重新校验系统输入法注册与词库文件；系统更新或词库异常时可使用。",
                                        12.,
                                        t.fg,
                                    )),
                                )
                                .child(
                                    text("Beta 阶段提示：部分强内核反作弊游戏可能拦截第三方未签名输入法模块，游玩时切换回系统默认输入法即可；若说吧主程序退出，输入法会自动静默直通英文。")
                                        .font_family(FONT)
                                        .text_size(px(12.))
                                        .line_height(nsh_core::LineHeight::Multiple(1.5))
                                        .text_color(rgb(t.subtle))
                                        .pt(px(2.)),
                                ),
                        ),
                    -6.,
                    true,
                    180.,
                )
            },
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .pt(px(4.))
                .child(line("拼音引擎基于开源项目", 12., t.muted))
                .child(
                    action("水杉输入法", move || {
                        spawn(async move {
                            if !nsh_core::element::open_url(MSIME_REPO).await {
                                s.message.set("无法打开水杉输入法项目页".into());
                            }
                        });
                    })
                    .px(px(2.))
                    .h(px(20.))
                    .child(line("水杉输入法", 12., t.accent)),
                ),
        )
}
