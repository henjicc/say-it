use super::*;
use Page::{Dictation, Models, Settings, Transcript};
use nsh_core::overlay::{Align, Placement};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hit {
    page: Page,
    tab: usize,
    label: &'static str,
    section: &'static str,
    target: &'static str,
    words: &'static str,
}
const fn hit(
    page: Page,
    tab: usize,
    label: &'static str,
    section: &'static str,
    target: &'static str,
    words: &'static str,
) -> Hit {
    Hit {
        page,
        tab,
        label,
        section,
        target,
        words,
    }
}

#[cfg(target_os = "macos")]
const USAGE_WORDS: &str = "识别模型 智能模型 大模型 llm 翻译模型 字幕 转写 助手 语音输入 默认模型 Apple Speech 系统本地识别 usage model asr translation transcription";
#[cfg(not(target_os = "macos"))]
const USAGE_WORDS: &str = "识别模型 智能模型 大模型 llm 翻译模型 字幕 转写 助手 语音输入 默认模型 usage model asr translation transcription";

#[cfg(target_os = "macos")]
const SILENT_START_WORDS: &str = "直接驻留托盘 菜单栏 状态栏 隐藏主窗口 后台 silent tray menu bar status bar";
#[cfg(not(target_os = "macos"))]
const SILENT_START_WORDS: &str = "直接驻留托盘 隐藏主窗口 后台 silent tray";

#[cfg(target_os = "macos")]
const ENV_STATUS_WORDS: &str = "麦克风 权限 辅助功能 屏幕录制 输入监控 TCC 检查 运行环境 setup status environment accessibility screen recording input monitoring";
#[cfg(not(target_os = "macos"))]
const ENV_STATUS_WORDS: &str = "麦克风 权限 检查 运行环境 setup status environment";

const ITEMS: &[Hit] = &[
    hit(
        Page::Captions,
        3,
        "翻译字幕",
        "实时字幕",
        "翻译字幕",
        "字幕翻译 语种与显示 源语言 目标语言 双语顺序 仅译文 translation",
    ),
    hit(
        Page::Assistant,
        2,
        "深度思考",
        "智能助手",
        "深度思考",
        "提问 思考档位 reasoning",
    ),
    hit(
        Page::Assistant,
        2,
        "自动折叠为桌面挂起气泡",
        "智能助手",
        "自动折叠为桌面挂起气泡",
        "提问 失焦 回答窗",
    ),
    hit(
        Page::Assistant,
        2,
        "默认联网与读网页",
        "智能助手",
        "默认联网与读网页",
        "联网 检索 搜索 读网页 web search",
    ),
    hit(
        Page::Assistant,
        2,
        "提问时允许看屏截图",
        "智能助手",
        "提问时允许看屏截图",
        "看屏 视觉 截图 screen vision",
    ),
    hit(
        Dictation,
        0,
        "自动识别意图",
        "基础",
        "自动识别意图",
        "选区改写 翻译 查词 智能助手 触发范围 允许自动触发 忽略软件名单 intent",
    ),
    hit(
        Dictation,
        1,
        "软件上下文",
        "智能处理",
        "软件上下文",
        "看屏识词 屏幕内容脱敏 隐私脱敏 context",
    ),
    hit(
        Dictation,
        1,
        "润色模板",
        "智能处理",
        "润色模板",
        "场景感知润色 通用润色 精简表达 正式表达 管理模板 prompt",
    ),
    hit(
        Dictation,
        1,
        "整理程度",
        "智能处理",
        "开发",
        "场景 软件名单 开发 聊天 通用 轻 中 高 polish level scene",
    ),
    hit(
        Dictation,
        1,
        "处理时机",
        "智能处理",
        "处理时机",
        "润色模型 智能润色 每次语音输入 达到指定长度 最少文本长度 门槛 polish timing",
    ),
    #[cfg(windows)]
    hit(
        Dictation,
        crate::ime_panel::TAB,
        "说吧输入法",
        "输入法",
        "输入法",
        "输入法 TSF 拼音 双拼 小鹤 自然码 模糊音 候选排序 水杉 屏幕热词 错拼纠错 ime beta",
    ),
    hit(
        Transcript,
        2,
        "语种提示",
        "识别",
        "语种提示",
        "录音 转写 会议 中文 英文 日语 自动 language hints transcription",
    ),
    hit(
        Transcript,
        2,
        "说话人分离",
        "说话人",
        "说话人分离",
        "多说话人 区分说话人 说话人数 会议 访谈 diarization speaker count",
    ),
    hit(
        Transcript,
        2,
        "说话人数",
        "说话人",
        "说话人数",
        "说话人分离 预期说话人数 会议 人数 diarization speaker count",
    ),
    hit(
        Models,
        0,
        "用途",
        "各功能使用的模型",
        "语音输入",
        USAGE_WORDS,
    ),
    hit(
        Models,
        1,
        "本地模型",
        "模型目录",
        "本地模型",
        "离线 模型包 识别 local models offline pack Paraformer SenseVoice Fun-ASR FunASR Nano 标点 Polish",
    ),
    hit(
        Models,
        2,
        "大模型服务",
        "添加大模型服务",
        "大模型服务",
        "供应商 api key 密钥 openai provider",
    ),
    hit(
        Models,
        3,
        "识别模型对比",
        "模型对比",
        "模型对比",
        "录音 音频文件 识别效果 compare comparison",
    ),
    hit(
        Models,
        crate::plugins::TAB,
        "插件",
        "安装 .sayit 包",
        "插件",
        "插件 安装 卸载 官方 重新扫描 plugin sayit",
    ),
    hit(
        Dictation,
        0,
        "麦克风",
        "基础",
        "麦克风",
        "输入设备 录音设备 音频输入 microphone input device audio recording",
    ),
    hit(
        Dictation,
        0,
        "识别时静音电脑",
        "基础",
        "识别时静音电脑",
        "静音 系统音频 音乐 串音 录音 mute system audio",
    ),
    hit(
        Dictation,
        0,
        "数字规范化（ITN）",
        "基础",
        "数字规范化（ITN）",
        "中文数字 阿拉伯数字 小数 百分比 sensevoice number formatting",
    ),
    hit(
        Dictation,
        0,
        "输入方式",
        "输出",
        "输入方式",
        "粘贴 剪贴板 逐字输入 paste type",
    ),
    hit(
        Dictation,
        4,
        "快捷短语",
        "快捷短语",
        "快捷短语",
        "常用语 模板 缩写 地址 quick snippets phrase template",
    ),
    hit(
        Dictation,
        5,
        "听写方案",
        "听写方案",
        "听写方案",
        "场景 预设 dictation profiles presets",
    ),
    hit(
        Page::Lexicon,
        0,
        "云端词表",
        "个人词库",
        "云端词表",
        "热词 权重 阿里云百炼 同步 拉取 清除 hotwords vocabulary sync bailian",
    ),
    hit(
        Page::Lexicon,
        2,
        "上下文",
        "个人词库",
        "模板",
        "全局上下文 背景 模板 预览 hotwords context background",
    ),
    hit(
        Settings,
        1,
        "输入设备",
        "麦克风",
        "输入设备",
        "麦克风 输入音频 audio input",
    ),
    hit(
        Settings,
        1,
        "输入电平",
        "麦克风",
        "输入电平",
        "收音 声音 音量 microphone level",
    ),
    hit(
        Settings,
        1,
        "麦克风保活",
        "麦克风",
        "麦克风保活",
        "常开 预录 keep alive",
    ),
    hit(
        Settings,
        1,
        "启用音频提示",
        "提示音",
        "启用音频提示",
        "提示音 开始 结束 cue sound",
    ),
    hit(
        Settings,
        1,
        "提示音",
        "提示音",
        "提示音",
        "音色 试听 更换 自定义文件 cue sound",
    ),
    hit(
        Settings,
        1,
        "保持音频输出",
        "提示音",
        "保持音频输出",
        "保持时长 待机 hold duration",
    ),
    hit(
        Settings,
        1,
        "目标响度",
        "响度归一化",
        "目标响度",
        "麦克风 电平 音量 LUFS loudness",
    ),
    hit(
        Settings,
        1,
        "最大提升",
        "响度归一化",
        "最大提升",
        "增益 gain",
    ),
    hit(
        Settings,
        1,
        "峰值上限",
        "响度归一化",
        "峰值上限",
        "限幅 削波 peak",
    ),
    hit(
        Settings,
        1,
        "低频增益",
        "均衡器（高低频）",
        "低频增益",
        "EQ bass",
    ),
    hit(
        Settings,
        1,
        "高频增益",
        "均衡器（高低频）",
        "高频增益",
        "EQ treble",
    ),
    hit(
        Settings,
        1,
        "录音试听与波形",
        "录音试听与波形",
        "试听",
        "调校 播放 处理后 lab",
    ),
    hit(
        Settings,
        0,
        "开机自启",
        "启动设置",
        "开机自启",
        "开机自动启动 登录系统 自动启动 开机启动 launch at startup autostart boot login",
    ),
    hit(
        Settings,
        0,
        "静默启动",
        "启动设置",
        "静默启动",
        SILENT_START_WORDS,
    ),
    hit(
        Settings,
        0,
        "界面模式",
        "外观",
        "界面模式",
        "简易模式 专业模式 布局 layout mode",
    ),
    hit(
        Settings,
        0,
        "整体色调",
        "外观",
        "整体色调",
        "跟随系统 深色 浅色 明暗 主题 颜色 theme tone light dark system appearance",
    ),
    hit(
        Settings,
        0,
        "强调色",
        "外观",
        "强调色",
        "主题色 按钮 选中项 焦点 滑块 颜色 accent color primary highlight",
    ),
    hit(
        Settings,
        0,
        "环境状态",
        "使用引导",
        "使用引导",
        ENV_STATUS_WORDS,
    ),
    hit(
        Settings,
        2,
        "诊断摘要",
        "诊断日志",
        "诊断摘要",
        "诊断 摘要 复制 issue 脱敏 正文日志 详细元数据 日志目录 清空 diagnostic summary copy",
    ),
    hit(
        Settings,
        2,
        "导出诊断包",
        "诊断日志",
        "导出诊断包",
        "日志 导出 正文日志 详细元数据 日志目录 清空 diagnostic logs export",
    ),
    hit(
        Settings,
        0,
        "背景色",
        "外观",
        "背景色",
        "背景基色 自定义 柔和背景 颜色 background color",
    ),
    hit(
        Settings,
        4,
        "本地历史",
        "本地历史",
        "保存历史",
        "保存历史 个性化纠错 学习记忆 清理数据 记录 history learning memory",
    ),
    hit(
        Settings,
        3,
        "全部快捷键",
        "总览",
        "快捷键",
        "按键 热键 绑定 单击 长按 全局听写 shortcuts hotkeys key bindings",
    ),
    hit(
        Page::Captions,
        4,
        "词语过滤",
        "过滤设置",
        "启用词语过滤",
        "实时字幕 过滤 敏感词 遮挡 星号 自定义替换词 流式防闪烁 导入 导出 subtitle filter mask holdback",
    ),
    hit(
        Settings,
        0,
        "数据目录",
        "存储位置",
        "存储位置",
        "数据目录 迁移 路径 SayItData SayItBetaData 更改位置 恢复默认 data root migration",
    ),
    hit(
        Settings,
        0,
        "界面语言",
        "外观",
        "界面语言",
        "语言 简体中文 繁体中文 English locale language",
    ),
    hit(
        Settings,
        0,
        "系统毛玻璃",
        "外观",
        "全局系统毛玻璃",
        "毛玻璃 悬浮窗 底色强度 边框强度 材质 glass blur tint border",
    ),
    hit(
        Models,
        4,
        "阿里云百炼",
        "模型与服务",
        "阿里云百炼",
        "阿里云 百炼 DashScope bailian API Key 识别 翻译 大模型 同传",
    ),
    hit(
        Settings,
        4,
        "外部 AI 连接（MCP）",
        "外部 AI 连接（MCP）",
        "启用本地 MCP 服务",
        "MCP Claude Cursor Antigravity stdio 配置 JSON 提示词 个性设定",
    ),
    hit(
        Settings,
        0,
        "软件更新",
        "软件更新",
        "当前版本",
        "更新 版本 通道 正式版 测试版 自动检查 update channel beta release",
    ),
    hit(
        Settings,
        1,
        "静音断流",
        "静音断流",
        "语音输入",
        "静音时间 静音阈值 实时电平 语音输入 实时字幕 断流 silence disconnect threshold",
    ),
    hit(
        Settings,
        2,
        "重置数据",
        "重置数据",
        "重置全部数据",
        "清空 重置 恢复初始 reset data",
    ),
];
fn matches(query: &str) -> Vec<Hit> {
    let needle = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if needle.is_empty() {
        return vec![];
    }
    let mut rows = ITEMS
        .iter()
        .copied()
        .filter(|item| {
            let all = format!(
                "{} {} {} {} {} {} {} {} {}",
                item.label,
                crate::i18n::t(item.label),
                item.section,
                crate::i18n::t(item.section),
                item.page.name(),
                crate::i18n::t(item.page.name()),
                panels::title(item.page, item.tab, true),
                crate::i18n::t(panels::title(item.page, item.tab, true)),
                item.words
            )
            .to_lowercase();
            needle.split_whitespace().all(|term| all.contains(term))
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|item| {
        let label = item.label.to_lowercase();
        let translated = crate::i18n::t(item.label).to_lowercase();
        if label == needle || translated == needle {
            0
        } else if label.starts_with(&needle) || translated.starts_with(&needle) {
            1
        } else if label.contains(&needle) || translated.contains(&needle) {
            2
        } else {
            3
        }
    });
    rows
}

fn effective_tab(item: Hit, pro: bool) -> usize {
    if !pro && item.page == Settings {
        match item.label {
            "界面模式" | "整体色调" | "强调色" | "背景色" | "系统毛玻璃" => {
                panels::SIMPLE_SETTINGS_APPEARANCE
            }
            "软件更新" => panels::SIMPLE_SETTINGS_UPDATE,
            "环境状态" | "诊断摘要" | "导出诊断包" | "重置数据" => {
                panels::SIMPLE_SETTINGS_ABOUT
            }
            _ if item.tab == 1 => panels::SIMPLE_SETTINGS_SOUND,
            _ => panels::SIMPLE_SETTINGS_GENERAL,
        }
    } else {
        item.tab
    }
}

#[derive(Clone, Copy)]
pub struct Target {
    hit: Signal<Option<Hit>>,
    pub scroll: ElementRef,
    pub offset: Signal<f32>,
}
impl Target {
    pub fn new(hit: Signal<Option<Hit>>) -> Self {
        Self {
            hit,
            scroll: element_ref(),
            offset: signal(0.),
        }
    }
    fn select(self, s: Studio, item: Hit) {
        if !s.try_go(item.page) {
            return;
        }
        if item.page == Models {
            s.active_custom_provider.set(None);
        }
        let pro = s.layout.get_untracked() == Layout::Pro;
        s.tab.set(effective_tab(item, pro));
        self.hit.set(Some(item));
    }
    pub fn section(self, page: Page, tab: usize, pro: bool) {
        nsh_core::element::provide_context(Section {
            target: self,
            page,
            tab,
            pro,
        });
    }
}
#[derive(Clone, Copy)]
struct Section {
    target: Target,
    page: Page,
    tab: usize,
    pro: bool,
}

pub fn mark(v: View, label: &str) -> View {
    let Some(Section {
        target,
        page,
        tab,
        pro,
    }) = nsh_core::element::use_context::<Section>()
    else {
        return v;
    };
    let Some(item) = ITEMS
        .iter()
        .find(|it| it.page == page && effective_tab(**it, pro) == tab && it.target == label)
        .copied()
    else {
        return v;
    };
    let anchor = element_ref();
    let active = computed(move || target.hit.get() == Some(item));
    effect(move || {
        if !active.get() {
            return;
        }
        spawn(async move {
            timer(std::time::Duration::from_millis(32)).await;
            if let (Some(row), Some(panel)) =
                (anchor.measure().await, target.scroll.measure().await)
                && active.try_get() == Some(true)
                && let Some(off) = target.offset.try_get()
            {
                let y = off + row.page.y.0
                    - panel.page.y.0
                    - (panel.frame.size.height.0 - row.frame.size.height.0) / 2.;
                target
                    .scroll
                    .scroll_to(point(px(0.), px(y.max(0.))), !reduce_motion());
                anchor.focus();
            }
            timer(std::time::Duration::from_millis(1400)).await;
            if active.try_get() == Some(true) {
                target.hit.try_set(None);
            }
        });
    });
    let t = theme();
    v.element_ref(&anchor)
        .focusable(move || active.get())
        .outline(px(2.))
        .outline_offset(px(1.))
        .outline_color(move || -> AdaptiveColor {
            if active.get() {
                rgb(t.accent).into()
            } else {
                rgba(0).into()
            }
        })
}

const HEIGHT: f32 = 58.;
pub fn field(s: Studio, target: Target) -> View {
    let t = theme();
    let anchor = element_ref();
    let input = element_ref();
    let list = element_ref();
    let query = signal(String::new());
    let open = signal(false);
    let index = signal(0usize);
    let shown = signal(false);
    let results = signal(Vec::<Hit>::new());
    let anchor_w = signal(220.0_f32);
    let current = computed(move || matches(&query.get()));
    let height = computed(move || {
        results.with(|v| {
            (v.len().max(1) as f32 * HEIGHT + 14.).min((window().height.0 * 0.52).min(420.))
        })
    });
    let choose = move |hit: Hit| {
        open.set(false);
        query.set(crate::i18n::t(hit.label).into_owned());
        index.set(0);
        target.select(s, hit);
    };
    effect(move || {
        if open.get() && !query.with(|v| v.trim().is_empty()) {
            results.set(current.get());
            shown.set(true)
        } else if shown.get_untracked() {
            spawn(async move {
                timer(std::time::Duration::from_millis(duration(125.) as u64)).await;
                if open.try_get() == Some(false) {
                    shown.try_set(false);
                }
            });
        }
    });
    let close = move || open.set(false);
    effect(move || {
        if outgoing()
            || s.layout.get() != Layout::Pro
            || s.page.get() != Settings
            || s.modal.get().is_some()
            || s.system_alert_open.get()
            || s.shortcut_conflict.get().is_some()
            || s.recording_key.get().is_some()
        {
            return;
        }
        on_key("mod+f", move |_| {
            input.focus();
            if !query.with_untracked(|q| q.trim().is_empty()) {
                open.set(true);
            }
        });
    });
    #[cfg(windows)]
    if s.preview && std::env::args_os().nth(11).is_some_and(|v| v == "search") {
        query.set("模型".into());
        open.set(true);
    }
    view()
        .relative()
        .justify_center()
        .mb(px(12.))
        .element_ref(&anchor)
        .on_layout(move |b: &Bounds<Points>| {
            if b.size.width.0 > 0. {
                anchor_w.set(b.size.width.0);
            }
        })
        .child(
            editor(
                "搜索设置",
                "搜索设置项，例如“开机自启”“提示音”“强调色”",
                32.,
                move || query.get(),
                move |v| {
                    query.set(v.to_owned());
                    index.set(0);
                    open.set(!v.trim().is_empty());
                },
            )
            .element_ref(&input)
            .role(AccessibilityRole::Combobox)
            .accessibility_state(move || AccessibilityState {
                expanded: Some(open.get() && !query.with(|q| q.trim().is_empty())),
                has_popup: true,
                ..Default::default()
            })
            .pl(px(30.))
            .pr(px(40.))
            .text_size(px(13.))
            .on_focus(move || open.set(!query.with_untracked(|q| q.trim().is_empty())))
            .on_key_down(move |e: &KeyEvent| {
                let len = current.with_untracked(Vec::len);
                match e.key.as_ref() {
                    "Escape" => close(),
                    "ArrowDown" | "ArrowUp" if len > 0 => {
                        open.set(true);
                        let step = if e.key.as_ref() == "ArrowDown" {
                            1
                        } else {
                            len - 1
                        };
                        let next = (index.get_untracked() + step) % len;
                        index.set(next);
                        list.scroll_to(
                            point(
                                px(0.),
                                px(((next as f32 + 0.5) * HEIGHT - height.get_untracked() / 2.)
                                    .max(0.)),
                            ),
                            false,
                        );
                    }
                    _ => {}
                }
            })
            .on_submit(move |_: &str| {
                if let Some(hit) =
                    current.with_untracked(|rows| rows.get(index.get_untracked()).copied())
                {
                    choose(hit)
                }
            }),
        )
        .child(
            view()
                .absolute()
                .left(px(10.))
                .pointer_events(PointerEvents::None)
                .child(glyph(
                    "M17 17l5 5M18 10a8 8 0 1 0-16 0 8 8 0 1 0 16 0",
                    t.faint,
                    14.,
                )),
        )
        .child(when(
            move || !query.with(String::is_empty),
            move || {
                tool("清空搜索", CLOSE, move || {
                    close();
                    query.set(String::new());
                    index.set(0);
                    input.focus()
                })
                .absolute()
                .right(px(8.))
            },
        ))
        .child(dynamic(move || {
            if !shown.get() || outgoing() {
                return view().into_element();
            }
            let phase = animated_value(if s.preview { 1. } else { 0. });
            effect(move || {
                let visible = open.get();
                let _ = phase.timing(
                    if visible { 1. } else { 0. },
                    duration(if visible { 150. } else { 125. }),
                    Easing::Bezier(0.22, 1., 0.36, 1.),
                );
            });
            let body = view()
                .flex_1()
                .border_1()
                .border_color(rgb(t.edge))
                .bg(t.overlay_bg())
                .when(t.glass, |v| v.backdrop_blur(px(12.)))
                .shadow(menu_shadow())
                .rounded(px(8.))
                .p(px(6.))
                .role(AccessibilityRole::Listbox)
                .label(crate::i18n::t("搜索结果").into_owned())
                .bind_opacity(&phase)
                .bind_scale(&phase.mul(0.02).add(0.98))
                .bind_translate_y(&phase.mul(4.).add(-4.))
                .child(scroll().flex_1().element_ref(&list).child(dynamic(move || {
                    let hits = results.get();
                    if hits.is_empty() {
                        return view()
                            .p(px(12.))
                            .child(line("没有匹配的设置项", 13., t.subtle));
                    }
                    view().children(hits.into_iter().enumerate().map(move |(i, h)| {
                        let group = match h.page {
                            Settings => panels::title(h.page, h.tab, true),
                            Models => "模型与服务",
                            _ => h.page.name(),
                        };
                        action(h.label, move || choose(h))
                            .role(AccessibilityRole::Option)
                            .accessibility_state(move || AccessibilityState {
                                selected: index.get() == i,
                                ..Default::default()
                            })
                            .h(px(HEIGHT))
                            .gap(px(6.))
                            .px(px(10.))
                            .on_mouse_enter(move |_: &MouseEvent| index.set(i))
                            .child(dynamic(move || {
                                let active = index.get() == i;
                                let fg = if active { on_accent() } else { t.muted };
                                let sub = if active { on_accent() } else { t.subtle };
                                view()
                                    .flex_1()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .child(line(h.label, 14., fg).truncate())
                                            .child(line(h.section, 12., sub).truncate()),
                                    )
                                    .child(
                                        view()
                                            .rounded(px(4.))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .border_1()
                                            .border_color(rgb(if active { sub } else { t.line }))
                                            .child(line(group, 11., sub)),
                                    )
                            }))
                            .bg(move || -> AdaptiveColor {
                                if index.get() == i {
                                    rgb(accent()).into()
                                } else {
                                    rgba(0).into()
                                }
                            })
                            .hover(|v| v.bg(rgb(accent())))
                    }))
                })));
            overlay()
                .anchor(&anchor)
                .align(Align::Start)
                .placement(Placement::Bottom)
                .margin(px(8.))
                .offset(px(8.))
                .w(move || Length::from(px(anchor_w.get().max(220.))))
                .h(move || Length::from(px(height.get())))
                .closing(move || !open.get())
                .on_press_outside(move |_: &Point<Points>| close())
                .on_cancel(close)
                .child(body)
                .into_element()
        }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rank_and_link_results_across_inspectors() {
        assert_eq!(matches("麦克风")[0].page, Dictation);
        assert_eq!(matches("模型")[0].label, "本地模型");
        assert_eq!(matches("  ASR   模型 ")[0].page, Models);
        assert_eq!(matches("模型对比")[0].tab, 3);
        assert_eq!(matches("Fun-ASR")[0].tab, 1);
        assert!(matches("   ").is_empty());
        let find_hit = |label: &str| {
            ITEMS
                .iter()
                .copied()
                .find(|item| item.page == Settings && item.label == label)
                .unwrap_or_else(|| panic!("missing search item: {label}"))
        };
        assert_eq!(
            effective_tab(find_hit("界面语言"), false),
            panels::SIMPLE_SETTINGS_GENERAL
        );
        assert_eq!(
            effective_tab(find_hit("外部 AI 连接（MCP）"), false),
            panels::SIMPLE_SETTINGS_GENERAL
        );
        assert_eq!(
            effective_tab(find_hit("界面模式"), false),
            panels::SIMPLE_SETTINGS_APPEARANCE
        );
        assert_eq!(
            effective_tab(find_hit("强调色"), false),
            panels::SIMPLE_SETTINGS_APPEARANCE
        );
        assert_eq!(
            effective_tab(find_hit("提示音"), false),
            panels::SIMPLE_SETTINGS_SOUND
        );
        assert_eq!(
            effective_tab(find_hit("软件更新"), false),
            panels::SIMPLE_SETTINGS_UPDATE
        );
        assert_eq!(
            effective_tab(find_hit("环境状态"), false),
            panels::SIMPLE_SETTINGS_ABOUT
        );
        assert_eq!(
            effective_tab(find_hit("诊断摘要"), false),
            panels::SIMPLE_SETTINGS_ABOUT
        );
        // 专业模式保持原编号不变
        assert_eq!(effective_tab(find_hit("提示音"), true), 1);
        assert_eq!(effective_tab(find_hit("诊断摘要"), true), 2);
        assert_eq!(effective_tab(find_hit("软件更新"), true), 0);
        #[cfg(target_os = "macos")]
        {
            assert_eq!(matches("Apple Speech")[0].page, Models);
            assert_eq!(matches("系统本地识别")[0].page, Models);
            assert_eq!(matches("辅助功能")[0].label, "环境状态");
            assert_eq!(matches("屏幕录制")[0].label, "环境状态");
            assert_eq!(matches("输入监控")[0].label, "环境状态");
            assert_eq!(matches("TCC")[0].label, "环境状态");
            assert_eq!(matches("菜单栏")[0].label, "静默启动");
        }
    }
}
