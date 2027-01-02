use super::*;
use application::CaptionStyle;
use client::{ObsConnectionRequest, ObsOverlayLayoutRequest};
use obws::requests::inputs::InputId;
use serde::{Deserialize, Serialize};
use server::{
    ObsOverlayRuntime, ObsOverlaySettings, ObsOverlaySnapshot, ObsOverlayStyle, overlay_url,
};
use std::time::Duration;
use tokio::sync::oneshot;
use uuid::Uuid;

#[path = "../../src-tauri/src/obs_overlay/client.rs"]
mod client;
#[path = "../../src-tauri/src/obs_overlay/server.rs"]
mod server;

pub(crate) const PORT: u16 = crate::identity::OBS_PORT;
const TOKEN: &str = "obs:caption:token";
static ACTIVE_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(PORT);

pub(crate) fn active_port() -> u16 {
    ACTIVE_PORT.load(std::sync::atomic::Ordering::Acquire)
}
fn format_error_chain(e: &(dyn std::error::Error + 'static)) -> String {
    std::iter::successors(Some(e), |v| v.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("：")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    input: Uuid,
    scene: Uuid,
    name: String,
    size: (u32, u32),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: usize,
    host: String,
    port: u16,
    #[serde(default, alias = "local_port", alias = "server_port")]
    pub overlay_port: Option<u16>,
    canvas: [u32; 2],
    source: Option<Source>,
    pub audio_source: Option<Source>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: 0,
            host: server::default_obs_host(),
            port: server::default_obs_port(),
            overlay_port: None,
            canvas: [
                server::default_obs_canvas_width(),
                server::default_obs_canvas_height(),
            ],
            source: None,
            audio_source: None,
        }
    }
}
impl Settings {
    pub(crate) fn effective_port(&self) -> u16 {
        self.overlay_port.filter(|&p| p >= 1024).unwrap_or_else(|| {
            if crate::identity::is_isolated_data_dir() {
                57322
            } else {
                PORT
            }
        })
    }
    fn account(&self) -> String {
        format!("obs:socket:{}:{}", self.host, self.port)
    }
    fn fields(&self, token: String) -> ObsOverlaySettings {
        ObsOverlaySettings {
            token,
            port: self.effective_port(),
            obs_host: self.host.clone(),
            obs_port: self.port,
            obs_canvas_width: self.canvas[0],
            obs_canvas_height: self.canvas[1],
            interpret_audio_input_uuid: self.audio_source.as_ref().map(|v| v.input.to_string()),
            interpret_audio_scene_uuid: self.audio_source.as_ref().map(|v| v.scene.to_string()),
            interpret_audio_source_name: self.audio_source.as_ref().map(|v| v.name.clone()),
            input_uuid: self.source.as_ref().map(|v| v.input.to_string()),
            scene_uuid: self.source.as_ref().map(|v| v.scene.to_string()),
            source_name: self.source.as_ref().map(|v| v.name.clone()),
            ..Default::default()
        }
    }
}

fn read_socket_password(
    dir: Option<std::path::PathBuf>,
    socket_key: &str,
) -> Result<Option<String>, String> {
    if let Some(dir_ref) = dir.as_deref() {
        crate::services::migrate_legacy_obs_password_if_needed(dir_ref, socket_key)?;
    }
    services::credential(dir, socket_key)
}

fn token(s: Studio) -> Result<String, String> {
    if let Some(v) = services::credential(services::directory(), TOKEN)? {
        Uuid::parse_str(&v).map_err(|_| {
            if crate::identity::IS_BETA {
                "测试版字幕服务凭据无效。"
            } else {
                "本地字幕服务凭据无效。"
            }
        })?;
        return Ok(v);
    }
    let value = Uuid::new_v4().simple().to_string();
    services::save_credential(s, s.prefs.get_untracked(), TOKEN, &value)?;
    Ok(value)
}
pub(super) fn style(p: &CaptionStyle) -> ObsOverlayStyle {
    let curves = ["ease-out", "ease-in-out", "linear", "ease-in"];
    ObsOverlayStyle {
        display_mode: if p.scroll == 1 { "scroll" } else { "replace" }.into(),
        font_family: p.font.clone(),
        font_size: (1080. * p.size as f64 / 1000.).round() as u32,
        font_size_percent: p.size as f64 / 10.,
        line_count: if p.scroll == 1 { p.lines as u32 } else { 1 },
        width_percent: p.width as f64,
        text_color: format!("#{:06x}", p.ink),
        background_color: format!(
            "rgba({}, {}, {}, {:.2})",
            p.back >> 16,
            (p.back >> 8) & 255,
            p.back & 255,
            p.opacity as f32 / 100.
        ),
        rounded: p.radius as u32,
        motion_enabled: p.motion,
        motion_duration_ms: p.motion_ms as u32,
        motion_easing: curves[p.motion_curve.min(curves.len() - 1)].into(),
        fade_enabled: p.fade,
        fade_duration_ms: p.fade_ms as u32,
        fade_easing: curves[p.fade_curve.min(curves.len() - 1)].into(),
        translation_enabled: p.translate,
        translation_layout: if p.translation_only {
            "translationOnly"
        } else {
            "bilingual"
        }
        .into(),
        translation_order: if !p.source_first {
            "translationFirst"
        } else {
            "sourceFirst"
        }
        .into(),
    }
}

#[derive(Clone, Copy)]
pub struct Output {
    pub scene: Signal<usize>,
    pub scenes: Signal<Vec<String>>,
    host: Signal<String>,
    port: Signal<String>,
    password: Signal<Option<String>>,
    saved: Signal<bool>,
    pub busy: Signal<bool>,
    owner: Owner,
    token: Signal<String>,
    error: Signal<String>,
    service_error: Signal<String>,
    requested: Signal<bool>,
    retry_gen: Signal<u64>,
    connected: Signal<bool>,
    pub audio_connected: Signal<bool>,
    pub audio: Stored<Option<engine::interpreting::Bus>>,
}
impl Output {
    pub fn new(settings: Settings, preview: bool) -> Self {
        Self {
            scene: signal(0),
            scenes: signal(vec![]),
            host: signal(settings.host),
            port: signal(settings.port.to_string()),
            password: signal(None),
            saved: signal(false),
            busy: signal(false),
            owner: Owner::current(),
            token: signal(if preview {
                "example".into()
            } else {
                String::new()
            }),
            error: signal(String::new()),
            service_error: signal(String::new()),
            requested: signal(false),
            retry_gen: signal(0),
            connected: signal(false),
            audio_connected: signal(false),
            audio: stored(None),
        }
    }
    pub(crate) fn request_or_retry(self) {
        if !self.requested.get_untracked() {
            self.requested.set(true);
        } else if !self.service_error.with_untracked(String::is_empty) {
            self.service_error.set(String::new());
            self.retry_gen.update(|n| *n = n.wrapping_add(1));
        }
    }
    fn prepare(self, s: Studio) -> Result<(), String> {
        if self.token.with_untracked(|v| !v.is_empty()) {
            return Ok(());
        }
        let key = s.prefs.with_untracked(|p| p.broadcast.account());
        self.saved
            .set(read_socket_password(services::directory(), &key)?.is_some());
        self.token.set(token(s)?);
        Ok(())
    }
    pub fn can_select(self) -> bool {
        !self.busy.get() && self.scenes.with(|v| !v.is_empty())
    }
    pub fn scene_label(self) -> String {
        self.scenes
            .with(|v| v.get(self.scene.get()).cloned())
            .unwrap_or_else(|| "请先连接 OBS".into())
    }
    fn invalidate(self) {
        self.scenes.set(vec![]);
        self.error.set(String::new());
    }
    pub fn audio_url(self, s: Studio) -> String {
        let token = self.token.get();
        if token.is_empty() || self.service_error.with(|e| !e.is_empty()) {
            return String::new();
        }
        server::interpret_audio_url(&s.prefs.with(|p| p.broadcast.fields(token)))
    }
    fn url(self, s: Studio) -> String {
        let token = self.token.get();
        if token.is_empty() || self.service_error.with(|e| !e.is_empty()) {
            return String::new();
        }
        overlay_url(&s.prefs.with(|p| p.broadcast.fields(token)))
    }
}

// OBS 的常驻浏览器源需要能在切换输出后重新连接。监听器仅由输出设置或已启用的浏览器源启动。
fn serve(s: Studio) -> Result<tokio::sync::watch::Sender<ObsOverlaySnapshot>, String> {
    let o = s.broadcast;
    o.prepare(s)?;
    let settings = s
        .prefs
        .with_untracked(|p| p.broadcast.fields(o.token.get_untracked()));
    let bind_port = settings.port;
    let runtime = ObsOverlayRuntime::default();
    let app = runtime.router(&settings);
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, bind_port))
        .map_err(|e| format!("本地字幕服务无法监听端口 {bind_port}：{e}"))?;
    ACTIVE_PORT.store(bind_port, std::sync::atomic::Ordering::Release);
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let rt = engine::local_runtime()?;
    let (stop, stopped) = oneshot::channel::<()>();
    let (end, ended) = oneshot::channel();
    let worker = std::thread::Builder::new()
        .name("caption-source".into())
        .spawn(move || {
            let result = rt.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener)?;
                tokio::select! {
                    _=stopped=>Ok(()),
                    result=axum::serve(listener,app).into_future()=>result
                }
            });
            let _ = end.send(result);
        })
        .map_err(|e| e.to_string())?;
    spawn(async move {
        let err = match ended.await {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e.to_string(),
            Err(e) => e.to_string(),
        };
        o.connected.set(false);
        o.audio.replace(None);
        o.audio_connected.set(false);
        o.service_error.set(format!("本地字幕服务已中断：{err}"))
    });
    cleanup(move || {
        let _ = stop.send(());
        if worker.join().is_err() {
            eprintln!("字幕服务线程异常退出")
        }
    });
    o.audio.replace(Some(runtime.interpret_audio_tx));
    Ok(runtime.snapshot_tx)
}

pub fn route(s: Studio) -> Memo<bool> {
    let mode = computed(move || s.prefs.with(|p| p.broadcast.mode));
    let o = s.broadcast;
    let appearance = computed(move || demo::caption_style(s));
    let pending = computed(move || {
        s.prefs.with(|p| {
            let source = p.broadcast.source.as_ref()?;
            let size = dimensions(p.broadcast.canvas, &style(&appearance.get()));
            (source.size != size).then_some(size)
        })
    });
    effect(move || {
        if mode.get() != 1
            || pending.get().is_none()
            || o.busy.get()
            || o.error.with(|v| !v.is_empty())
            || !(o.connected.get() || o.can_select())
        {
            return;
        }
        set_timeout(Duration::from_millis(300), move || {
            o.send(s, Action::Resize, false)
        });
    });
    let active = computed(move || {
        s.busy.get() == Some((Page::Captions, Activity::Mic)) || s.interpreting.sync.get()
    });
    effect(move || {
        // 只要启用了 OBS 字幕模式或同传 OBS 译音路由（含已装同传插件），即随应用启动本地 OBS 服务；
        // 若此前因端口冲突失败，切回 OBS 模式或更新路由时自动重试绑定。
        let wants_obs_audio = s.prefs.with(|p| {
            p.interpret.route.obs()
                && (p.interpreters().next().is_some()
                    || p.extensions.iter().any(|ext| {
                        ext.models.iter().any(|m| m.category == "liveInterpret")
                    }))
        });
        if mode.get() == 1 || wants_obs_audio {
            o.request_or_retry();
        }
    });
    let bind_port = computed(move || s.prefs.with(|p| p.broadcast.effective_port()));
    effect(move || {
        let _retry = o.retry_gen.get();
        let _port = bind_port.get();
        if !o.requested.get() {
            return;
        }
        o.service_error.set(String::new());
        let tx = match serve(s) {
            Ok(tx) => tx,
            Err(e) => {
                o.connected.set(false);
                o.audio.replace(None);
                o.audio_connected.set(false);
                o.service_error.set(e.clone());
                s.message.set(e);
                return;
            }
        };
        let monitor = tx.clone();
        set_interval(Duration::from_millis(250), move || {
            let audio = o
                .audio
                .with(|bus| bus.as_ref().is_some_and(|a| a.receiver_count() > 0));
            if o.audio_connected.get_untracked() != audio {
                o.audio_connected.set(audio)
            }
            let live = monitor.receiver_count() > 0;
            if o.connected.get_untracked() != live {
                o.connected.set(live)
            }
        });
        effect(move || {
            if mode.get() != 1 {
                tx.send_replace(ObsOverlaySnapshot::default());
                return;
            }
            let tx = tx.clone();
            stream(s, active, move |original_text, translation_text| {
                tx.send_replace(ObsOverlaySnapshot {
                    original_text,
                    translation_text,
                    style: style(&appearance.get()),
                });
            });
        });
    });
    #[cfg(windows)]
    effect(move || {
        if mode.get() != 2 {
            return;
        }
        crate::texture::start(appearance);
        // 直播实时字幕推送。
        stream(s, active, move |original, translation| {
            if active.get_untracked() || !s.floating.get_untracked() {
                crate::texture::publish(original, translation, &appearance.get());
            }
        });
        // Spout2 样式预览：未处于实时字幕运行态且开启预览时，按 4 句确定性时间轴向 Spout2 输出。
        let spout_preview_on = computed(move || {
            !s.exiting.get() && mode.get() == 2 && s.floating.get() && !active.get()
        });
        let spout_gen = stored(0u64);
        effect(move || {
            let on = spout_preview_on.get();
            let epoch = spout_gen.get().wrapping_add(1);
            spout_gen.replace(epoch);
            if !on {
                if !active.get_untracked() {
                    crate::texture::publish(String::new(), String::new(), &appearance.get_untracked());
                }
                return;
            }
            spawn(async move {
                let start = std::time::Instant::now();
                let mut last: Option<(String, String)> = None;
                loop {
                    if spout_gen.get() != epoch || s.exiting.get() || !spout_preview_on.get_untracked() {
                        break;
                    }
                    let style = appearance.get_untracked();
                    let (filter, locale) = s.prefs.with_untracked(|p| {
                        (p.subtitle_filter.clone(), crate::i18n::resolve(&p.ui_locale))
                    });
                    let frame = demo::subtitle_preview_frame_at(
                        start.elapsed().as_millis() as u64,
                        &style,
                        &filter,
                        locale,
                    );
                    if last.as_ref() != Some(&frame) {
                        crate::texture::publish(frame.0.clone(), frame.1.clone(), &style);
                        last = Some(frame);
                    }
                    timer(Duration::from_millis(26)).await;
                }
            });
        });
    });
    // OBS 浏览器源刷新时会短暂断开 WebSocket，延迟 2 秒再回落桌面浮窗，避免闪屏。
    let debounced_connected = signal(o.connected.get_untracked());
    let debounce_gen = stored(0u64);
    effect(move || {
        let now_connected = o.connected.get();
        let next_gen = debounce_gen.get().wrapping_add(1);
        debounce_gen.replace(next_gen);
        if now_connected {
            debounced_connected.set(true);
        } else {
            spawn(async move {
                timer(Duration::from_secs(2)).await;
                if debounce_gen.get() == next_gen && !o.connected.get_untracked() {
                    debounced_connected.set(false);
                }
            });
        }
    });
    let live_active = computed(move || {
        s.busy.get() == Some((Page::Captions, Activity::Mic)) || s.interpreting.sync.get()
    });
    computed(move || {
        s.floating.get()
            && match mode.get() {
                1 => !live_active.get() || !debounced_connected.get(),
                2 => !cfg!(windows),
                _ => true,
            }
    })
}

fn stream(s: Studio, active: Memo<bool>, send: impl Fn(String, String) + 'static) {
    let send = std::rc::Rc::new(send);
    effect(move || {
        // 严禁把本地样式预览样本推入 OBS / Spout2 直播画面（对齐主分支 subtitles/preview.rs:45）。
        let phrase = if s.floating.get() && active.get() {
            Some([s.live_caption, s.translated])
        } else {
            None
        };
        let send = send.clone();
        effect(move || {
            let [original, translation] =
                phrase.map(|v| v.map(|line| line.get())).unwrap_or_default();
            send(original, translation)
        });
    })
}
#[derive(Clone, Copy, PartialEq)]
enum Action {
    Connect,
    Install,
    Remove,
    Resize,
}

struct Request {
    action: Action,
    audio: bool,
    reuse_password: bool,
    directory: Option<std::path::PathBuf>,
    next: Settings,
    password: Option<String>,
    token: String,
    scene: String,
    style: ObsOverlayStyle,
}
struct Reply {
    next: Settings,
    password: Option<String>,
    scenes: Option<Vec<String>>,
    notice: String,
}
fn dimensions(canvas: [u32; 2], p: &ObsOverlayStyle) -> (u32, u32) {
    client::overlay_source_dimensions(
        canvas[0],
        canvas[1],
        &ObsOverlayLayoutRequest {
            display_mode: p.display_mode.clone(),
            width_percent: p.width_percent,
            font_size_percent: p.font_size_percent,
            line_count: p.line_count,
            translation_enabled: p.translation_enabled,
            translation_layout: p.translation_layout.clone(),
        },
    )
}
fn endpoint(settings: &mut Settings, host: &str, port: &str) -> Result<(), String> {
    let host = host.trim();
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return Err("请填写 IP 地址或主机名。".into());
    }
    let port = port
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|v| *v != 0)
        .ok_or("端口必须在 1 到 65535 之间。")?;
    let changed = settings.host != host || settings.port != port;
    settings.host = host.to_owned();
    settings.port = port;
    if changed {
        settings.source = None;
        settings.audio_source = None;
    }
    Ok(())
}

fn owns_url(url: &str, settings: &ObsOverlaySettings, audio: bool) -> bool {
    let expected = if audio {
        server::interpret_audio_url(settings)
    } else {
        overlay_url(settings)
    };
    !settings.token.is_empty() && url.split('&').next() == expected.split('&').next()
}

fn source_id(v: Option<String>) -> Result<Uuid, String> {
    v.and_then(|id| id.parse::<Uuid>().ok())
        .ok_or_else(|| "OBS 返回的来源编号无效".into())
}
impl Request {
    async fn execute(mut self) -> Result<Reply, String> {
        let mut settings = self.next.fields(self.token);
        let auth = ObsConnectionRequest {
            host: self.next.host.clone(),
            port: self.next.port,
            password: match &self.password {
                Some(v) => Some(v.clone()),
                None if self.reuse_password => {
                    read_socket_password(self.directory, &self.next.account())?
                }
                None => None,
            },
        };
        let mut scenes = None;
        let notice = if self.action == Action::Connect {
            let status = client::inspect(&auth).await?;
            if !status.browser_source_available {
                return Err("OBS 已连接，但未检测到 Browser Source，无法自动安装字幕源。".into());
            }
            self.next.canvas = [status.canvas_width, status.canvas_height];
            scenes = Some(status.scenes.into_iter().map(|s| s.name).collect());
            format!("已连接 OBS {}", status.obs_version)
        } else {
            let conn = client::connect(&auth).await?;
            let mut present = false;
            let selected = if self.audio {
                &mut self.next.audio_source
            } else {
                &mut self.next.source
            };
            if let Some(source) = &*selected {
                let inputs = conn.inputs().list(None).await.map_err(client::obs_error)?;
                if let Some(input) = inputs.iter().find(|v| v.id.uuid == source.input) {
                    let current = conn
                        .inputs()
                        .settings::<serde_json::Value>(InputId::Uuid(source.input))
                        .await
                        .map_err(client::obs_error)?;
                    if current.kind != client::OBS_BROWSER_SOURCE_KIND
                        || !current.settings["url"]
                            .as_str()
                            .is_some_and(|v| owns_url(v, &settings, self.audio))
                    {
                        if self.action == Action::Remove {
                            *selected = None;
                            return Ok(Reply {
                                next: self.next,
                                password: None,
                                scenes: None,
                                notice: "来源已被更换，仅解除关联，未修改 OBS。".into(),
                            });
                        }
                        return Err("该来源已被更换，未修改 OBS。确认卸载可解除本地关联。".into());
                    }
                    present = true;
                    if self.audio {
                        settings.interpret_audio_source_name = Some(input.id.name.clone())
                    } else {
                        settings.source_name = Some(input.id.name.clone())
                    }
                }
            }
            if self.action == Action::Remove {
                if present {
                    if self.audio {
                        settings.input_uuid = settings.interpret_audio_input_uuid.take()
                    }
                    client::remove(&conn, &mut settings).await?
                }
                *selected = None;
                if self.audio {
                    "已移除译音源".into()
                } else {
                    "已卸载字幕源".into()
                }
            } else if self.audio {
                if self.scene.trim().is_empty() {
                    return Err("请选择目标场景".into());
                }
                let url = server::interpret_audio_url(&settings);
                client::install_audio(
                    &conn,
                    self.scene.trim(),
                    &mut settings,
                    &url,
                    crate::identity::OBS_INTERPRET_AUDIO_SOURCE,
                )
                .await?;
                *selected = Some(Source {
                    size: (1, 1),
                    input: source_id(settings.interpret_audio_input_uuid)?,
                    scene: source_id(settings.interpret_audio_scene_uuid)?,
                    name: settings
                        .interpret_audio_source_name
                        .ok_or("译音源名称为空")?,
                });
                "已将同声传译音频源添加到 OBS".into()
            } else {
                let video = conn
                    .config()
                    .video_settings()
                    .await
                    .map_err(client::obs_error)?;
                self.next.canvas = [video.base_width, video.base_height];
                let (source_width, source_height) = dimensions(self.next.canvas, &self.style);
                if self.action == Action::Resize {
                    let Some(source) = self.next.source.as_ref().filter(|_| present) else {
                        return Err("字幕源不存在，请重新安装。".into());
                    };
                    let values = client::browser_source_settings(
                        &overlay_url(&self.next.fields(settings.token)),
                        source_width,
                        source_height,
                    );
                    conn.inputs()
                        .set_settings(obws::requests::inputs::SetSettings {
                            input: InputId::Uuid(source.input),
                            settings: &values,
                            overlay: Some(true),
                        })
                        .await
                        .map_err(client::obs_error)?;
                    if let Some(source) = &mut self.next.source {
                        source.size = (source_width, source_height)
                    }
                    String::new()
                } else {
                    let request = client::ObsInstallRequest {
                        connection: auth,
                        scene_name: self.scene,
                        source_width,
                        source_height,
                    };
                    client::install(
                        &conn,
                        &request,
                        &mut settings,
                        crate::identity::OBS_CAPTION_SOURCE,
                    )
                        .await?;

                    self.next.source = Some(Source {
                        size: (source_width, source_height),
                        input: source_id(settings.input_uuid)?,
                        scene: source_id(settings.scene_uuid)?,
                        name: settings.source_name.ok_or("字幕源名称为空")?,
                    });
                    self.next.canvas = [settings.obs_canvas_width, settings.obs_canvas_height];
                    "字幕源已放到画布底部".into()
                }
            }
        };
        Ok(Reply {
            next: self.next,
            password: self.password,
            scenes,
            notice,
        })
    }
}

impl Output {
    fn send(self, s: Studio, action: Action, audio: bool) {
        if s.preview || self.busy.get_untracked() {
            return;
        }
        if !s.can_save.get_untracked() {
            self.error.set("偏好不可保存，无法更改 OBS 配置。".into());
            return;
        }
        let mut next = s.prefs.with_untracked(|p| p.broadcast.clone());
        if action != Action::Resize
            && let Err(err) = endpoint(
                &mut next,
                &self.host.get_untracked(),
                &self.port.get_untracked(),
            )
        {
            self.error.set(err);
            return;
        }
        let changed = next.account() != s.prefs.with_untracked(|p| p.broadcast.account());
        let request = Request {
            next,
            action,
            audio,
            password: if action == Action::Resize {
                None
            } else {
                self.password.get_untracked()
            },
            reuse_password: !changed,
            directory: services::directory(),
            token: self.token.get_untracked(),
            scene: self.scene_label(),
            style: untracked(|| style(&demo::caption_style(s))),
        };
        if action == Action::Connect {
            self.invalidate()
        }
        self.error.set(String::new());
        self.busy.set(true);
        let (tx, rx) = oneshot::channel();
        let launch = std::thread::Builder::new()
            .name("obs-control".into())
            .spawn(move || {
                let result = engine::local_runtime().and_then(|rt| {
                    rt.block_on(async {
                        tokio::time::timeout(Duration::from_secs(15), request.execute())
                            .await
                            .map_err(|_| "OBS 操作超时，请检查连接。")?
                    })
                });
                let _ = tx.send(result);
            });
        if let Err(e) = launch {
            self.busy.set(false);
            self.error.set(e.to_string());
            return;
        }
        // 切页会销毁面板，连接回执需在工作台作用域保存。
        self.owner.run(|| {
            spawn(async move {
                let result = rx
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|v| v)
                    .and_then(|reply| self.apply(s, reply));
                if let Err(e) = result {
                    self.error.set(e.clone());
                    s.message.set(e);
                } else if action == Action::Install
                    && audio
                    && s.modal.get_untracked() == Some(crate::interpret::OBS)
                {
                    s.modal.set(None);
                }
                self.busy.set(false);
                s.finish_exit();
            })
        });
    }
    fn apply(self, s: Studio, mut reply: Reply) -> Result<(), String> {
        let mut prefs = s.prefs.get_untracked();
        let changed = prefs.broadcast.account() != reply.next.account();
        reply.next.mode = prefs.broadcast.mode;
        prefs.broadcast = reply.next;
        if let Some(secret) = reply.password {
            let key = prefs.broadcast.account();
            services::save_credential(s, prefs, &key, &secret)?;
            self.saved.set(!secret.is_empty());
            self.password.set(None);
        } else {
            if changed {
                self.saved.set(false)
            }
            s.prefs.set(prefs)
        }
        if let Some(scenes) = reply.scenes {
            let label = self.scene_label();
            self.scene
                .set(scenes.iter().position(|v| *v == label).unwrap_or_default());
            self.scenes.set(scenes);
        }
        if !reply.notice.is_empty() {
            s.message.set(reply.notice)
        }
        Ok(())
    }
}

pub(super) fn copy_row(s: Studio, label: &str, read: impl Fn() -> String + Copy + 'static) -> View {
    let t = theme();
    row(
        label,
        view()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .w(px(256.))
            .child(
                editor(label, "正在启动本地服务…", 30., read, |_| {})
                    .readonly(true)
                    .font_family(MONO_FONT)
                    .text_size(px(12.))
                    .flex_1()
                    .min_w(px(0.)),
            )
            .child(
                copy_button(read, s.message)
                    .border_1()
                    .border_color(rgb(t.edge))
                    .rounded(px(6.))
                    .disabled(move || read().is_empty()),
            ),
    )
}

pub(super) fn group_header(label: &str, hint: &str, action: View) -> View {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .pt(px(26.))
        .pb(px(5.))
        .child(
            line(label, 12., theme().muted)
                .font_weight(FontWeight::MEDIUM)
                .tooltip(tip(hint).max_w(px(320.))),
        )
        .child(action)
}

pub fn audio_height(s: Studio) -> f32 {
    let o = s.broadcast;
    374. + (if o.scenes.with(Vec::is_empty) {
        0.
    } else {
        44.
    }) + (if !o.service_error.with(String::is_empty) {
        88.
    } else if !o.error.with(String::is_empty) {
        56.
    } else {
        0.
    })
}
pub fn audio_actions(s: Studio) -> View {
    source_actions(s, true)
}
fn source_actions(s: Studio, audio: bool) -> View {
    let o = s.broadcast;
    let installed = computed(move || {
        s.prefs.with(|p| {
            if audio {
                p.broadcast.audio_source.is_some()
            } else {
                p.broadcast.source.is_some()
            }
        })
    });
    let remove = if audio {
        "移除译音源"
    } else {
        "卸载字幕源"
    };
    view()
        .flex_row()
        .gap(px(8.))
        .child(dynamic(move || {
            if audio && !installed.get() {
                return view();
            }
            let t = theme();
            let base_bg = blend(t.surface, REC, 14);
            let hover_bg = blend(t.surface, REC, 20);
            let active_bg = blend(t.surface, REC, 26);
            let border = blend(t.surface, REC, 22);
            action(remove, move || o.send(s, Action::Remove, audio))
                .child(line(remove, 12., t.err))
                .bg(rgb(base_bg))
                .border_1()
                .border_color(rgb(border))
                .hover(move |v| v.bg(rgb(hover_bg)).border_color(rgb(border)))
                .active(move |v| v.bg(rgb(active_bg)).border_color(rgb(border)))
                .h(px(26.))
                .disabled(move || o.busy.get() || !installed.get())
        }))
        .child(dynamic(move || {
            button(
                if installed.get() {
                    if audio {
                        "更新到场景"
                    } else {
                        "更新字幕源"
                    }
                } else {
                    if audio {
                        "添加到场景"
                    } else {
                        "安装字幕源"
                    }
                },
                true,
                move || o.send(s, Action::Install, audio),
            )
            .h(px(26.))
            .disabled(move || {
                !o.can_select()
                    || o.token.with(String::is_empty)
                    || o.service_error.with(|e| !e.is_empty())
            })
        }))
}
pub fn audio_panel(s: Studio) -> View {
    browser(s, true)
}
fn browser(s: Studio, audio: bool) -> View {
    let o = s.broadcast;
    if !s.preview {
        o.request_or_retry();
    }
    let field = move |label: &'static str, value: Signal<String>, width: f32| {
        row(
            label,
            editor(
                label,
                "",
                30.,
                move || value.get(),
                move |v| {
                    value.set(v.to_owned());
                    o.invalidate();
                    o.password.set(None);
                },
            )
            .readonly(o.busy)
            .text_size(px(13.))
            .w(px(width)),
        )
    };
    let visible = signal(false);

    view()
        .gap(px(2.))
        .when(audio,|v|v.child(line("通过 OBS WebSocket 在目标场景中自动创建 1×1 透明浏览器源并勾选「通过 OBS 控制音频」，无需安装虚拟声卡。",12.5,theme().muted).line_height(nsh_core::LineHeight::Multiple(1.625)).mb(px(10.))))
        .when(!audio,|v|v.child(
            group("本地字幕服务").pt(px(30.)).pb(px(9.)).tooltip(
                tip(
                    "添加浏览器来源后，选择 OBS 输出即可显示字幕。字体、颜色和背景跟随字幕样式。",
                )
                .max_w(px(330.)),
            ),
        )
        .child(copy_row(s, "字幕源 URL", move || o.url(s))))
        .when(!audio,|v|v.child(group_header(
            "连接 OBS","安装后，字幕样式会自动同步到 OBS。",
            button("连接 OBS", false, move || o.send(s, Action::Connect,false)).disabled(o.busy),
        )))
        .child(field(if audio{"主机地址"}else{"地址"}, o.host, 256.))
        .child(field("端口", o.port, if audio{256.}else{128.}))
        .child(row(
            "密码",
            view()
                .w(px(256.))
                .relative()
                .justify_center()
                .child(
                    editor(
                        "OBS 密码",
                        move || {
                            if o.saved.get()
                                && o.password.with(Option::is_none)
                                && s.prefs.with(|p| {
                                    p.broadcast.host == o.host.get()
                                        && p.broadcast.port.to_string() == o.port.get()
                                })
                            {
                                "输入新密码可覆盖当前配置".to_owned()
                            } else {
                                "未启用认证可留空".to_owned()
                            }
                        },
                        30.,
                        move || o.password.get().unwrap_or_default(),
                        move |v| {
                            o.password.set(Some(v.into()));
                            o.invalidate()
                        },
                    )
                    .masked(move || !visible.get())
                    .readonly(o.busy)
                    .pr(px(40.))
                    .text_size(px(13.)),
                )
                .child(
                    tool(
                        "显示或隐藏密码",
                        "M2 12Q6 4 12 4T22 12Q18 20 12 20T2 12ZM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
                        move || visible.update(|v| *v = !*v),
                    )
                    .absolute()
                    .right(px(5.)),
                ),
        ))
        .when(audio,|v|v.child(row("连接状态",dynamic(move||button(if o.scenes.with(Vec::is_empty){"连接 OBS"}else{"重新连接"},false,move||o.send(s,Action::Connect,true)).disabled(o.busy).h(px(28.)).border_1().border_color(rgb(theme().edge))))))
        .child(when(move||!audio||o.scenes.with(|v|!v.is_empty()),move||picker::dropdown(s,picker::Picker::ObsScene)))
        .when(!audio,|v|v.child(row("字幕源",source_actions(s,false))))
        .child(when(move||!o.service_error.with(String::is_empty)||!o.error.with(String::is_empty),move||{
            view()
                .gap(px(6.))
                .child(
                    text(move || {
                        [o.service_error.get(), o.error.get()]
                            .into_iter()
                            .filter(|v| !v.is_empty())
                            .map(|v| crate::i18n::t(&v).into_owned())
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .text_size(px(12.))
                    .font_family(FONT)
                    .text_color(rgb(theme().err)),
                )
                .child(when(
                    move || !o.service_error.with(String::is_empty),
                    move || {
                        view().items_start().child(
                            secondary("重试启动服务", move || o.request_or_retry()).h(px(26.)),
                        )
                    },
                ))
        }))
}
pub fn panel(s: Studio) -> View {
    let mode = computed(move || s.prefs.with(|p| p.broadcast.mode));
    let names = if cfg!(windows) {
        &["桌面", "OBS 浏览器源", "OBS (Spout2)"][..]
    } else {
        &["桌面", "OBS"][..]
    };
    view().child(row("显示在",segments(names,move||mode.get(),move|i|s.prefs.update(|p|p.broadcast.mode=i)).w(px(if cfg!(windows){274.}else{116.})))
        .tooltip(tip(if cfg!(windows){"桌面显示悬浮字幕。OBS 浏览器源断连时回到桌面。Spout2 共享透明纹理，桌面始终隐藏。"}else{"选择 OBS 时通过本地网页输出，断连后回到桌面。"}).max_w(px(320.))))
        .child(dynamic(move||{
            #[cfg(windows)]
            if mode.get()==2{return crate::texture::panel(s)}
            browser(s,false)
        }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn beta_source_is_bound_to_its_loopback_port_and_exact_token() {
        let prefs = Settings::default();
        let settings = prefs.fields("sample".into());
        let url = overlay_url(&settings);
        let audio = server::interpret_audio_url(&settings);
        assert!(owns_url(&url, &settings, false));
        assert!(owns_url(&audio, &settings, true));
        assert!(!owns_url(&audio, &settings, false));
        assert!(!owns_url(&url, &settings, true));
        assert!(!owns_url(&url, &prefs.fields("sam".into()), false));
        let current_port = PORT.to_string();
        let other_port = if PORT == 57321 { "57322" } else { "57321" };
        assert!(url.contains(&format!("127.0.0.1:{current_port}")));
        assert!(!owns_url(
            &url.replace(&current_port, other_port),
            &settings,
            false
        ));
        assert!(!owns_url(
            &url.replace("127.0.0.1", "example.org"),
            &settings,
            false
        ));
        assert!(!serde_json::to_string(&prefs).unwrap().contains("sample"));
    }
    #[test]
    fn changing_endpoint_never_reuses_another_servers_password() {
        let mut target = Settings::default();
        let key = target.account();
        assert!(endpoint(&mut target, "localhost/path", "4455").is_err());
        endpoint(&mut target, "127.0.0.1", "4456").unwrap();
        assert_ne!(key, target.account());
        target.source = Some(Source {
            input: Uuid::nil(),
            scene: Uuid::nil(),
            name: "example".into(),
            size: (800, 120),
        });
        let before_key = target.account();
        endpoint(&mut target, "127.0.0.1", "4455").unwrap();
        assert_ne!(before_key, target.account());
        assert!(target.source.is_none());
    }
    #[test]
    fn caption_style_preserves_order_and_translation_only_height() {
        let mut p = CaptionStyle {
            translate: true,
            scroll: 1,
            lines: 3,
            ..Default::default()
        };
        let pair = style(&p);
        assert_eq!(pair.translation_order, "translationFirst");
        p.translation_only = true;
        let single = style(&p);
        assert_eq!(single.translation_layout, "translationOnly");
        assert!(dimensions([1920, 1080], &pair).1 > dimensions([1920, 1080], &single).1);
        assert_eq!(single.background_color, "rgba(5, 7, 10, 0.72)");
        p.motion_curve = 99;
        p.fade_curve = 99;
        let clamped = style(&p);
        assert_eq!(clamped.motion_easing, "ease-in");
        assert_eq!(clamped.fade_easing, "ease-in");
    }

    #[test]
    fn read_socket_password_promotes_formal_obs_password_once() {
        let dir = std::env::temp_dir().join(format!("sayit-obs-cred-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        services::save_credential_only(
            dir.clone(),
            "credential:v1:provider:obs-websocket:password",
            "formal-obs-secret",
        )
        .unwrap();

        let mut cfg = Settings::default();
        let initial_key = cfg.account();
        assert_eq!(
            read_socket_password(Some(dir.clone()), &initial_key).unwrap(),
            Some("formal-obs-secret".into())
        );
        // 切换不同主机后，一次性提升已删除旧未绑定键，不会泄漏给新地址
        endpoint(&mut cfg, "10.0.0.5", "4456").unwrap();
        assert_eq!(
            read_socket_password(Some(dir.clone()), &cfg.account()).unwrap(),
            None
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn effective_port_uses_persisted_overlay_port_and_falls_back_to_default() {
        let mut cfg = Settings::default();
        assert_eq!(cfg.effective_port(), PORT);
        cfg.overlay_port = Some(80);
        assert_eq!(cfg.effective_port(), PORT);
        cfg.overlay_port = Some(57388);
        assert_eq!(cfg.effective_port(), 57388);
        let settings = cfg.fields("sample-token".into());
        assert_eq!(settings.port, 57388);
        assert!(overlay_url(&settings).contains("127.0.0.1:57388"));
    }
}
