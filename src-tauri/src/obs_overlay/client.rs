use super::{format_error_chain, overlay_url, ObsOverlaySettings};
use obws::{
    common::Alignment,
    requests::{
        inputs::{Create as CreateInput, InputId, SetSettings},
        scene_items::{Position, SceneItemTransform, SetTransform},
        scenes::SceneId,
    },
    Client,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

pub(crate) const OBS_BROWSER_SOURCE_KIND: &str = "browser_source";
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ObsConnectionRequest {
    pub(crate) host: String,
    pub(crate) port: u16,
    #[serde(default)]
    pub(crate) password: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ObsInstallRequest {
    #[serde(flatten)]
    pub(crate) connection: ObsConnectionRequest,
    pub(crate) scene_name: String,
    pub(crate) source_width: u32,
    pub(crate) source_height: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ObsSceneInfo {
    pub(crate) name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ObsConnectionStatus {
    pub(crate) obs_version: String,
    pub(crate) websocket_version: String,
    pub(crate) scenes: Vec<ObsSceneInfo>,
    pub(crate) browser_source_available: bool,
    pub(crate) canvas_width: u32,
    pub(crate) canvas_height: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ObsOverlayLayoutRequest {
    pub(crate) display_mode: String,
    pub(crate) width_percent: f64,
    pub(crate) font_size_percent: f64,
    pub(crate) line_count: u32,
    pub(crate) translation_enabled: bool,
    pub(crate) translation_layout: String,
}

pub(crate) async fn inspect(request: &ObsConnectionRequest) -> Result<ObsConnectionStatus, String> {
    let client = connect(request).await?;
    let version = client.general().version().await.map_err(obs_error)?;
    if version.obs_studio_version.major < 28 {
        return Err(format!(
            "OBS {} 不支持内置 obs-websocket；请使用 OBS 28 或更新版本。",
            version.obs_studio_version
        ));
    }
    let browser_source_available = client
        .inputs()
        .list_kinds(true)
        .await
        .map_err(obs_error)?
        .iter()
        .any(|kind| kind == OBS_BROWSER_SOURCE_KIND);
    let scenes = client.scenes().list().await.map_err(obs_error)?.scenes;
    let video = client.config().video_settings().await.map_err(obs_error)?;
    let status = ObsConnectionStatus {
        obs_version: version.obs_studio_version.to_string(),
        websocket_version: version.obs_web_socket_version.to_string(),
        scenes: scenes
            .into_iter()
            .map(|scene| ObsSceneInfo {
                name: scene.id.name,
            })
            .collect(),
        browser_source_available,
        canvas_width: video.base_width,
        canvas_height: video.base_height,
    };
    Ok(status)
}
fn interpret_audio_browser_source_settings(url: &str) -> Value {
    json!({
        "url": url,
        "width": 1,
        "height": 1,
        "fps": 1,
        "reroute_audio": true,
        "shutdown": false,
        "restart_when_active": false,
        "css": "body { background-color: rgba(0, 0, 0, 0); margin: 0; overflow: hidden; }"
    })
}

pub(crate) async fn install_audio(
    client: &Client,
    scene_name: &str,
    settings: &mut ObsOverlaySettings,
    url: &str,
    base_name: &str,
) -> Result<(), String> {
    ensure_obs_support(client).await?;
    let selected_scene = client
        .scenes()
        .list()
        .await
        .map_err(obs_error)?
        .scenes
        .into_iter()
        .find(|scene| scene.id.name == scene_name)
        .ok_or_else(|| "所选 OBS 场景已不存在，请重新连接后再试。".to_string())?;
    let selected_scene_uuid = selected_scene.id.uuid;
    let browser_settings = interpret_audio_browser_source_settings(url);
    let inputs = client.inputs().list(None).await.map_err(obs_error)?;
    if let Some(input_uuid) = settings
        .interpret_audio_input_uuid
        .as_deref()
        .and_then(|value| Uuid::parse_str(value).ok())
        .filter(|uuid| inputs.iter().any(|input| input.id.uuid == *uuid))
    {
        if settings.interpret_audio_scene_uuid.as_deref()
            != Some(selected_scene_uuid.to_string().as_str())
        {
            return Err("现有同声传译音频源安装在其他场景。请先卸载后再安装到新场景。".to_string());
        }
        client
            .inputs()
            .set_settings(SetSettings {
                input: InputId::Uuid(input_uuid),
                settings: &browser_settings,
                overlay: Some(true),
            })
            .await
            .map_err(obs_error)?;
    } else {
        let source_name = unique_named_source(&inputs, base_name);
        let created = client
            .inputs()
            .create(CreateInput {
                scene: SceneId::Uuid(selected_scene_uuid),
                input: &source_name,
                kind: OBS_BROWSER_SOURCE_KIND,
                settings: Some(browser_settings),
                enabled: Some(true),
            })
            .await
            .map_err(obs_error)?;
        settings.interpret_audio_input_uuid = Some(created.input_uuid.to_string());
        settings.interpret_audio_source_name = Some(source_name);
        settings.interpret_audio_scene_uuid = Some(selected_scene_uuid.to_string());
    }
    Ok(())
}

pub(crate) async fn install(
    client: &Client,
    request: &ObsInstallRequest,
    settings: &mut ObsOverlaySettings,
    base_name: &str,
) -> Result<(), String> {
    let scene_name = request.scene_name.trim();
    if scene_name.is_empty() {
        return Err("请选择要安装字幕源的 OBS 场景。".to_string());
    }
    ensure_obs_support(client).await?;
    let selected_scene = client
        .scenes()
        .list()
        .await
        .map_err(obs_error)?
        .scenes
        .into_iter()
        .find(|scene| scene.id.name == scene_name)
        .ok_or_else(|| "所选 OBS 场景已不存在，请重新连接后再试。".to_string())?;
    let selected_scene_uuid = selected_scene.id.uuid;
    let video = client.config().video_settings().await.map_err(obs_error)?;
    settings.obs_canvas_width = video.base_width;
    settings.obs_canvas_height = video.base_height;
    let source_width = request.source_width.clamp(160, video.base_width.max(160));
    let source_height = request.source_height.clamp(72, video.base_height.max(72));
    let browser_settings =
        browser_source_settings(&overlay_url(settings), source_width, source_height);
    let inputs = client.inputs().list(None).await.map_err(obs_error)?;
    let scene_item_id;
    if let Some(input_uuid) = settings
        .input_uuid
        .as_deref()
        .and_then(|value| Uuid::parse_str(value).ok())
        .filter(|uuid| inputs.iter().any(|input| input.id.uuid == *uuid))
    {
        if settings.scene_uuid.as_deref() != Some(selected_scene_uuid.to_string().as_str()) {
            return Err(
                "现有字幕源安装在其他场景。请先卸载后再安装到新场景，避免误删用户素材。"
                    .to_string(),
            );
        }
        client
            .inputs()
            .set_settings(SetSettings {
                input: InputId::Uuid(input_uuid),
                settings: &browser_settings,
                overlay: Some(true),
            })
            .await
            .map_err(obs_error)?;
        let source_name = settings
            .source_name
            .as_deref()
            .ok_or_else(|| "已保存的 OBS 字幕源名称无效，请先卸载后重新安装。".to_string())?;
        scene_item_id = client
            .scene_items()
            .list(SceneId::Uuid(selected_scene_uuid))
            .await
            .map_err(obs_error)?
            .into_iter()
            .find(|item| item.source_name == source_name)
            .map(|item| item.id)
            .ok_or_else(|| "无法在目标场景中定位现有字幕源，请先卸载后重新安装。".to_string())?;
    } else {
        let source_name = unique_named_source(&inputs, base_name);
        let created = client
            .inputs()
            .create(CreateInput {
                scene: SceneId::Uuid(selected_scene_uuid),
                input: &source_name,
                kind: OBS_BROWSER_SOURCE_KIND,
                settings: Some(browser_settings),
                enabled: Some(true),
            })
            .await
            .map_err(obs_error)?;
        scene_item_id = created.scene_item_id;
        settings.input_uuid = Some(created.input_uuid.to_string());
        settings.source_name = Some(source_name);
        settings.scene_uuid = Some(selected_scene_uuid.to_string());
    }
    client
        .scene_items()
        .set_transform(SetTransform {
            scene: SceneId::Uuid(selected_scene_uuid),
            item_id: scene_item_id,
            transform: SceneItemTransform {
                alignment: Some(Alignment::CENTER | Alignment::BOTTOM),
                position: Some(Position {
                    x: Some(video.base_width as f32 / 2.0),
                    y: Some((video.base_height as f32 - 48.0).max(0.0)),
                }),
                ..Default::default()
            },
        })
        .await
        .map_err(obs_error)?;
    Ok(())
}
pub(crate) async fn remove(
    client: &Client,
    settings: &mut ObsOverlaySettings,
) -> Result<(), String> {
    let input_uuid = settings
        .input_uuid
        .as_deref()
        .ok_or_else(|| "没有可卸载的说吧! OBS 字幕源。".to_string())
        .and_then(|value| {
            Uuid::parse_str(value).map_err(|_| "已保存的 OBS 字幕源记录无效。".to_string())
        })?;
    let exists = client
        .inputs()
        .list(None)
        .await
        .map_err(obs_error)?
        .iter()
        .any(|input| input.id.uuid == input_uuid);
    if exists {
        client
            .inputs()
            .remove(InputId::Uuid(input_uuid))
            .await
            .map_err(obs_error)?;
    }
    settings.input_uuid = None;
    settings.scene_uuid = None;
    settings.source_name = None;
    Ok(())
}
pub(crate) async fn connect(request: &ObsConnectionRequest) -> Result<Client, String> {
    let host = request.host.trim();
    if host.is_empty() {
        return Err("OBS 地址不能为空。".to_string());
    }
    if request.port == 0 {
        return Err("OBS WebSocket 端口必须在 1 到 65535 之间。".to_string());
    }
    Client::connect(
        host,
        request.port,
        request
            .password
            .as_deref()
            .filter(|password| !password.is_empty()),
    )
    .await
    .map_err(|error| obs_connect_error(error, host, request.port))
}

pub(crate) fn obs_connect_error(error: obws::error::Error, host: &str, port: u16) -> String {
    let endpoint = format!("ws://{host}:{port}");
    let detail = format_error_chain(&error);
    let guidance = match &error {
        obws::error::Error::Connect(_) => {
            "无法建立网络连接。请确认 OBS 已启动，并在“工具 → WebSocket 服务器设置”中启用 WebSocket 服务器，且端口与此处一致。"
        }
        obws::error::Error::Timeout => {
            "连接超时。请检查地址、端口、防火墙，以及 OBS WebSocket 服务器是否已启用。"
        }
        obws::error::Error::Handshake(_) => {
            "已连接到目标端口，但 OBS WebSocket 握手失败。请检查 WebSocket 密码，并确认该端口确实属于 OBS 28 或更新版本。"
        }
        obws::error::Error::InvalidUri(_) => "地址格式无效，请填写 IP 地址或主机名，不要包含 ws://、路径或端口。",
        obws::error::Error::ObsStudioVersion(_, _)
        | obws::error::Error::ObsWebsocketVersion(_, _) => {
            "OBS 或 obs-websocket 版本不兼容，请升级到 OBS 28 或更新版本。"
        }
        _ => "连接 OBS WebSocket 时发生异常。",
    };
    format!("无法连接 OBS WebSocket（{endpoint}）。{guidance}\n技术详情：{detail}")
}

pub(crate) async fn ensure_obs_support(client: &Client) -> Result<(), String> {
    let version = client.general().version().await.map_err(obs_error)?;
    if version.obs_studio_version.major < 28 {
        return Err(format!(
            "OBS {} 不支持内置 obs-websocket；请使用 OBS 28 或更新版本。",
            version.obs_studio_version
        ));
    }
    let has_browser_source = client
        .inputs()
        .list_kinds(true)
        .await
        .map_err(obs_error)?
        .iter()
        .any(|kind| kind == OBS_BROWSER_SOURCE_KIND);
    if !has_browser_source {
        return Err("当前 OBS 未提供 Browser Source，无法安装实时字幕源。".to_string());
    }
    Ok(())
}

pub(crate) fn browser_source_settings(url: &str, width: u32, height: u32) -> Value {
    json!({
        "url": url,
        "width": width.max(1),
        "height": height.max(1),
        "fps": 30,
        "shutdown": false,
        "restart_when_active": false,
        "css": "body { background-color: rgba(0, 0, 0, 0); margin: 0; overflow: hidden; }"
    })
}

pub(crate) fn overlay_source_dimensions(
    canvas_width: u32,
    canvas_height: u32,
    request: &ObsOverlayLayoutRequest,
) -> (u32, u32) {
    let width_percent = request.width_percent.clamp(20.0, 70.0);
    let font_percent = request.font_size_percent.clamp(1.5, 6.0);
    let lines = if request.display_mode == "scroll" {
        request.line_count.clamp(1, 4)
    } else {
        1
    };
    let rows = if request.translation_enabled && request.translation_layout == "bilingual" {
        2
    } else {
        1
    };
    let font_size = canvas_height as f64 * font_percent / 100.0 * 1.8;
    let width = (canvas_width as f64 * width_percent / 100.0).round() as u32;
    let height = (font_size * 1.38 * lines as f64 * rows as f64
        + 20.0 * rows as f64
        + if rows > 1 { 10.0 } else { 0.0 })
    .ceil() as u32;
    (
        width.clamp(160, canvas_width.max(160)),
        height.clamp(72, canvas_height.max(72)),
    )
}

pub(crate) fn unique_named_source(
    inputs: &[obws::responses::inputs::Input],
    base_name: &str,
) -> String {
    let exists = |name: &str| inputs.iter().any(|input| input.id.name == name);
    if !exists(base_name) {
        return base_name.to_string();
    }
    (2..)
        .map(|index| format!("{base_name} {index}"))
        .find(|name| !exists(name))
        .unwrap_or_else(|| format!("{base_name} {}", Uuid::new_v4().simple()))
}

pub(crate) fn obs_error(error: impl std::fmt::Display) -> String {
    format!("无法连接或操作 OBS：{error}")
}
