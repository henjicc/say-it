#[path = "../../src-tauri/src/providers/credential_vault.rs"]
mod credential_vault;
pub(crate) use credential_vault::write_private_file_atomically;

use super::*;
use application::{Preferences, Service};
use credential_vault::LocalCredentialVault;
use engine::Task;
use reqwest::Url;
use std::path::PathBuf;
use zeroize::Zeroizing;

// 先检查普通偏好的存储容量，密钥操作失败时恢复原有服务清单。
fn change_service(
    s: Studio,
    next: Preferences,
    update: impl FnOnce(&LocalCredentialVault) -> Result<(), String>,
) -> Result<(), String> {
    if !s.can_save {
        return Err("偏好不可保存，未更改凭据".into());
    }
    let vault = LocalCredentialVault::open(directory().ok_or("无法定位测试版凭据目录")?)?;
    crate::settings::save(&next)?;
    if let Err(error) = update(&vault) {
        crate::settings::save(&s.prefs.get_untracked())
            .map_err(|e| format!("{error}，恢复服务列表失败：{e}"))?;
        return Err(error);
    }
    s.prefs.set(next);
    Ok(())
}

fn endpoint(value: &str) -> Result<Url, String> {
    let mut url = Url::parse(value.trim()).map_err(|_| "请填写完整的服务地址")?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("地址中不能包含账号、密码、查询参数或片段".into());
    }
    let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
    if !(url.scheme() == "https" || local && url.scheme() == "http") || url.host().is_none() {
        return Err("远程服务必须使用 HTTPS".into());
    }
    if url.path().ends_with("/chat/completions/") {
        url.path_segments_mut()
            .map_err(|_| "服务地址不正确")?
            .pop_if_empty();
    }
    if !url.path().ends_with("/chat/completions") {
        url.path_segments_mut()
            .map_err(|_| "服务地址不正确")?
            .pop_if_empty()
            .extend(["chat", "completions"]);
    }
    Ok(url)
}

pub fn directory() -> Option<PathBuf> {
    nsh_core::element::data_dir().map(|v| v.join("credentials"))
}

impl Service {
    fn account(&self) -> String {
        // 密钥与保存时的请求目标绑定，更改普通偏好中的地址不能重定向凭据。
        format!("{}:{}:{}", self.id.len(), self.id, self.endpoint)
    }
    pub fn title(&self) -> String {
        let host = Url::parse(&self.endpoint)
            .ok()
            .and_then(|v| v.host_str().map(str::to_owned))
            .unwrap_or_default();
        format!("{} · {}", self.model, host)
    }
}

pub const DEFAULT_MODEL: &str = "默认大模型";
pub const FOLLOW: &str = "跟随默认大模型";
impl Preferences {
    pub fn default_service(&self) -> Option<&Service> {
        let id = self.routes.get(DEFAULT_MODEL)?;
        self.services.iter().find(|s| s.id == *id)
    }
    pub fn service(&self, task: Task) -> Option<&Service> {
        let id = self.routes.get(task.usage())?;
        if id == FOLLOW {
            return self.default_service();
        }
        self.services.iter().find(|v| &v.id == id)
    }
}

pub async fn request(
    service: &Service,
    dir: Option<PathBuf>,
    task: Task,
    text: &str,
    command: &str,
    p: &Preferences,
) -> Result<String, String> {
    let system = match task {
        Task::Ask | Task::Edit | Task::Translate => p.assistant.system(task, command),
        Task::Summary => format!(
            "将录音转写内容整理为{}，仅使用原文提供的信息。",
            ["会议纪要", "简报", "待办事项"][p.summary_style]
        ),
        Task::Polish => format!(
            "整理口述文字，纠正改口、补全标点，整理程度为{}，仅输出整理结果。",
            ["标准", "轻度", "深度"][p.level]
        ),
    };
    complete(service, dir, &system, text).await
}

pub async fn complete(
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
) -> Result<String, String> {
    let url = endpoint(&service.endpoint)?;
    let vault = LocalCredentialVault::open(dir.ok_or("无法定位测试版凭据目录")?)?;
    let key = Zeroizing::new(vault.get(&service.account())?.ok_or("请重新填写 API Key")?);
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .map_err(|_| "无法初始化模型服务")?;
    let mut response=client.post(url).bearer_auth(key.as_str()).json(&serde_json::json!({
        "model":service.model,"messages":[{"role":"system","content":system},{"role":"user","content":text}]
    })).send().await.map_err(|e|if e.is_timeout(){"模型响应超时"}else{"连接模型服务失败，请检查服务地址"})?;
    if !response.status().is_success() {
        return Err(format!(
            "模型请求失败（HTTP {}）",
            response.status().as_u16()
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "模型响应中断")? {
        if bytes.len() + chunk.len() > 4 * 1024 * 1024 {
            return Err("模型返回内容过长".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "服务返回的内容格式不正确")?;
    value["choices"][0]["message"]["content"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .ok_or("模型未返回文本".into())
}

pub fn form(s: Studio) -> View {
    let addr = signal(String::new());
    let model = signal(String::new());
    let secret = signal(String::new());
    let error = signal(String::new());
    let t = theme();
    let save = move || -> Result<(), String> {
        let url = endpoint(&addr.get_untracked())?;
        let model = model.get_untracked().trim().to_owned();
        let key = Zeroizing::new(secret.get_untracked());
        if model.is_empty() || key.trim().is_empty() {
            return Err("请填写模型 ID 和 API Key".into());
        }
        let mut service = Service {
            id: uuid::Uuid::new_v4().to_string(),
            endpoint: url.into(),
            model,
        };
        if let Some(existing) = s.prefs.with_untracked(|p| {
            p.services
                .iter()
                .find(|v| v.title() == service.title())
                .cloned()
        }) {
            if existing.endpoint != service.endpoint {
                return Err("同名模型已使用其他服务路径".into());
            }
            service.id = existing.id;
        }
        let mut next = s.prefs.get_untracked();
        let account = service.account();
        if !next.services.contains(&service) {
            next.services.push(service)
        }
        change_service(s, next, |vault| vault.write_verified(&account, key.trim()))?;
        secret.set(String::new());
        s.modal.set(None);
        Ok(())
    };
    view()
        .gap(px(10.))
        .child(line("服务地址 · OpenAI 兼容", 13., t.fg))
        .child(editor(
            "服务地址",
            "https://example.com/v1/",
            34.,
            move || addr.get(),
            move |v| addr.set(v.into()),
        ))
        .child(line("模型 ID", 13., t.fg))
        .child(editor(
            "模型 ID",
            "输入模型 ID",
            34.,
            move || model.get(),
            move |v| model.set(v.into()),
        ))
        .child(line("API Key", 13., t.fg))
        .child(
            editor(
                "API Key",
                "输入 API Key",
                34.,
                move || secret.get(),
                move |v| secret.set(v.into()),
            )
            .masked(true),
        )
        .child(line(
            "同一服务与模型再次保存会更新密钥。仅在手动提交时发送文本，服务商可能收费。",
            12.,
            t.muted,
        ))
        .child(
            text(move || error.get())
                .font_family(FONT)
                .text_size(px(12.))
                .text_color(rgb(RED)),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .child(button("取消", false, move || s.modal.set(None)))
                .child(
                    button("保存", true, move || {
                        if let Err(e) = save() {
                            error.set(e)
                        }
                    })
                    .disabled(move || {
                        addr.with(|v| v.trim().is_empty())
                            || model.with(|v| v.trim().is_empty())
                            || secret.with(|v| v.trim().is_empty())
                    }),
                ),
        )
}

pub fn list(s: Studio) -> View {
    view()
        .gap(px(8.))
        .child(row(
            "大模型服务",
            button("添加服务", true, move || {
                s.modal.set(Some((Page::Models, 0)))
            }),
        ))
        .child(dynamic(move || {
            view().children(
                s.prefs
                    .with(|p| p.services.clone())
                    .into_iter()
                    .map(move |service| {
                        let title = service.title();
                        let confirming = signal(false);
                        let id = service.id.clone();
                        let account = service.account();
                        let remove = move || {
                            if !confirming.get_untracked() {
                                confirming.set(true);
                                return;
                            }
                            let mut next = s.prefs.get_untracked();
                            let default = next.routes.get(DEFAULT_MODEL) == Some(&id);
                            next.routes
                                .retain(|_, v| v != &id && !(default && v == FOLLOW));
                            next.services.retain(|v| v.id != id);
                            if let Err(e) = change_service(s, next, |vault| vault.delete(&account))
                            {
                                s.message.set(e)
                            }
                        };
                        row(
                            &title,
                            view()
                                .flex_row()
                                .child(when(
                                    move || confirming.get(),
                                    move || button("取消", false, move || confirming.set(false)),
                                ))
                                .child(
                                    action("移除服务", remove).child(
                                        text(move || {
                                            if confirming.get() {
                                                "确认移除密钥"
                                            } else {
                                                "移除"
                                            }
                                        })
                                        .font_family(FONT)
                                        .text_color(rgb(RED))
                                        .text_size(px(13.)),
                                    ),
                                ),
                        )
                    }),
            )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn service_targets_require_transport_security_and_keep_credentials_separate() {
        assert_eq!(
            endpoint("https://example.com/v1/").unwrap().as_str(),
            "https://example.com/v1/chat/completions"
        );
        for bad in [
            "http://example.com",
            "https://example.com/?key=x",
            "https://user@example.com",
        ] {
            assert!(endpoint(bad).is_err())
        }
        let mut service = Service {
            id: "a".into(),
            endpoint: "https://example.com".into(),
            model: "demo".into(),
        };
        let first = service.account();
        service.endpoint = "https://example.org".into();
        assert_ne!(first, service.account());
    }

    #[test]
    fn default_service_only_applies_to_explicit_followers() {
        let mut p = Preferences::default();
        p.services.push(Service {
            id: "mock".into(),
            model: "test".into(),
            endpoint: "https://example.org".into(),
        });
        p.routes.insert(DEFAULT_MODEL.into(), "mock".into());
        p.routes.insert(Task::Ask.usage().into(), FOLLOW.into());
        assert!(p.service(Task::Polish).is_none());
        assert_eq!(p.service(Task::Ask), p.services.first());
        p.routes.remove(DEFAULT_MODEL);
        assert!(p.service(Task::Ask).is_none());
    }

    #[test]
    fn manual_polish_uses_the_chosen_service_then_applies_local_rules() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let service = Service {
            id: "mock".into(),
            endpoint: format!("http://{}/v1", listener.local_addr().unwrap()),
            model: "sample".into(),
        };
        let dir = std::env::temp_dir().join(format!("sayit-mock-{}", uuid::Uuid::new_v4()));
        LocalCredentialVault::open(dir.clone())
            .unwrap()
            .write_verified(&service.account(), "sample")
            .unwrap();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("POST /v1/chat/completions "));
            let mut authorized = false;
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                    break;
                }
                authorized |= line
                    .trim()
                    .eq_ignore_ascii_case("authorization: Bearer sample")
            }
            assert!(authorized);
            let body = r#"{"choices":[{"message":{"content":"示列"}}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let mut settings = Preferences {
            rules: true,
            substitutions: "示列 → 示例".into(),
            ..Default::default()
        };
        settings
            .routes
            .insert(Task::Polish.usage().into(), service.id.clone());
        settings.services.push(service);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let job = engine::Job {
            corrections: Vec::new(),
            page: Page::Assistant,
            source: engine::Source::Text(Task::Polish, "测试输入".into()),
            settings,
            command: String::new(),
            cue_dir: None,
            mic: Default::default(),
            credentials: Some(dir.clone()),
            stop: Default::default(),
            cancel: Default::default(),
            tx,
        };
        let result = job.run();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(result.unwrap(), "示例");
        worker.join().unwrap();
    }
}
