use super::*;
use crate::services;
use base64::Engine as _;

#[path = "../../../src-tauri/src/application/subtitle_optimize/prompt.rs"]
mod subtitle;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BilingualLayout {
    OriginalTop,
    TranslationTop,
    TranslationOnly,
}

impl BilingualLayout {
    pub fn label(self) -> &'static str {
        match self {
            Self::OriginalTop => "双语（原文在上）",
            Self::TranslationTop => "双语（译文在上）",
            Self::TranslationOnly => "仅保留译文",
        }
    }
}

pub const OPTIMIZE_TARGET_LANGS: &[(&str, &str)] = &[
    ("zh-CN", "简体中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
];

pub fn optimize_target_lang_label(code: &str) -> &'static str {
    OPTIMIZE_TARGET_LANGS
        .iter()
        .find(|(c, _)| *c == code)
        .map_or("简体中文", |(_, label)| *label)
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SubtitleOptimizePlan {
    pub proofread: bool,
    pub timeline: bool,
    pub vision_check: bool,
    pub translate: bool,
    pub target_lang: String,
    pub bilingual: BilingualLayout,
    pub fillers: bool,
    pub pacing: bool,
    pub punctuation: bool,
    pub thinking: services::Thinking,
}

impl Default for SubtitleOptimizePlan {
    fn default() -> Self {
        Self {
            proofread: true,
            timeline: true,
            vision_check: false,
            translate: false,
            target_lang: "zh-CN".to_owned(),
            bilingual: BilingualLayout::OriginalTop,
            fillers: false,
            pacing: false,
            punctuation: true,
            thinking: services::Thinking::High,
        }
    }
}

impl SubtitleOptimizePlan {
    pub fn selected_count(&self) -> usize {
        usize::from(self.proofread)
            + usize::from(self.timeline)
            + usize::from(self.translate)
            + usize::from(self.fillers)
            + usize::from(self.pacing)
            + usize::from(self.punctuation)
    }

    pub fn all_selected(&self) -> bool {
        self.selected_count() == 6
    }

    pub fn set_all(&mut self, checked: bool) {
        self.proofread = checked;
        self.timeline = checked;
        self.translate = checked;
        self.fillers = checked;
        self.pacing = checked;
        self.punctuation = checked;
    }

    pub fn needs_text_proofread_llm(&self) -> bool {
        self.proofread || self.fillers || self.punctuation
    }

    pub fn needs_llm(&self) -> bool {
        self.needs_text_proofread_llm() || self.translate
    }

    /// 本地整理模型仅支持断句校对、波形贴合与节奏规范，云端独占项在本地模式下不生效。
    pub fn for_model(&self, is_cloud: bool) -> Self {
        let mut out = self.clone();
        if !is_cloud {
            out.vision_check = false;
            out.translate = false;
            out.fillers = false;
            out.punctuation = false;
        }
        out
    }

    pub fn selected_count_for(&self, is_cloud: bool) -> usize {
        self.for_model(is_cloud).selected_count()
    }

    pub fn all_selected_for(&self, is_cloud: bool) -> bool {
        if is_cloud {
            self.all_selected()
        } else {
            self.proofread && self.timeline && self.pacing
        }
    }

    pub fn set_all_for(&mut self, checked: bool, is_cloud: bool) {
        if is_cloud {
            self.set_all(checked);
        } else {
            self.proofread = checked;
            self.timeline = checked;
            self.pacing = checked;
        }
    }
}

pub struct SubtitleOptimizeInput {
    pub plan: SubtitleOptimizePlan,
    pub track: Vec<Cue>,
    pub words: Vec<Vec<Cue>>,
    pub raw_file_finals: Vec<(Cue, Vec<Cue>)>,
    pub edited_text: String,
    pub user_edited: bool,
    pub use_raw_timing: bool,
    pub bilingual_layout: Option<BilingualLayout>,
    pub peaks: Vec<f32>,
    pub duration_ms: u64,
    pub offset_ms: i64,
    pub width: i32,
    pub typography: Option<crate::application::Typography>,
}

pub struct SubtitleOptimizeOutcome {
    pub cues: Vec<Cue>,
    pub words: Option<Vec<Vec<Cue>>>,
    pub timeline_refined: usize,
    pub pacing_adjusted: usize,
    pub translated: bool,
    pub used_model_alignment: bool,
    pub vision_used: bool,
    pub warning: Option<String>,
}

/// 将高精度波形包络与当前字幕边界渲染为高细节 PNG（data URL），保留动态起伏与音节谷底，供多模态模型辅助判断语音停顿与语段切分。
pub(crate) fn render_waveform_overview_png(
    peaks: &[f32],
    cues: &[Cue],
    duration_ms: u64,
) -> Option<String> {
    if peaks.len() < 8 || duration_ms == 0 {
        return None;
    }
    const W: u32 = 1600;
    const H: u32 = 200;
    const TOP: i32 = 24;
    const MID: i32 = 112;
    const MAX_HALF: f32 = 78.0;
    let mut img = image::RgbImage::from_pixel(W, H, image::Rgb([250, 250, 251]));

    // 99 分位非削顶动态归一化，保留音节起落与静音谷底，不把整段波形压平。
    let mut non_silent: Vec<f32> = peaks
        .iter()
        .map(|v| v.abs())
        .filter(|&v| v > 0.004)
        .collect();
    let gain = if !non_silent.is_empty() {
        let idx = ((non_silent.len() - 1) * 99) / 100;
        let (_, p99, _) = non_silent.select_nth_unstable_by(idx, |a, b| a.total_cmp(b));
        if *p99 > 0.001 {
            (0.92 / *p99).clamp(1.0, 8.0)
        } else {
            1.0
        }
    } else {
        1.0
    };

    // 顶部细分隔线 + 中心静音基线 + 5 秒网格细刻度
    for x in 0..W {
        img.put_pixel(x, TOP as u32, image::Rgb([226, 232, 240]));
        img.put_pixel(x, MID as u32, image::Rgb([226, 232, 240]));
    }
    let tick_ms = if duration_ms > 180_000 { 10_000u64 } else { 5_000u64 };
    let mut t_ms = tick_ms;
    while t_ms < duration_ms {
        let tx = ((t_ms as f64 / duration_ms as f64) * W as f64).round() as u32;
        if tx < W {
            for y in 4..TOP as u32 {
                img.put_pixel(tx, y, image::Rgb([148, 163, 184]));
            }
        }
        t_ms = t_ms.saturating_add(tick_ms);
    }

    // 绘制高细节单层竖条波形（峰值 + RMS 混合，避免放大或缩小时丢失音节谷底）
    let n = peaks.len();
    for x in 0..W {
        let i0 = (x as usize * n) / W as usize;
        let i1 = (((x as usize + 1) * n) / W as usize)
            .max(i0 + 1)
            .min(n);
        let mut peak = 0f32;
        let mut sum_sq = 0f32;
        for &v in &peaks[i0..i1] {
            let a = v.abs();
            if a > peak {
                peak = a;
            }
            sum_sq += a * a;
        }
        let rms = (sum_sq / (i1 - i0).max(1) as f32).sqrt();
        let blended = 0.65 * peak + 0.35 * rms;
        let norm = (blended * gain).min(1.0);
        let half = (norm.powf(1.05) * MAX_HALF).round() as i32;
        let y0 = (MID - half).clamp(TOP + 2, H as i32 - 3) as u32;
        let y1 = (MID + half).clamp(TOP + 2, H as i32 - 3) as u32;
        for y in y0..=y1 {
            img.put_pixel(x, y, image::Rgb([51, 65, 85]));
        }
    }

    // 绘制当前字幕边界蓝线（便于视觉模型核对切分点是否落在波形静音谷底）
    for cue in cues {
        let sx = ((cue.start as f64 / duration_ms as f64) * W as f64).round() as i32;
        if (0..W as i32).contains(&sx) {
            for y in (TOP as u32 + 2)..H - 2 {
                if y % 3 != 0 {
                    img.put_pixel(sx as u32, y, image::Rgb([37, 99, 235]));
                }
            }
        }
    }

    let mut png_bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png_bytes);
    image::ImageEncoder::write_image(encoder, img.as_raw(), W, H, image::ExtendedColorType::Rgb8)
        .ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(png_bytes);
    Some(format!("data:image/png;base64,{b64}"))
}

/// 仅在服务端明确以参数/媒体类 4xx 拒绝图像输入时才允许退回纯文本重发，避免鉴权、限流、超时或 5xx 错误导致重复计费。
fn is_vision_input_rejection(err: &str) -> bool {
    let Some(pos) = err.find("HTTP ") else {
        return false;
    };
    let rest = &err[pos + 5..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let Ok(code) = digits.parse::<u16>() else {
        return false;
    };
    matches!(code, 400 | 413 | 415 | 422)
}

fn should_attach_waveform_vision(
    plan: &SubtitleOptimizePlan,
    chunk_count: usize,
    is_cloud_http: bool,
) -> bool {
    plan.timeline && plan.vision_check && chunk_count == 1 && is_cloud_http
}

pub(crate) fn extract_original_from_cue_text(
    text: &str,
    prev_layout: Option<BilingualLayout>,
) -> String {
    let Some((first, second)) = text.split_once('\u{2028}') else {
        return text.to_owned();
    };
    match prev_layout {
        Some(BilingualLayout::TranslationTop) => second.to_owned(),
        _ => first.to_owned(),
    }
}

fn handle_translation_stage_failure(
    has_prior_changes: bool,
    detail: &str,
) -> Result<String, String> {
    if has_prior_changes {
        Ok(format!(
            "字幕翻译未完成（{detail}），已保留校对与时间轴优化结果，可单独勾选「字幕翻译」重试"
        ))
    } else {
        Err(detail.to_owned())
    }
}

async fn run_llm_call(
    p: &Preferences,
    credentials: Option<PathBuf>,
    system: &str,
    fallback_system: Option<&str>,
    user: &str,
    images: &[String],
    thinking: services::Thinking,
    cancel: &Arc<crate::cancellation::CancellationFlag>,
) -> Result<(String, bool), String> {
    if p.uses_service(Task::Optimize) {
        if p.is_acp_route(Task::Optimize) {
            return Err("字幕优化不支持 Agent（ACP），请在设置中改选云端或本地大模型".into());
        }
        let service = p.service(Task::Optimize).ok_or("请先选择 AI 优化模型")?;
        if service.endpoint.starts_with("plugin:") {
            let out = services::run_plugin_llm_text(
                p,
                service,
                credentials,
                system,
                user,
                thinking.sdk_effort(),
                false,
                cancel,
            )
            .await?;
            return Ok((out, false));
        }
        async fn call_cloud_once(
            service: &crate::application::Service,
            creds: Option<PathBuf>,
            system: &str,
            user: &str,
            imgs: &[String],
            thinking: services::Thinking,
            ws: Option<&str>,
            cancel: &Arc<crate::cancellation::CancellationFlag>,
        ) -> Result<String, String> {
            let response = bench::cloud_with_options(
                service,
                creds,
                system,
                user,
                imgs,
                Some(thinking),
                false,
                ws,
                |_, _, _| {},
            );
            let result = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err("已取消字幕优化".into()),
                sample = response => sample?,
            };
            Ok(result.output)
        }
        let ws = services::bailian_workspace(p);
        if !images.is_empty() {
            match call_cloud_once(
                service,
                credentials.clone(),
                system,
                user,
                images,
                thinking,
                ws,
                cancel,
            )
            .await
            {
                Ok(out) => return Ok((out, true)),
                Err(err) if !cancel.load(Ordering::Acquire) && is_vision_input_rejection(&err) => {
                    // 仅当服务端明确拒绝图像载荷时，退回不含波形图声明的纯文本系统提示词重发一次。
                    let text_system = fallback_system.unwrap_or(system);
                    let out = call_cloud_once(
                        service,
                        credentials,
                        text_system,
                        user,
                        &[],
                        thinking,
                        ws,
                        cancel,
                    )
                    .await?;
                    return Ok((out, false));
                }
                Err(e) => return Err(e),
            }
        }
        let out = call_cloud_once(service, credentials, system, user, &[], thinking, ws, cancel)
            .await?;
        Ok((out, false))
    } else {
        let (model, kind) = llm_model_for_task(p, Some(Task::Optimize))?;
        if kind != Model::Current {
            return Err("字幕优化需要 SayIt Polish v2.2 模型".into());
        }
        let mut client = LocalModel::open(model, cancel).await?;
        let (head, body, tail) = (
            format!("<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n"),
            user.to_owned(),
            "<|im_end|>\n<|im_start|>assistant\n".to_owned(),
        );
        let out = client.generate(user, &head, &body, &tail).await?;
        Ok((out, false))
    }
}

/// 根据当前选中大模型在 `@henjicc/ai-sdk` 中的上下文窗口与最大输出 Token，自动计算字幕优化与翻译的单批安全上限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OptimizeBatchBudget {
    pub single_limit_chars: usize,
    pub target_chars: usize,
    pub translate_batch: usize,
    pub context_window: u64,
    pub max_output_tokens: u64,
}

pub(crate) fn budget_from_limits(
    context_window: Option<u64>,
    max_output_tokens: Option<u64>,
) -> OptimizeBatchBudget {
    let ctx = context_window.unwrap_or(128_000).max(16_000);
    // 目录未登记输出上限时按保守 8K 输出计算，防止超出实际仅支持 8K 输出模型的生成上限导致截断。
    let max_out = max_output_tokens.unwrap_or(8_192).max(4_096);
    // 字幕校对与翻译属于 1:1 文本重排，且高思考模式下推理过程也占用输出额度：
    // 上下文按 1/4、最大输出按 1/2 取较小值作为单批安全 Token 预算。
    let safe_tokens = (ctx / 4).min(max_out / 2).max(2_048);
    let single_limit_chars = ((safe_tokens as f64 * 1.25) as usize).clamp(2_500, 300_000);
    let target_chars = ((single_limit_chars as f64 * 0.85) as usize).clamp(2_000, 260_000);
    let translate_batch = ((safe_tokens / 40) as usize).clamp(60, 4_000);
    OptimizeBatchBudget {
        single_limit_chars,
        target_chars,
        translate_batch,
        context_window: ctx,
        max_output_tokens: max_out,
    }
}

pub(crate) fn resolve_optimize_budget(prefs: &Preferences) -> OptimizeBatchBudget {
    if !prefs.uses_service(Task::Optimize) {
        return OptimizeBatchBudget {
            single_limit_chars: 1_000,
            target_chars: 800,
            translate_batch: 40,
            context_window: 8_192,
            max_output_tokens: 2_048,
        };
    }
    let limits = prefs
        .service(Task::Optimize)
        .and_then(|svc| crate::provider::llm_model_limits(&svc.model));
    budget_from_limits(
        limits.and_then(|l| l.context_window),
        limits.and_then(|l| l.max_output_tokens),
    )
}

pub(crate) fn run_subtitle_optimize_pipeline(
    prefs: &Preferences,
    credentials: Option<PathBuf>,
    input: SubtitleOptimizeInput,
    cancel: &Arc<crate::cancellation::CancellationFlag>,
    on_status: impl Fn(&str) + Send + Sync,
) -> Result<SubtitleOptimizeOutcome, String> {
    let plan = &input.plan;
    if plan.selected_count() == 0 {
        return Err("请至少选择一项 AI 优化内容".into());
    }
    if input.track.is_empty() {
        return Err("当前没有可优化的字幕".into());
    }
    let is_cloud = prefs.uses_service(Task::Optimize);
    if !is_cloud && (plan.translate || plan.fillers || plan.punctuation) {
        return Err(
            "本地整理模型不支持字幕翻译、去除语气词或独立标点排版，请改选云端大模型".into(),
        );
    }

    let budget = resolve_optimize_budget(prefs);
    let mut cues = input.track.clone();
    let mut used_model_alignment = false;
    let mut vision_used = false;
    let mut stage1_source_words: Vec<Vec<Cue>> = Vec::new();

    // 阶段 1：文本断句 / 错字校对 / 去语气词 / 排版标点（有逐字时间时注入波形停顿标记，缺失时按句级时间平滑对齐）
    if plan.needs_text_proofread_llm() {
        on_status("正在结合逐字时间戳校对与断句…");
        let (timing_track, timing_words, timing_text) = if input.use_raw_timing
            && !input.raw_file_finals.is_empty()
        {
            let rt: Vec<Cue> = input
                .raw_file_finals
                .iter()
                .map(|(c, _)| c.clone())
                .collect();
            let rw: Vec<Vec<Cue>> = input
                .raw_file_finals
                .iter()
                .map(|(_, w)| w.clone())
                .collect();
            let txt = rt
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            (rt, rw, txt)
        } else {
            let has_bilingual = input.track.iter().any(|c| c.text.contains('\u{2028}'));
            if has_bilingual {
                let stripped_track: Vec<Cue> = input
                    .track
                    .iter()
                    .map(|c| Cue {
                        text: extract_original_from_cue_text(&c.text, input.bilingual_layout),
                        ..c.clone()
                    })
                    .collect();
                let stripped_text = stripped_track
                    .iter()
                    .map(|c| c.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                (stripped_track, input.words.clone(), stripped_text)
            } else {
                (
                    input.track.clone(),
                    input.words.clone(),
                    input.edited_text.clone(),
                )
            }
        };
        let annotated = crate::application::subtitle_lines::annotated_optional(
            &timing_track,
            &timing_words,
            &timing_text,
            &input.peaks,
            input.duration_ms,
            input.offset_ms,
        )?;
        let chunks = subtitle::split_transcript_chunks_with_limit(
            &annotated,
            budget.single_limit_chars,
            budget.target_chars,
        );
        if chunks.is_empty() {
            return Err("转写内容为空，无法优化字幕".into());
        }
        let is_cloud_http = is_cloud
            && prefs.service(Task::Optimize).is_some_and(|svc| {
                !svc.endpoint.starts_with("plugin:") && !svc.endpoint.starts_with("acp:")
            });
        let wave_img = if should_attach_waveform_vision(plan, chunks.len(), is_cloud_http) {
            render_waveform_overview_png(&input.peaks, &timing_track, input.duration_ms)
        } else {
            None
        };
        let strip = plan.punctuation && !prefs.keep_caption_punctuation;
        let base_prompt_opts = subtitle::OptimizePromptOptions {
            proofread: plan.proofread,
            timeline_hints: plan.timeline,
            fillers: plan.fillers,
            punctuation: plan.punctuation,
            vision_attached: false,
        };
        let system_text_only = subtitle::build_system_prompt_with_options(
            input.width.max(12) as usize,
            strip,
            base_prompt_opts,
        );
        let system_active = if wave_img.is_some() {
            subtitle::build_system_prompt_with_options(
                input.width.max(12) as usize,
                strip,
                subtitle::OptimizePromptOptions {
                    vision_attached: true,
                    ..base_prompt_opts
                },
            )
        } else {
            system_text_only.clone()
        };
        let terms = prefs
            .hotwords()
            .take(prompt::MAX_HOTWORDS)
            .collect::<Vec<_>>()
            .join("、");
        let rt = local_runtime()?;
        let mut lines = Vec::new();
        let total_chunks = chunks.len();
        for (idx, chunk) in chunks.into_iter().enumerate() {
            if cancel.load(Ordering::Acquire) {
                return Err("已取消字幕优化".into());
            }
            if total_chunks > 1 {
                on_status(&format!(
                    "正在校对与断句（{}/{}）…",
                    idx + 1,
                    total_chunks
                ));
            }
            let user = subtitle::build_user_prompt(&chunk, &terms);
            let imgs: Vec<String> = wave_img.clone().into_iter().collect();
            let out = if is_cloud {
                let (text_out, used_img) = rt.block_on(run_llm_call(
                    prefs,
                    credentials.clone(),
                    &system_active,
                    wave_img.as_ref().map(|_| system_text_only.as_str()),
                    &user,
                    &imgs,
                    plan.thinking,
                    cancel,
                ))?;
                if used_img {
                    vision_used = true;
                }
                text_out
            } else {
                let terms_vec: Vec<String> = prefs
                    .hotwords()
                    .take(prompt::MAX_HOTWORDS)
                    .collect();
                let (model, kind) = llm_model_for_task(prefs, Some(Task::Optimize))?;
                if kind != Model::Current {
                    return Err("字幕优化需要 SayIt Polish v2.2 模型".into());
                }
                let (head, body, tail) = prompt::subtitle_optimize_prompt(
                    &chunk,
                    &terms_vec,
                    input.width.max(12) as usize,
                    strip,
                );
                rt.block_on(async {
                    let mut client = LocalModel::open(model, cancel).await?;
                    client.generate(&chunk, &head, &body, &tail).await
                })?
            };
            append(&mut lines, &out)?;
        }
        let script = lines.join("\n");
        on_status("正在按逐字时间戳对齐字幕…");
        let [(exact, _), _] = crate::application::align_with_typography(
            &timing_track,
            &timing_words,
            &timing_text,
            &script,
            input.width,
            input.typography.as_ref(),
        )?;
        cues = exact;
        stage1_source_words = timing_words;
        used_model_alignment = true;
    }

    // 阶段 2：20ms 音频波形起音/尾音边界贴合
    let mut timeline_refined = 0usize;
    if plan.timeline && !input.peaks.is_empty() && input.duration_ms > 0 {
        if cancel.load(Ordering::Acquire) {
            return Err("已取消字幕优化".into());
        }
        on_status("正在按 20ms 波形贴合时间轴…");
        timeline_refined = crate::application::subtitle_lines::snap_cues_to_waveform(
            &mut cues,
            &input.peaks,
            input.duration_ms,
            input.offset_ms,
        );
    }

    // 阶段 3：字幕阅读节奏与时长规范
    let mut pacing_adjusted = 0usize;
    if plan.pacing {
        if cancel.load(Ordering::Acquire) {
            return Err("已取消字幕优化".into());
        }
        on_status("正在规范字幕时长与阅读节奏…");
        pacing_adjusted =
            crate::application::subtitle_lines::normalize_cue_pacing(&mut cues, input.duration_ms);
    }

    // 在进入双语翻译前同步逐字时间：重断句以及仅做波形精修/节奏规范后均保持与新字幕起止一致。
    let rebuilt_words = if used_model_alignment {
        let rebuilt =
            crate::application::subtitle_lines::rebuild_cue_words(&stage1_source_words, &cues);
        Some(if rebuilt.iter().any(|v| !v.is_empty()) {
            rebuilt
        } else {
            Vec::new()
        })
    } else if (timeline_refined > 0 || pacing_adjusted > 0)
        && input.words.iter().any(|v| !v.is_empty())
    {
        let sync_cues: Vec<Cue> = if cues.iter().any(|c| c.text.contains('\u{2028}')) {
            cues.iter()
                .map(|c| Cue {
                    text: extract_original_from_cue_text(&c.text, input.bilingual_layout),
                    ..c.clone()
                })
                .collect()
        } else {
            cues.clone()
        };
        let rebuilt =
            crate::application::subtitle_lines::rebuild_cue_words(&input.words, &sync_cues);
        Some(if rebuilt.iter().any(|v| !v.is_empty()) {
            rebuilt
        } else {
            Vec::new()
        })
    } else {
        None
    };

    // 阶段 4：上下文批量字幕翻译（支持双语对照与仅译文）
    let mut translated = false;
    let mut warning = None;
    if plan.translate {
        if cancel.load(Ordering::Acquire) {
            return Err("已取消字幕优化".into());
        }
        let has_prior_changes =
            used_model_alignment || timeline_refined > 0 || pacing_adjusted > 0;
        let lang_label = optimize_target_lang_label(&plan.target_lang);
        on_status(&format!("正在翻译字幕为{lang_label}…"));
        let prev_layout = if used_model_alignment {
            None
        } else {
            input.bilingual_layout
        };
        let originals: Vec<String> = cues
            .iter()
            .map(|c| extract_original_from_cue_text(&c.text, prev_layout))
            .collect();
        let rt = local_runtime()?;
        let mut all_trans = Vec::with_capacity(originals.len());
        let batch_size = budget.translate_batch;
        let total_batches = originals.len().div_ceil(batch_size);
        let mut batch_failed: Option<String> = None;
        for (bi, slice) in originals.chunks(batch_size).enumerate() {
            if cancel.load(Ordering::Acquire) {
                return Err("已取消字幕优化".into());
            }
            if total_batches > 1 {
                on_status(&format!(
                    "正在翻译字幕为{lang_label}（{}/{}）…",
                    bi + 1,
                    total_batches
                ));
            }
            let (sys, usr) = subtitle::build_translation_prompts(lang_label, slice);
            let out = match rt.block_on(run_llm_call(
                prefs,
                credentials.clone(),
                &sys,
                None,
                &usr,
                &[],
                plan.thinking,
                cancel,
            )) {
                Ok((text_out, _)) => text_out,
                Err(err) => {
                    if cancel.load(Ordering::Acquire) {
                        return Err("已取消字幕优化".into());
                    }
                    batch_failed = Some(handle_translation_stage_failure(has_prior_changes, &err)?);
                    break;
                }
            };
            let Some(parsed) = subtitle::parse_numbered_translations(&out, slice.len()) else {
                batch_failed = Some(handle_translation_stage_failure(
                    has_prior_changes,
                    "字幕翻译返回行数不匹配，请重试或更换模型",
                )?);
                break;
            };
            all_trans.extend(parsed);
        }
        if let Some(warn) = batch_failed {
            warning = Some(warn);
        } else {
            for (cue, (orig, trans)) in cues
                .iter_mut()
                .zip(originals.into_iter().zip(all_trans.into_iter()))
            {
                cue.text = match plan.bilingual {
                    BilingualLayout::OriginalTop => format!("{orig}\u{2028}{trans}"),
                    BilingualLayout::TranslationTop => format!("{trans}\u{2028}{orig}"),
                    BilingualLayout::TranslationOnly => trans,
                };
            }
            translated = true;
        }
    }

    Ok(SubtitleOptimizeOutcome {
        cues,
        words: rebuilt_words,
        timeline_refined,
        pacing_adjusted,
        translated,
        used_model_alignment,
        vision_used,
        warning,
    })
}

impl Job {
    // 兼容旧文本任务入口：使用默认校对与断句规则。
    pub(super) fn optimize(&self, text: &str) -> Result<String, String> {
        local_runtime()?.block_on(self.optimize_chunks(text))
    }
    async fn optimize_chunks(&self, text: &str) -> Result<String, String> {
        let p = &self.settings;
        let width = p.line_width() as usize;
        let strip = !p.keep_caption_punctuation;
        let terms = p.hotwords().take(prompt::MAX_HOTWORDS).collect::<Vec<_>>();
        let budget = resolve_optimize_budget(p);
        let chunks = subtitle::split_transcript_chunks_with_limit(
            text,
            budget.single_limit_chars,
            budget.target_chars,
        );
        if chunks.is_empty() {
            return Err("转写内容为空，无法优化字幕".into());
        }
        self.send(Event::Status("正在优化字幕…"))?;
        let mut lines = Vec::new();
        if p.uses_service(Task::Optimize) {
            let system = subtitle::build_system_prompt(width, strip);
            let terms = terms.join("、");
            for chunk in chunks {
                let user = subtitle::build_user_prompt(&chunk, &terms);
                let (out, _) = run_llm_call(
                    p,
                    self.credentials.clone(),
                    &system,
                    None,
                    &user,
                    &[],
                    services::Thinking::High,
                    &self.cancel,
                )
                .await?;
                append(&mut lines, &out)?;
            }
        } else {
            let (model, kind) = llm_model_for_task(p, Some(Task::Optimize))?;
            if kind != Model::Current {
                return Err("字幕优化需要 SayIt Polish v2.2 模型".into());
            }
            let mut client = LocalModel::open(model, &self.cancel).await?;
            for chunk in chunks {
                let (head, body, tail) =
                    prompt::subtitle_optimize_prompt(&chunk, &terms, width, strip);
                let output = client.generate(&chunk, &head, &body, &tail).await?;
                append(&mut lines, &output)?;
            }
        }
        Ok(lines.join("\n"))
    }
}

fn append(lines: &mut Vec<String>, output: &str) -> Result<(), String> {
    let chunk = subtitle::parse_subtitle_lines(output);
    if chunk.is_empty() {
        return Err("AI 未返回有效字幕内容，请重试或更换模型".into());
    }
    lines.extend(chunk);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_waveform_overview_png_produces_valid_data_url() {
        let peaks = vec![0.02, 0.4, 0.8, 0.5, 0.01, 0.02, 0.7, 0.9, 0.3, 0.01];
        let cues = vec![Cue {
            start: 100,
            end: 500,
            text: "hello".into(),
            speaker: None,
        }];
        let url = render_waveform_overview_png(&peaks, &cues, 1000).expect("waveform png");
        assert!(url.starts_with("data:image/png;base64,"));
        assert!(url.len() > 200);
    }

    #[test]
    fn subtitle_optimize_plan_all_selected_and_needs_llm() {
        let mut plan = SubtitleOptimizePlan::default();
        assert_eq!(plan.selected_count(), 3);
        assert_eq!(plan.thinking, services::Thinking::High);
        assert!(plan.needs_llm());
        plan.set_all(false);
        plan.timeline = true;
        plan.pacing = true;
        assert!(!plan.needs_llm());
        plan.set_all(true);
        assert!(plan.all_selected());
        assert_eq!(plan.selected_count(), 6);
    }

    #[test]
    fn cloud_chunking_scales_automatically_with_sdk_model_context_and_output_limits() {
        // DeepSeek V4.1 Flash（1M 上下文 / 384K 输出）及其聚合前缀/日期快照别名均自动解锁超大单批上限。
        let ds_limits = crate::provider::llm_model_limits("deepseek/deepseek-v4.1-flash")
            .expect("deepseek limits from sdk");
        assert_eq!(ds_limits.context_window, Some(1_000_000));
        assert_eq!(ds_limits.max_output_tokens, Some(384_000));
        let ds_budget = budget_from_limits(ds_limits.context_window, ds_limits.max_output_tokens);
        assert_eq!(ds_budget.single_limit_chars, 240_000);
        assert_eq!(ds_budget.translate_batch, 4_000);

        // Gemini 3.8 Flash（1M 上下文 / 64K 输出）自动按最大输出 1/2 约束，防止输出截断。
        let gem_limits = crate::provider::llm_model_limits("gemini-3.8-flash")
            .expect("gemini limits from sdk");
        let gem_budget = budget_from_limits(gem_limits.context_window, gem_limits.max_output_tokens);
        assert_eq!(gem_budget.single_limit_chars, 40_960);
        assert_eq!(gem_budget.translate_batch, 819);

        // 目录未登记 max_output_tokens 时，按保守 8K 输出计算预算（即使已知上下文窗口）。
        let fallback = budget_from_limits(None, None);
        assert_eq!(fallback.max_output_tokens, 8_192);
        assert_eq!(fallback.single_limit_chars, 5_120);
        assert_eq!(fallback.translate_batch, 102);

        let ctx_only = budget_from_limits(Some(128_000), None);
        assert_eq!(ctx_only.max_output_tokens, 8_192);
        assert_eq!(ctx_only.single_limit_chars, 5_120);
        assert_eq!(ctx_only.translate_batch, 102);

        let small_out = budget_from_limits(Some(128_000), Some(4_096));
        assert_eq!(small_out.single_limit_chars, 2_560);
        assert_eq!(small_out.translate_batch, 60);

        // 3000 字字幕在云端仅 1 批，在本地小模型仍安全分多批。
        let sentence = "这是一段用于测试云端大模型上下文分块上限的字幕语句。";
        let medium = sentence.repeat(120);
        let cloud_chunks = subtitle::split_transcript_chunks_with_limit(
            &medium,
            ds_budget.single_limit_chars,
            ds_budget.target_chars,
        );
        let local_chunks = subtitle::split_transcript_chunks(&medium);
        assert_eq!(cloud_chunks.len(), 1);
        assert!(local_chunks.len() > 2);
    }

    #[test]
    fn vision_fallback_triggers_only_for_payload_4xx_and_single_chunk() {
        assert!(is_vision_input_rejection("模型请求失败（HTTP 400）"));
        assert!(is_vision_input_rejection("模型请求失败（HTTP 413）"));
        assert!(is_vision_input_rejection("模型请求失败（HTTP 415）"));
        assert!(is_vision_input_rejection("模型请求失败（HTTP 422）"));
        assert!(!is_vision_input_rejection("模型请求失败（HTTP 401）"));
        assert!(!is_vision_input_rejection("模型请求失败（HTTP 403）"));
        assert!(!is_vision_input_rejection("模型请求失败（HTTP 408）"));
        assert!(!is_vision_input_rejection("模型请求失败（HTTP 429）"));
        assert!(!is_vision_input_rejection("模型请求失败（HTTP 500）"));
        assert!(!is_vision_input_rejection("模型响应超时"));

        let mut plan = SubtitleOptimizePlan::default();
        plan.timeline = true;
        plan.vision_check = true;
        assert!(should_attach_waveform_vision(&plan, 1, true));
        assert!(!should_attach_waveform_vision(&plan, 2, true));
        assert!(!should_attach_waveform_vision(&plan, 1, false));
    }

    #[test]
    fn bilingual_retranslate_extracts_true_original_and_preserves_prior_work_on_mismatch() {
        let top_orig = "你好世界\u{2028}Hello world";
        let top_trans = "Hello world\u{2028}你好世界";
        assert_eq!(
            extract_original_from_cue_text(top_orig, Some(BilingualLayout::OriginalTop)),
            "你好世界"
        );
        assert_eq!(
            extract_original_from_cue_text(top_trans, Some(BilingualLayout::TranslationTop)),
            "你好世界"
        );
        assert_eq!(
            extract_original_from_cue_text("纯单语字幕", Some(BilingualLayout::TranslationTop)),
            "纯单语字幕"
        );

        let warn = handle_translation_stage_failure(true, "字幕翻译返回行数不匹配").unwrap();
        assert!(warn.contains("字幕翻译未完成"));
        assert!(warn.contains("已保留"));
        assert!(handle_translation_stage_failure(false, "字幕翻译返回行数不匹配").is_err());
    }

    #[test]
    fn local_model_plan_disables_cloud_only_options() {
        let mut plan = SubtitleOptimizePlan::default();
        plan.set_all(true);
        plan.vision_check = true;
        assert_eq!(plan.selected_count_for(true), 6);
        assert_eq!(plan.selected_count_for(false), 3);
        assert!(plan.all_selected_for(false));

        let local = plan.for_model(false);
        assert!(local.proofread && local.timeline && local.pacing);
        assert!(!local.translate && !local.fillers && !local.punctuation && !local.vision_check);

        plan.set_all_for(false, false);
        assert_eq!(plan.selected_count_for(false), 0);
        // 切换本地全选/取消全选不抹掉云端选项记忆
        assert!(plan.translate);
    }

    #[test]
    fn timeline_and_pacing_only_optimize_syncs_words_and_keeps_real_pauses() {
        let cue = |start, end, text: &str| Cue {
            start,
            end,
            text: text.into(),
            speaker: None,
        };
        // 20ms 一桶，共 150 桶（3000ms），第一句人声集中在 400..1200ms
        let mut peaks = vec![0.005f32; 150];
        for p in &mut peaks[20..60] {
            *p = 0.65;
        }
        let mut plan = SubtitleOptimizePlan::default();
        plan.set_all(false);
        plan.timeline = true;
        plan.pacing = true;

        let track = vec![cue(260, 1380, "测试字幕"), cue(1500, 1900, "短句")];
        let words = vec![
            vec![
                cue(280, 420, "测"),
                cue(420, 520, "试"),
                cue(880, 1020, "字"),
                cue(1020, 1350, "幕"),
            ],
            Vec::new(),
        ];
        let input = SubtitleOptimizeInput {
            plan,
            track: track.clone(),
            words,
            raw_file_finals: Vec::new(),
            edited_text: "测试字幕\n短句".into(),
            user_edited: false,
            use_raw_timing: false,
            bilingual_layout: None,
            peaks,
            duration_ms: 3000,
            offset_ms: 0,
            width: 22,
            typography: None,
        };
        let cancel = Arc::new(crate::cancellation::CancellationFlag::new(false));
        let outcome =
            run_subtitle_optimize_pipeline(&Preferences::default(), None, input, &cancel, |_| {})
                .unwrap();
        assert_eq!(outcome.timeline_refined, 1);
        assert_eq!(outcome.pacing_adjusted, 1);
        let synced = outcome.words.expect("refinement must sync words");
        assert_eq!(synced.len(), 2);
        let c0 = &outcome.cues[0];
        assert!(synced[0]
            .iter()
            .all(|w| w.start >= c0.start && w.end <= c0.end));
        assert_eq!((synced[0][1].end, synced[0][2].start), (520, 880));
        assert!(synced[1].is_empty());
    }
}
