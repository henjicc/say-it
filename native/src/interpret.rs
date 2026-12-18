use super::*;

const BOOK: &str = "M12 7c-2-3-6-3-10-2v15c4-1 8-1 10 2 2-3 6-3 10-2V5c-4-1-8-1-10 2v15";
const AUDIO_OUT: &str = "M11 5 6 9H3v6h3l5 4zM15 8a6 6 0 0 1 0 8M18 5a10 10 0 0 1 0 14";
const UNAVAILABLE: &str = "测试版暂未接入同声传译音频输出。";
const GUIDE: (Page, usize) = (Page::Assistant, 3);

fn guide_button(s: Studio, outlined: bool) -> View {
    let t = theme();
    action("使用指南", move || s.modal.set(Some(GUIDE)))
        .h(px(28.))
        .when(outlined, |v| {
            v.border_1()
                .border_color(rgb(t.edge))
                .bg(rgb(t.surface))
                .shadow_sm()
        })
        .child(glyph(BOOK, t.muted, 14.))
        .child(line("使用指南", 12., t.fg))
}

pub fn header(s: Studio) -> View {
    let t = theme();
    view().flex_row().items_center().gap(px(8.)).child(guide_button(s,false))
        .child(view().flex_row().items_center().px(px(10.)).gap(px(6.)).h(px(28.))
        .rounded(px(6.)).bg(rgb(t.well)).tooltip(line(UNAVAILABLE,12.,t.fg))
        .child(glyph("M9 9a4 4 0 0 0 0 6M15 9a4 4 0 0 1 0 6M5 5a10 10 0 0 0 0 14M19 5a10 10 0 0 1 0 14M11 12h2",t.faint,14.))
        .child(line("开始同传",12.,t.faint)))
}

fn surface() -> View {
    let t = theme();
    view()
        .w_full()
        .bg(rgb(t.surface))
        .border_1()
        .border_color(rgb(t.line))
        .rounded(px(8.))
}

pub fn controls(s: Studio, pro: bool) -> View {
    let t = theme();
    view()
        .pt(px(4.))
        .child(
            surface()
                .p(px(16.))
                .child(dynamic(move||line(s.plugins.interpret_status(),13.5,t.fg).font_weight(FontWeight::MEDIUM)))
                .child(
                    line(
                        "同声传译需要「阿里云百炼同声传译」.sayit 插件。测试版暂未接入同声传译音频输出。",
                        12.5,
                        t.muted,
                    )
                    .mt(px(6.))
                    .line_height(nsh_core::LineHeight::Multiple(1.625)),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .mt(px(14.))
                        .gap(px(8.))
                        .child(button("前往插件管理",true,move||{
                            if s.try_go(Page::Models){
                                s.tab.set(if s.layout.get_untracked()==Layout::Pro{crate::plugins::TAB}else{3})
                            }
                        }).h(px(28.)))
                        .child(guide_button(s, true)),
                ),
        )
        .when(pro, |v| v.child(view().mt(px(56.)).child(stage(true))))
}

pub fn stage(compact: bool) -> View {
    let t = theme();
    let empty = view().items_center().pt(px(32.)).pb(px(32.)).gap(px(4.))
        .child(line("开始说话后，这里会实时显示原文与译文",13.,t.muted).text_center())
        .child(line("译后声音会按下方路由实时输出到 OBS 独立音轨或指定播放设备，可与 Spout2 / 桌面字幕同步呈现，结束后可直接导出音频与对齐字幕。",12.,t.subtle).max_w(px(360.)).text_center().line_height(nsh_core::LineHeight::Multiple(1.625)));
    view().w_full().items_center().child(
        surface()
            .when(!compact, |v| v.max_w(px(620.)))
            .p(px(if compact { 16. } else { 20. }))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .pb(px(12.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(view().w(px(8.)).h(px(8.)).rounded_full().bg(rgb(t.faint)))
                    .child(line("就绪", 13., t.fg).font_weight(FontWeight::MEDIUM))
                    .child(view().flex_1())
                    .child(glyph(AUDIO_OUT, t.subtle, 14.))
                    .child(line("OBS 译音源", 12., t.subtle))
                    .children(
                        [
                            (COPY, "复制同传记录"),
                            ("M12 16V3m-5 5 5-5 5 5M4 15v5h16v-5", "导出"),
                            (
                                "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 11v5M14 11v5",
                                "清空记录",
                            ),
                        ]
                        .into_iter()
                        .map(|(path, name)| {
                            view()
                                .w(px(24.))
                                .h(px(26.))
                                .justify_center()
                                .items_center()
                                .opacity(0.5)
                                .tooltip(line(name, 12., t.fg))
                                .child(glyph(path, t.subtle, 14.))
                        }),
                    ),
            )
            .child(empty.mt(px(14.)).when(!compact, |v| v.min_h(px(220.)))),
    )
}

pub fn footer(s: Studio, lang: Signal<usize>) -> View {
    let t = theme();
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .border_t_1()
        .border_color(rgb(t.line))
        .px(px(20.))
        .py(px(12.))
        .child(
            segments(
                &["中文", "English"],
                move || lang.get(),
                move |i| lang.set(i),
            )
            .w(px(132.)),
        )
        .child(dynamic(move || {
            button(
                if lang.get() == 1 {
                    "Got it"
                } else {
                    "知道了"
                },
                true,
                move || s.modal.set(None),
            )
            .h(px(26.))
        }))
}

fn diagram(index: usize, english: bool) -> View {
    let t = theme();
    let scale = signal(1f32);
    let h = if index == 2 { 124. } else { 132. };
    let node = |x: f32, y: f32, w: f32, height: f32, main: &str, sub: &str, active: bool| {
        view()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(height))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if active { t.soft_border } else { t.edge }))
            .bg(rgb(if active { t.soft } else { t.surface }))
            .items_center()
            .justify_center()
            .child(
                line(main, 12., if active { t.accent } else { t.fg })
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .when(!sub.is_empty(), |v| v.child(line(sub, 10.5, t.subtle)))
    };
    let arrows = match index {
        0 => {
            "M138 66h50m-7-4 7 4-7 4M380 56C406 56 404 38 434 38m-7-4 7 4-7 4M380 76C406 76 404 94 434 94m-7-4 7 4-7 4"
        }
        1 => "M272 38l76 18-6-6m6 6-9 2M272 94l76-18-6 6m6-6-9-2",
        _ => {
            "M158 44H210m-7-4 7 4-7 4M382 44H424m-7-4 7 4-7 4M158 58C180 58 178 92 210 92m-7-4 7 4-7 4"
        }
    };
    let src = nsh_core::element::ImageSrc::svg_markup(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 {h}" width="600" height="{h}"><path fill="none" stroke="#{:06x}" stroke-width="1.5" d="{arrows}"/></svg>"##,
        t.subtle
    ));
    let canvas = view()
        .relative()
        .flex_none()
        .w(px(600.))
        .h(px(h))
        .scale(move || scale.get())
        .child(svg(src).w(px(600.)).h(px(h)));
    let canvas = match index {
        0 => canvas
            .child(node(
                18.,
                42.,
                120.,
                48.,
                if english {
                    "Your Mic"
                } else {
                    "你的麦克风"
                },
                "",
                false,
            ))
            .child(node(
                192.,
                34.,
                188.,
                64.,
                if english {
                    "Bailian LiveTranslate"
                } else {
                    "阿里云百炼同传"
                },
                if english {
                    "Voice Clone + Bilingual"
                } else {
                    "音色复刻 + 双语翻译"
                },
                true,
            ))
            .child(node(
                438.,
                18.,
                144.,
                40.,
                if english {
                    "Cloned Speech"
                } else {
                    "克隆译音流"
                },
                "",
                false,
            ))
            .child(node(
                438.,
                74.,
                144.,
                40.,
                if english {
                    "Live Captions"
                } else {
                    "实时双语字幕"
                },
                "",
                false,
            )),
        1 => canvas
            .child(node(
                20.,
                14.,
                252.,
                48.,
                if english {
                    "OBS Audio Source"
                } else {
                    "OBS 译音浏览器源"
                },
                if english {
                    "1×1 · Control Audio via OBS"
                } else {
                    "1×1 · 通过 OBS 控制音频"
                },
                false,
            ))
            .child(node(
                20.,
                70.,
                252.,
                48.,
                if cfg!(windows) {
                    if english {
                        "Spout2 / OBS Captions"
                    } else {
                        "Spout2 / OBS 字幕源"
                    }
                } else {
                    if english {
                        "OBS Captions"
                    } else {
                        "OBS 字幕浏览器源"
                    }
                },
                if english {
                    "Transparent Overlay"
                } else {
                    "透明双语字幕画面"
                },
                false,
            ))
            .child(node(
                354.,
                36.,
                226.,
                60.,
                if english {
                    "OBS Scene + Dedicated Audio Track"
                } else {
                    "OBS 直播画面 + 独立译语音轨"
                },
                "",
                true,
            )),
        _ => canvas
            .child(node(
                18.,
                20.,
                140.,
                48.,
                if english {
                    "Cloned Speech"
                } else {
                    "克隆译音流"
                },
                "",
                false,
            ))
            .child(node(
                214.,
                16.,
                168.,
                54.,
                if english {
                    "Virtual Cable"
                } else {
                    "虚拟声卡"
                },
                if english {
                    "VB-Cable / BlackHole"
                } else {
                    "VB-Cable / BlackHole"
                },
                true,
            ))
            .child(node(
                428.,
                16.,
                154.,
                54.,
                if english {
                    "Zoom / Discord"
                } else {
                    "会议 / 语音软件"
                },
                if english {
                    "Mic = Virtual Cable"
                } else {
                    "麦克风设为虚拟声卡"
                },
                false,
            ))
            .child(node(
                214.,
                78.,
                168.,
                30.,
                if english {
                    "Optional: Headphones"
                } else {
                    "可选：耳机监听"
                },
                "",
                false,
            )),
    };
    view()
        .w_full()
        .h(move || Length::from(px(h * scale.get() + 2.)))
        .mt(px(6.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(t.line))
        .bg(rgb(t.stage))
        .items_center()
        .justify_center()
        .overflow_hidden()
        .on_layout(move |b: &Bounds<Points>| scale.set((b.size.width.0 - 2.) / 600.))
        .child(canvas)
}

pub fn guide(english: bool) -> View {
    let t = theme();
    let body =
        |label: &str| line(label, 13., t.muted).line_height(nsh_core::LineHeight::Multiple(1.625));
    let title = |label: &str| line(label, 14., t.fg).font_weight(FontWeight::SEMIBOLD);
    let bullet = |label: &str| {
        view()
            .flex_row()
            .gap(px(8.))
            .pl(px(5.))
            .child(line("•", 13., t.muted))
            .child(body(label).flex_1().min_w(px(0.)))
    };
    let faq = |q: &str, a: &str| {
        view()
            .gap(px(2.))
            .child(line(q, 13., t.fg).font_weight(FontWeight::MEDIUM))
            .child(line(a, 12.5, t.muted))
    };
    view().gap(px(24.))
        .child(line(if english {"Speak naturally to output translated speech in your own cloned voice, with optional live bilingual captions."} else {"边说边翻，用模仿你本人的声音输出外语语音，并可同步输出双语字幕。"},13.,t.fg))
        .child(view().gap(px(6.)).child(title(if english {"1. Install the Plugin & Reuse Your DashScope Key"} else {"1. 准备插件与阿里云百炼密钥"})).child(body(if english {"Import the official Alibaba DashScope LiveTranslate plugin in Models → Plugins. It automatically reuses your existing DashScope API Key with zero duplicate setup. Optionally enter a Workspace ID in DashScope settings if your account requires a dedicated endpoint."} else {"在「模型 → 插件管理」导入官方插件包后，同声传译会自动复用你现有的阿里云百炼 API Key，无需重复配置。如需指定专属业务空间，可在阿里云百炼设置里选填「业务空间 ID（可选）」。"}))
              .child(line(if english {"Tip: Use Voice Clone (Lock Once) for solo streaming/talks, or Voice Clone (Every Turn) when multiple speakers share the mic."} else {"小贴士：单人直播/发言选「声音克隆（首次锁定）」延迟更低；多人同麦轮流发言选「声音克隆（每句跟随）」。"},12.,t.subtle)).child(diagram(0,english)))
        .child(view().gap(px(6.)).child(title(if english {"2. Connect to OBS Studio (No Virtual Cable Needed)"} else {"2. 接入 OBS 直播（推荐，免装虚拟声卡）"})).child(body(if cfg!(windows){if english {"Translated audio and captions run on separate channels, so they work seamlessly whether your captions use Spout2 transparent textures or an OBS Browser Source:"} else {"译音和字幕完全独立，无论你的字幕用 Spout2 透明纹理 还是 OBS 字幕浏览器源，都可以零冲突搭配使用："}}else{if english {"Translated audio and captions run on separate channels, so they work seamlessly alongside an OBS Browser Source for captions:"} else {"译音和字幕完全独立，可与 OBS 字幕浏览器源零冲突搭配使用："}}))
              .child(bullet(if english {"Set Output Routing to OBS Dedicated Audio (Recommended) and click Add to OBS. SayIt adds a 1×1 source with “Control audio via OBS” already enabled."} else {"将「输出路由」设为「OBS 独立译音源（推荐直播）」，点「一键添加到 OBS」自动添加「说吧!同声传译音频」（1×1 不占画面，已自动开启「通过 OBS 控制音频」）。"})).child(bullet(if english {"Or copy the Audio Source URL into a manual OBS Browser Source and check “Control audio via OBS” to get a dedicated audio track in the OBS Mixer."} else {"也可以直接复制译音源地址，在 OBS 中手动新建「浏览器」源并勾选「通过 OBS 控制音频」，混音器里就会多出一条独立译语音轨。"})).child(bullet(if cfg!(windows){if english {"Enable Sync Bilingual Captions to mirror both source and translated text to your current caption target configured in Subtitles → Output (Spout2, OBS Overlay, or Desktop Overlay)."} else {"开启「同步输出双语字幕」后，原文与译文会自动沿用你在「字幕 → 输出」里设好的样式与输出方式（Spout2 / OBS 字幕源 / 桌面悬浮窗）。"}}else{if english {"Enable Sync Bilingual Captions to mirror both source and translated text to your current caption target configured in Subtitles → Output (OBS Overlay or Desktop Overlay)."} else {"开启「同步输出双语字幕」后，原文与译文会自动沿用你在「字幕 → 输出」里设好的样式与输出方式（OBS 字幕源 / 桌面悬浮窗）。"}})).child(diagram(1,english)))
        .child(view().gap(px(6.)).child(title(if english {"3. Connect to Zoom / Teams / Discord (Virtual Audio Cable)"} else {"3. 接入腾讯会议 / Zoom / Discord（虚拟声卡）"})).child(body(if english {"To speak a foreign language in your own voice inside any meeting or voice chat app, route audio through a free virtual cable:"} else {"想在语音通话或会议软件里直接「用你的声音说外语」，只需借助免费虚拟声卡转发即可："}))
              .child(bullet(if english {"Install a virtual audio device: VB-Cable on Windows or BlackHole 2ch on macOS."} else {"安装虚拟声卡：Windows 推荐 VB-Cable（免费），macOS 推荐 BlackHole 2ch（免费）。"})).child(bullet(if english {"Set Output Routing in SayIt to Playback Device / Virtual Cable and pick CABLE Input (Windows) or BlackHole 2ch (macOS)."} else {"在「说吧！」里将「输出路由」改为「本机播放设备 / 虚拟声卡」，目标输出设备选 CABLE Input（Windows）或 BlackHole 2ch（macOS）。"})).child(bullet(if english {"In your meeting app, choose CABLE Output or BlackHole 2ch as your Microphone input."} else {"打开会议软件的音频设置，把「麦克风」切换为 CABLE Output 或 BlackHole 2ch，即可让对方直接听到你的克隆外语声音。"})).child(diagram(2,english)))
        .child(view().border_t_1().border_color(rgb(t.line)).pt(px(16.)).gap(px(12.)).child(title(if english {"Preventing Echo Loops"} else {"避免回声的小提醒"}))
            .child(faq(if english {"Why shouldn't translated speech play through open speakers?"} else {"为什么译音不要外放到电脑扬声器？"},if english {"Your microphone will pick up the translated playback and feed it back into the translator. If you want to monitor your translated voice, turn on Local Headphone Monitor and wear headphones."} else {"外放会被麦克风重新录进去，导致模型反复翻译自己的译音。需要自己听效果时，请开启「本地耳机监听」并佩戴耳机。"})).child(faq(if cfg!(windows){if english {"Does OBS Audio conflict with Spout2 captions?"} else {"同时开启 Spout2 字幕和 OBS 译音会冲突吗？"}}else{if english {"Does OBS Audio conflict with OBS caption sources?"} else {"同时开启 OBS 字幕源和 OBS 译音会冲突吗？"}},if cfg!(windows){if english {"Not at all. Spout2 carries only transparent video frames while the OBS audio browser source carries only audio—they complement each other cleanly."} else {"不会。Spout2 只传透明字幕画面，OBS 独立译音浏览器源只传音频，两者互不干扰、天然互补。"}}else{if english {"Not at all. The caption browser source carries only transparent video overlays while the dedicated OBS audio source carries only audio."} else {"不会。OBS 字幕浏览器源只展示透明字幕画面，OBS 独立译音浏览器源只传输音频，两者互不干扰。"}})))
}
