use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub(crate) const PROTOCOL_VERSION: u32 = 1;
pub(crate) const MAX_FRAME_BYTES: usize = 65_536;

pub(crate) const ERR_OK: i32 = 0;
pub(crate) const ERR_INVALID_FRAME: i32 = 1;
pub(crate) const ERR_UNSUPPORTED_VERSION: i32 = 2;
pub(crate) const ERR_UNKNOWN_OP: i32 = 3;
pub(crate) const ERR_SESSION_NOT_FOUND: i32 = 4;
pub(crate) const ERR_IME_DISABLED: i32 = 5;
pub(crate) const ERR_PROTECTED_FIELD: i32 = 6;
pub(crate) const ERR_INTERNAL: i32 = 7;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ClientRequest {
    pub(crate) v: u32,
    pub(crate) kind: String,
    pub(crate) id: u32,
    #[serde(default)]
    pub(crate) session_id: u64,
    pub(crate) op: String,
    #[serde(default)]
    pub(crate) payload: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ServerResponse {
    pub(crate) v: u32,
    pub(crate) kind: String,
    pub(crate) id: u32,
    pub(crate) ok: bool,
    pub(crate) code: i32,
    pub(crate) error: String,
    pub(crate) data: Value,
}

impl ServerResponse {
    pub(crate) fn ok(id: u32, data: Value) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            kind: "resp".to_string(),
            id,
            ok: true,
            code: ERR_OK,
            error: String::new(),
            data,
        }
    }

    pub(crate) fn err(id: u32, code: i32, message: impl Into<String>) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            kind: "resp".to_string(),
            id,
            ok: false,
            code,
            error: message.into(),
            data: Value::Object(Default::default()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ServerPush {
    pub(crate) v: u32,
    pub(crate) kind: String,
    pub(crate) session_id: u64,
    pub(crate) op: String,
    pub(crate) payload: Value,
}

impl ServerPush {
    pub(crate) fn set_composition(session_id: u64, text: &str, cursor: i32) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            kind: "push".to_string(),
            session_id,
            op: "set_composition".to_string(),
            payload: serde_json::json!({
                "text": text,
                "cursor": cursor,
            }),
        }
    }

    pub(crate) fn commit_text(session_id: u64, text: &str) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            kind: "push".to_string(),
            session_id,
            op: "commit_text".to_string(),
            payload: serde_json::json!({
                "text": text,
            }),
        }
    }

    pub(crate) fn cancel_composition(session_id: u64) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            kind: "push".to_string(),
            session_id,
            op: "cancel_composition".to_string(),
            payload: serde_json::json!({}),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn update_status(session_id: u64, status: &ImeStatusPayload) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            kind: "push".to_string(),
            session_id,
            op: "update_status".to_string(),
            payload: serde_json::to_value(status).unwrap_or_else(|_| serde_json::json!({})),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ImeStatusPayload {
    pub(crate) ascii_mode: bool,
    pub(crate) composing: bool,
    pub(crate) disabled: bool,
    pub(crate) full_shape: bool,
    pub(crate) schema_id: String,
    pub(crate) schema_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ImeConfigPayload {
    pub(crate) inline_preedit: bool,
    pub(crate) enhanced_position: bool,
}

impl Default for ImeConfigPayload {
    fn default() -> Self {
        Self {
            inline_preedit: true,
            enhanced_position: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CandidateSource {
    #[default]
    Normal,
    ScreenHotword,
    AiReranked,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CandidatePayload {
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) comment: String,
    #[serde(default)]
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) source: CandidateSource,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct InputRect {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StartSessionPayload {
    #[serde(default)]
    pub(crate) app_name: String,
    #[serde(default)]
    pub(crate) pid: u32,
    #[serde(default)]
    pub(crate) tid: u32,
    #[serde(default)]
    pub(crate) hwnd: u64,
    #[serde(default)]
    pub(crate) is_immersive: bool,
    #[serde(default)]
    pub(crate) is_password: bool,
    #[serde(default)]
    pub(crate) arch: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FocusInPayload {
    #[serde(default)]
    pub(crate) hwnd: u64,
    #[serde(default)]
    pub(crate) pid: u32,
    #[serde(default)]
    pub(crate) tid: u32,
    #[serde(default)]
    pub(crate) is_password: bool,
    #[serde(default)]
    pub(crate) is_readonly: bool,
    #[serde(default)]
    pub(crate) is_immersive: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FocusOutPayload {
    #[serde(default)]
    pub(crate) hwnd: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UpdateInputPosPayload {
    #[serde(default)]
    pub(crate) left: i32,
    #[serde(default)]
    pub(crate) top: i32,
    #[serde(default)]
    pub(crate) right: i32,
    #[serde(default)]
    pub(crate) bottom: i32,
    #[serde(default)]
    pub(crate) hwnd: u64,
    /// 可选：TSF 在非密码框内读取到的光标前真实上文（最多 48 字符，供上下文重排与纠错使用）。
    #[serde(default)]
    pub(crate) before_caret: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeyEventPayload {
    #[serde(default)]
    pub(crate) keycode: u32,
    #[serde(default)]
    pub(crate) mask: u32,
    #[serde(default)]
    pub(crate) vkey: u32,
    #[serde(default)]
    pub(crate) scan_code: u32,
    #[serde(default)]
    pub(crate) is_key_up: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeyResponseData {
    pub(crate) eaten: bool,
    pub(crate) commit: String,
    pub(crate) preedit: String,
    pub(crate) cursor: i32,
    pub(crate) composing: bool,
    pub(crate) status: ImeStatusPayload,
    pub(crate) config: ImeConfigPayload,
    pub(crate) candidates: Vec<CandidatePayload>,
    pub(crate) highlighted: usize,
    pub(crate) page: usize,
    pub(crate) is_last_page: bool,
}

pub(crate) fn encode_frame<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let payload = serde_json::to_vec(value).map_err(|e| format!("序列化 IPC 帧失败：{e}"))?;
    if payload.is_empty() || payload.len() > MAX_FRAME_BYTES {
        return Err(format!(
            "IPC 帧长度越界：{}（允许 1..={}）",
            payload.len(),
            MAX_FRAME_BYTES
        ));
    }
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

pub(crate) fn decode_frame<T: for<'de> Deserialize<'de>>(frame: &[u8]) -> Result<T, String> {
    if frame.len() < 4 {
        return Err("IPC 帧头不完整".to_string());
    }
    let len = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(format!("IPC 帧长度非法：{len}"));
    }
    if frame.len() != 4 + len {
        return Err(format!(
            "IPC 帧体长度不匹配：声明 {len}，实际 {}",
            frame.len() - 4
        ));
    }
    serde_json::from_slice(&frame[4..]).map_err(|e| format!("解析 IPC JSON 失败：{e}"))
}

pub(crate) async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 4];
    match reader.read_exact(&mut header).await {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(err),
    }
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("IPC 帧长度非法：{len}"),
        ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    Ok(Some(payload))
}

pub(crate) async fn write_frame<W: AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    value: &T,
) -> std::io::Result<()> {
    let bytes = encode_frame(value)
        .map_err(|msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg))?;
    writer.write_all(&bytes).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_roundtrip_preserves_utf8_and_chinese() {
        let push = ServerPush::set_composition(7, "说吧输入法语音流式预览 🎤", 4);
        let encoded = encode_frame(&push).unwrap();
        let decoded: ServerPush = decode_frame(&encoded).unwrap();
        assert_eq!(decoded, push);
        assert_eq!(decoded.v, PROTOCOL_VERSION);
        assert_eq!(decoded.kind, "push");
        assert_eq!(decoded.op, "set_composition");
    }

    #[test]
    fn decode_rejects_zero_and_oversized_frames() {
        assert!(decode_frame::<ClientRequest>(&[0, 0, 0, 0]).is_err());
        let huge = (MAX_FRAME_BYTES as u32 + 1).to_le_bytes();
        assert!(decode_frame::<ClientRequest>(&huge).is_err());
        assert!(decode_frame::<ClientRequest>(&[1, 0]).is_err());
    }

    #[test]
    fn request_and_response_schema_matches_tsf_client() {
        let raw = r#"{"v":1,"kind":"req","id":12,"session_id":3,"op":"key_event","payload":{"keycode":97,"mask":0,"vkey":65,"scan_code":30,"is_key_up":false}}"#;
        let req: ClientRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.id, 12);
        assert_eq!(req.session_id, 3);
        assert_eq!(req.op, "key_event");
        let payload: KeyEventPayload = serde_json::from_value(req.payload).unwrap();
        assert_eq!(payload.keycode, 97);
        assert_eq!(payload.vkey, 65);
        assert!(!payload.is_key_up);

        let resp = ServerResponse::ok(
            12,
            serde_json::to_value(KeyResponseData {
                eaten: true,
                preedit: "nihao".into(),
                cursor: 5,
                composing: true,
                candidates: vec![CandidatePayload {
                    text: "你好".into(),
                    comment: String::new(),
                    label: "1".into(),
                    source: CandidateSource::Normal,
                }],
                ..Default::default()
            })
            .unwrap(),
        );
        let wire = encode_frame(&resp).unwrap();
        let parsed: ServerResponse = decode_frame(&wire).unwrap();
        assert!(parsed.ok);
        assert_eq!(parsed.code, ERR_OK);
        assert_eq!(parsed.data["preedit"], "nihao");
        assert_eq!(parsed.data["candidates"][0]["text"], "你好");
    }
}
