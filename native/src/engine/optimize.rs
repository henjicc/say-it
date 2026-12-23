use super::*;
use crate::services;

#[path = "../../../src-tauri/src/application/subtitle_optimize/prompt.rs"]
mod subtitle;

impl Job {
    // 只由编辑器主动提交。整个任务共用同一份路由和取消标记，任何分块失败都不发布半份校对稿。
    pub(super) fn optimize(&self, text: &str) -> Result<String, String> {
        local_runtime()?.block_on(self.optimize_chunks(text))
    }
    async fn optimize_chunks(&self, text: &str) -> Result<String, String> {
        let p = &self.settings;
        let width = p.line_width() as usize;
        let strip = !p.keep_caption_punctuation;
        let terms = p.hotwords().take(prompt::MAX_HOTWORDS).collect::<Vec<_>>();
        let chunks = subtitle::split_transcript_chunks(text);
        if chunks.is_empty() {
            return Err("转写内容为空，无法优化字幕".into());
        }
        self.send(Event::Status("正在优化字幕…"))?;
        let mut lines = Vec::new();
        if p.uses_service(Task::Optimize) {
            let service = p.service(Task::Optimize).ok_or("请先选择 AI 优化模型")?;
            let system = subtitle::build_system_prompt(width, strip);
            let terms = terms.join("、");
            for chunk in chunks {
                let user = subtitle::build_user_prompt(&chunk, &terms);
                let out = if service.endpoint.starts_with("plugin:") {
                    services::run_plugin_llm_text(
                        p,
                        service,
                        self.credentials.clone(),
                        &system,
                        &user,
                        "zero".into(),
                        false,
                        &self.cancel,
                    )
                    .await?
                } else if service.endpoint.starts_with("acp:") {
                    let profile = services::acp_wire_profile(p, service)?;
                    let req = cloud::wire::AcpPromptRequest {
                        profile,
                        system_prompt: system.clone(),
                        user_prompt: user,
                        images: Vec::new(),
                        history_prefix: String::new(),
                        model: service.model.clone(),
                        reasoning_effort: "zero".into(),
                        permission_mode: "noTools".into(),
                        allow_web: false,
                        workspace_dir: None,
                        resume_session_id: None,
                        resume_cwd: None,
                        resume_permission_mode: None,
                        resume_allow_web: None,
                        reuse_session_key: None,
                    };
                    let cancel = self.cancel.clone();
                    tokio::task::spawn_blocking(move || {
                        cloud::acp_prompt_stream(req, &cancel, None, |_| {})
                    })
                    .await
                    .map_err(|_| "字幕优化线程退出".to_owned())??
                    .output
                } else {
                    let response = bench::cloud_with_options(
                        service,
                        self.credentials.clone(),
                        &system,
                        &user,
                        &[],
                        services::Thinking::Off,
                        false,
                        services::bailian_workspace(p),
                        |_, _, _| {},
                    );
                    let result = tokio::select! {
                        biased;
                        _ = self.cancel.cancelled() => return Err("已取消字幕优化".into()),
                        sample = response => sample?,
                    };
                    result.output
                };
                append(&mut lines, &out)?;
            }
        } else {
            let (model, kind) = llm_model(p, p.local_model(Some(Task::Optimize)))?;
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
