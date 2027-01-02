//! 本地历史、累计使用统计与个性化学习规则的 SQLite WAL 持久化存储。
//!
//! 存放在 `effective_data_dir()/history.sqlite3`，移除 NSH Storage 5 MiB 与 100 条截断限制，
//! 随数据目录迁移与重置一并同步，并在损坏时自动备份重建与呈现恢复横幅。

use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::history::{AssistantConversationTurn, LearnedRule, Record, UsageTotals};

pub const HISTORY_DB_FILE: &str = "history.sqlite3";
pub const HISTORY_DB_WAL_FILE: &str = "history.sqlite3-wal";
pub const HISTORY_DB_SHM_FILE: &str = "history.sqlite3-shm";
pub const RECOVERY_NOTICE_FILE: &str = "history-recovery.json";
const PRE_UPGRADE_BACKUP_FILE: &str = "history.sqlite3.pre-native-upgrade.bak";
const META_FORMAL_V2_MIGRATED: &str = "formal_v2_migrated";
const META_FORMAL_LEARNING_BACKFILLED: &str = "formal_learning_backfilled_v1";
const META_ACTIVE_EXPRESSION_IMPORTED: &str = "formal_active_expression_imported";
const META_FORMAL_DRAFT_CLEARED: &str = "formal_draft_cleared";
const NSH_DRAFT_PROFILE_PREFIX: &str = "nsh-draft:";
const NSH_DRAFT_PROFILE_ID: &str = "nsh-draft:global";
/// WAL 文件超过 4 MiB（与 `journal_size_limit` 一致）时在首次打开自动做一次 TRUNCATE checkpoint，
/// 回收历史遗留膨胀 WAL，避免冷恢复扫描拖慢每次听写。
const WAL_AUTO_TRUNCATE_THRESHOLD_BYTES: u64 = 4 * 1024 * 1024;

/// 进程内复用单条 SQLite 连接，保持 `-shm` 常驻使 `wal_autocheckpoint` 正常回卷并按
/// `journal_size_limit` 截短，避免频繁开关连接引发同步合并或冷恢复扫描。
static CACHED_CONN: LazyLock<Mutex<Option<(PathBuf, Connection)>>> =
    LazyLock::new(|| Mutex::new(None));

fn normalize_db_path(path: &Path) -> PathBuf {
    let resolved = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => std::fs::canonicalize(parent)
            .map(|canon| canon.join(name))
            .unwrap_or_else(|_| path.to_path_buf()),
        _ => std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
    };
    #[cfg(windows)]
    {
        PathBuf::from(resolved.to_string_lossy().to_ascii_lowercase())
    }
    #[cfg(not(windows))]
    {
        resolved
    }
}

fn lock_cached() -> std::sync::MutexGuard<'static, Option<(PathBuf, Connection)>> {
    CACHED_CONN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Debug, Default)]
pub struct LoadedHistoryDb {
    pub records: Vec<Record>,
    pub learned: Vec<LearnedRule>,
    pub totals: Option<UsageTotals>,
    pub expression_draft: String,
    pub active_expression: Option<String>,
    pub recovery_notice: Option<String>,
    pub writable: bool,
}

fn db_path_in(dir: &Path) -> PathBuf {
    dir.join(HISTORY_DB_FILE)
}

pub fn current_db_path() -> Option<PathBuf> {
    crate::settings_ext::cached_effective_data_dir()
        .or_else(crate::settings_ext::effective_data_dir)
        .map(|d| db_path_in(&d))
}

fn is_corrupt(err: &rusqlite::Error) -> bool {
    matches!(
        err.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

#[derive(Debug)]
enum OpenDbError {
    Sqlite(rusqlite::Error),
    Other(String),
}

impl OpenDbError {
    fn is_corrupt(&self) -> bool {
        matches!(self, Self::Sqlite(err) if is_corrupt(err))
    }
}

impl std::fmt::Display for OpenDbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(err) => write!(f, "{err}"),
            Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl From<rusqlite::Error> for OpenDbError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err)
    }
}

fn wal_path_for(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push("-wal");
    PathBuf::from(os)
}

fn normalize_unix_secs(ts: i64) -> i64 {
    if ts >= 100_000_000_000 {
        ts / 1000
    } else {
        ts
    }
}

fn parse_or_derive_uuid(raw: &str) -> uuid::Uuid {
    let trimmed = raw.trim();
    if let Ok(parsed) = uuid::Uuid::parse_str(trimmed) {
        return parsed;
    }
    let digest = Sha256::digest(trimmed.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes)
}

fn formal_task_kind_to_native(task_kind: &str) -> String {
    match task_kind.trim() {
        "dictation" | "" => "语音输入".into(),
        "translateSpeech" => "翻译输入".into(),
        "editSelection" => "选区编辑".into(),
        "ask" => "智能助手".into(),
        "polish" => "智能润色".into(),
        "summary" => "会议纪要".into(),
        "optimize" => "字幕 AI 优化".into(),
        other => other.to_owned(),
    }
}

fn native_kind_to_formal(kind: &str) -> String {
    match kind.trim() {
        "语音输入" | "" => "dictation".into(),
        "翻译输入" => "translateSpeech".into(),
        "选区编辑" => "editSelection".into(),
        "智能助手" => "ask".into(),
        "智能润色" => "polish".into(),
        "会议纪要" => "summary".into(),
        "字幕 AI 优化" => "optimize".into(),
        other => other.to_owned(),
    }
}

fn formal_status_to_native(status: &str) -> String {
    match status.trim() {
        "succeeded" | "" => "已完成".into(),
        "failed" => "失败".into(),
        "cancelled" => "已取消".into(),
        "recognized" => "已识别".into(),
        "processed" => "已处理".into(),
        other => other.to_owned(),
    }
}

fn native_status_to_formal(status: &str) -> String {
    match status.trim() {
        "已完成" | "" => "succeeded".into(),
        "失败" => "failed".into(),
        "已取消" => "cancelled".into(),
        "已识别" => "recognized".into(),
        "已处理" => "processed".into(),
        other => other.to_owned(),
    }
}

fn formal_learning_status_to_native(status: &str) -> &'static str {
    match status.trim().to_ascii_lowercase().as_str() {
        "pending" => "Pending",
        "candidate" => "Candidate",
        "active" => "Active",
        "disabled" => "Disabled",
        "rejected" => "Rejected",
        _ => "None",
    }
}

fn formal_audio_path_to_filename(audio_path: Option<&str>) -> String {
    let Some(raw) = audio_path.map(str::trim).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let name = raw
        .strip_prefix("history-audio/")
        .or_else(|| raw.strip_prefix("history-audio\\"))
        .unwrap_or(raw);
    if name.is_empty()
        || name == "."
        || name.contains("..")
        || name.contains(['/', '\\', ':'])
    {
        return String::new();
    }
    name.to_owned()
}

fn encode_formal_smart_input(smart_input: &str, smart_output: &str) -> Option<String> {
    if smart_input.is_empty() && smart_output.is_empty() {
        return None;
    }
    if !smart_output.is_empty() {
        Some(
            serde_json::json!({
                "input": smart_input,
                "output": smart_output,
            })
            .to_string(),
        )
    } else {
        Some(serde_json::json!({ "input": smart_input }).to_string())
    }
}

fn parse_formal_smart_input(raw: Option<&str>) -> (String, String) {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return (String::new(), String::new());
    };
    if text.starts_with('{')
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(text)
        && let Some(obj) = val.as_object()
    {
        let output = obj
            .get("output")
            .or_else(|| obj.get("rawOutput"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if let Some(input) = obj.get("input").and_then(serde_json::Value::as_str) {
            return (input.to_owned(), output);
        }
        // 旧版 SmartTextRun 等 JSON 对象不含 `input` 键，保留原文作为输入侧上下文，不因存在 `output` 键而丢弃。
        if obj
            .keys()
            .any(|k| !matches!(k.as_str(), "output" | "rawOutput"))
        {
            return (text.to_owned(), output);
        }
        if !output.is_empty() {
            return (String::new(), output);
        }
    }
    (text.to_owned(), String::new())
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct FormalAssistantMeta {
    turns: Vec<AssistantConversationTurn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    service_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    acp_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    acp_provider_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    acp_cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    acp_permission_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    acp_allow_web: Option<bool>,
}

impl FormalAssistantMeta {
    fn is_meaningful(&self) -> bool {
        !self.turns.is_empty()
            || self.acp_session_id.is_some()
            || self.acp_provider_id.is_some()
            || self.acp_cwd.is_some()
    }
}

fn parse_formal_assistant_meta(
    assistant_meta_col: Option<&str>,
    instruction: &str,
    provider_id: &str,
    model_id: &str,
    output_text: &str,
) -> (Option<String>, String) {
    let parsed_from_col = assistant_meta_col
        .map(str::trim)
        .filter(|s| s.starts_with('{'))
        .and_then(|raw| serde_json::from_str::<FormalAssistantMeta>(raw).ok())
        .filter(FormalAssistantMeta::is_meaningful);
    let parsed_from_instruction = if parsed_from_col.is_none() {
        let trimmed = instruction.trim();
        if trimmed.starts_with('{') {
            serde_json::from_str::<FormalAssistantMeta>(trimmed)
                .ok()
                .filter(FormalAssistantMeta::is_meaningful)
        } else {
            None
        }
    } else {
        None
    };
    let Some(mut formal) = parsed_from_col.or(parsed_from_instruction) else {
        return (None, String::new());
    };
    // 正式版 assistant_meta.turns 包含最后一轮；原生版把最新一轮放在 Record.source/text，
    // assistant_meta.turns 仅存放历史前置轮次，避免重开对话时末轮重复展示。
    let latest_question = if formal
        .turns
        .last()
        .is_some_and(|last| !output_text.trim().is_empty() && last.assistant.trim() == output_text.trim())
    {
        formal.turns.pop().map(|last| last.question)
    } else {
        formal.turns.last().map(|last| last.question.clone())
    };
    let service_id = formal
        .service_id
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let pid = formal
                .acp_provider_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| (!provider_id.trim().is_empty()).then_some(provider_id.trim()));
            let mid = (!model_id.trim().is_empty()).then_some(model_id.trim());
            match (pid, mid) {
                (Some(p), Some(m)) => Some(format!("provider:{p}:{m}")),
                _ => None,
            }
        });
    let encoded_meta = FormalAssistantMeta {
        turns: formal.turns,
        service_id,
        acp_session_id: formal.acp_session_id,
        acp_provider_id: formal.acp_provider_id,
        acp_cwd: formal.acp_cwd,
        acp_permission_mode: formal.acp_permission_mode,
        acp_allow_web: formal.acp_allow_web,
    };
    let encoded = serde_json::to_string(&encoded_meta).unwrap_or_default();
    (latest_question, encoded)
}

fn build_formal_assistant_meta_json(
    conn: &Connection,
    entry_id: &str,
    task_kind: &str,
    rec: &Record,
    output_text: &str,
) -> Option<String> {
    if task_kind != "ask" {
        return (!rec.assistant_meta.is_empty()).then(|| rec.assistant_meta.clone());
    }
    let raw_meta = rec.assistant_meta.trim();
    let has_meta = !raw_meta.is_empty();
    let has_turn = !rec.source.trim().is_empty() || !output_text.trim().is_empty();
    if !has_meta && !has_turn {
        return None;
    }
    let mut meta = if has_meta {
        serde_json::from_str::<FormalAssistantMeta>(raw_meta).unwrap_or_default()
    } else {
        FormalAssistantMeta::default()
    };
    if has_turn {
        let last_q = rec.source.trim();
        let last_a = output_text.trim();
        let already_last = meta
            .turns
            .last()
            .is_some_and(|t| t.question.trim() == last_q && t.assistant.trim() == last_a);
        if !already_last {
            meta.turns.push(AssistantConversationTurn {
                question: rec.source.clone(),
                user_payload: rec.source.clone(),
                assistant: output_text.to_owned(),
            });
        }
    }
    if meta
        .acp_provider_id
        .as_deref()
        .is_none_or(|s| s.trim().is_empty())
    {
        let existing_acp_pid = conn
            .query_row(
                "SELECT assistant_meta FROM history_entries WHERE id = ?1",
                params![entry_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten()
            .and_then(|raw| serde_json::from_str::<FormalAssistantMeta>(&raw).ok())
            .and_then(|old| old.acp_provider_id)
            .filter(|s| !s.trim().is_empty());
        meta.acp_provider_id = existing_acp_pid.or_else(|| {
            let svc = meta.service_id.as_deref()?;
            let (pid, _) = svc.strip_prefix("provider:")?.split_once(':')?;
            let pid = pid.trim();
            (!pid.is_empty() && (pid.starts_with("acp") || meta.acp_session_id.is_some()))
                .then(|| pid.to_owned())
        });
    }
    if !meta.is_meaningful() && meta.service_id.is_none() {
        return None;
    }
    serde_json::to_string(&meta).ok()
}

#[derive(Serialize)]
struct MigratedRecordPayload {
    id: uuid::Uuid,
    kind: String,
    status: String,
    text: String,
    created_at: i64,
    spoken_ms: u64,
    source: String,
    original: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    app_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    audio_file: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    smart_input: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    smart_output: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    smart_processing_applied: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    final_text_confidence: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    final_text_source: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    correction_kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    assistant_meta: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    applied_rule_ids: Vec<uuid::Uuid>,
    learning: &'static str,
    pairs: Vec<(String, String)>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    stats_excluded: bool,
}

#[derive(Deserialize, Default)]
struct RecordLearningExtract {
    #[serde(default)]
    learning: String,
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, rusqlite::Error> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        params![table],
        |row| row.get::<_, i64>(0),
    )
    .map(|v| v != 0)
}

fn has_any_formal_table(conn: &Connection) -> Result<bool, rusqlite::Error> {
    for table in [
        "history_entries",
        "correction_rules",
        "usage_totals",
        "preference_profiles",
    ] {
        if table_exists(conn, table)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn is_formal_v2_migrated(conn: &Connection) -> Result<bool, rusqlite::Error> {
    if !table_exists(conn, "nsh_schema_meta")? {
        return Ok(false);
    }
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM nsh_schema_meta WHERE key = ?1",
            params![META_FORMAL_V2_MIGRATED],
            |row| row.get(0),
        )
        .optional()?;
    Ok(val.as_deref() == Some("1"))
}

fn is_formal_learning_backfilled(conn: &Connection) -> Result<bool, rusqlite::Error> {
    if !table_exists(conn, "nsh_schema_meta")? {
        return Ok(false);
    }
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM nsh_schema_meta WHERE key = ?1",
            params![META_FORMAL_LEARNING_BACKFILLED],
            |row| row.get(0),
        )
        .optional()?;
    Ok(val.as_deref() == Some("1"))
}

fn reject_if_symlink(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(format!("拒绝操作符号链接路径：{}", path.display()))
        }
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("读取路径属性失败（{}）：{err}", path.display())),
    }
}

fn is_valid_sqlite_backup_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() < 100 {
        return false;
    }
    let mut header = [0u8; 16];
    File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_ok_and(|()| &header == b"SQLite format 3\0")
}

fn cleanup_sqlite_temp_files(tmp: &Path) {
    let _ = std::fs::remove_file(tmp);
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut os = tmp.as_os_str().to_os_string();
        os.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(os));
    }
}

/// 通过 SQLite Online Backup C API 把活跃源库（含未合并 WAL 页）完整写入独立单文件备份库。
fn sqlite_online_backup(src: &Connection, dst: &mut Connection) -> Result<(), rusqlite::Error> {
    use rusqlite::ffi;
    // SAFETY: `src` 与 `dst` 为独立有效 SQLite 连接，backup 句柄在本函数内初始化并必定在返回前通过
    // `sqlite3_backup_finish` 释放，期间 `dst` 未执行任何其他 SQLite API 调用。
    unsafe {
        let src_db = src.handle();
        let dst_db = dst.handle();
        let backup =
            ffi::sqlite3_backup_init(dst_db, c"main".as_ptr(), src_db, c"main".as_ptr());
        if backup.is_null() {
            let rc = ffi::sqlite3_errcode(dst_db);
            return Err(rusqlite::Error::SqliteFailure(ffi::Error::new(rc), None));
        }
        let mut step_rc;
        let mut retries = 0u32;
        loop {
            step_rc = ffi::sqlite3_backup_step(backup, -1);
            if matches!(step_rc, ffi::SQLITE_BUSY | ffi::SQLITE_LOCKED) && retries < 30 {
                retries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
                continue;
            }
            break;
        }
        let finish_rc = ffi::sqlite3_backup_finish(backup);
        if step_rc != ffi::SQLITE_DONE {
            return Err(rusqlite::Error::SqliteFailure(
                ffi::Error::new(step_rc),
                None,
            ));
        }
        if finish_rc != ffi::SQLITE_OK {
            return Err(rusqlite::Error::SqliteFailure(
                ffi::Error::new(finish_rc),
                None,
            ));
        }
    }
    Ok(())
}

fn backup_before_formal_migration(path: &Path, conn: &Connection) -> Result<(), OpenDbError> {
    let parent = path
        .parent()
        .ok_or_else(|| OpenDbError::Other("无法定位历史数据库目录".into()))?;
    reject_if_symlink(parent).map_err(OpenDbError::Other)?;
    reject_if_symlink(path).map_err(OpenDbError::Other)?;
    reject_if_symlink(&wal_path_for(path)).map_err(OpenDbError::Other)?;
    let backup_path = parent.join(PRE_UPGRADE_BACKUP_FILE);
    match std::fs::symlink_metadata(&backup_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(OpenDbError::Other(
                "历史升级备份路径为符号链接，已拒绝迁移".into(),
            ));
        }
        Ok(meta) if !meta.is_file() => {
            return Err(OpenDbError::Other(
                "历史升级备份路径不是普通文件，已拒绝迁移".into(),
            ));
        }
        Ok(_) => {
            if is_valid_sqlite_backup_file(&backup_path) {
                return Ok(());
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(OpenDbError::Other(format!("检查历史升级备份失败：{err}")));
        }
    }
    if !path.is_file() {
        return Ok(());
    }
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        PRE_UPGRADE_BACKUP_FILE,
        uuid::Uuid::new_v4().simple()
    ));
    reject_if_symlink(&tmp).map_err(OpenDbError::Other)?;
    let res = (|| -> Result<(), OpenDbError> {
        let placeholder = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| OpenDbError::Other(format!("创建临时备份文件失败：{e}")))?;
        drop(placeholder);
        let mut dst_conn = Connection::open(&tmp)?;
        dst_conn.execute_batch("PRAGMA busy_timeout=3000;")?;
        sqlite_online_backup(conn, &mut dst_conn)?;
        // 备份库切换为 DELETE 日志模式，确保 `.bak` 为无外部 `-wal`/`-shm` 依赖的单文件快照。
        dst_conn.execute_batch("PRAGMA journal_mode=DELETE;")?;
        drop(dst_conn);
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut os = tmp.as_os_str().to_os_string();
            os.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(os));
        }
        reject_if_symlink(&tmp).map_err(OpenDbError::Other)?;
        // Windows 的 FlushFileBuffers 要求句柄具备写权限，不能用只读 File::open 调 sync_all。
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&tmp)
            .and_then(|f| f.sync_all())
            .map_err(|e| OpenDbError::Other(format!("刷盘历史库备份失败：{e}")))?;
        reject_if_symlink(&backup_path).map_err(OpenDbError::Other)?;
        crate::atomic_file::replace_file_io(&tmp, &backup_path)
            .map_err(|e| OpenDbError::Other(format!("落盘历史库备份失败：{e}")))?;
        Ok(())
    })();
    if res.is_err() {
        cleanup_sqlite_temp_files(&tmp);
    }
    res
}

fn table_columns(conn: &Connection, table: &str) -> Result<HashSet<String>, rusqlite::Error> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<HashSet<_>, _>>()?;
    Ok(cols)
}

fn ensure_formal_history_columns(conn: &Connection) -> Result<(), rusqlite::Error> {
    let columns = table_columns(conn, "history_entries")?;
    for (col, def) in [
        ("final_text", "TEXT"),
        ("final_text_baseline", "TEXT"),
        ("final_text_confidence", "TEXT"),
        ("final_text_source", "TEXT"),
        ("final_text_observed_at", "INTEGER"),
        ("smart_processing_applied", "INTEGER NOT NULL DEFAULT 0"),
        ("learning_status", "TEXT NOT NULL DEFAULT 'none'"),
        ("correction_kind", "TEXT"),
        ("learning_scope", "TEXT"),
        ("applied_rule_ids", "TEXT NOT NULL DEFAULT '[]'"),
        ("smart_input", "TEXT"),
        ("audio_path", "TEXT"),
        ("assistant_meta", "TEXT"),
    ] {
        if !columns.contains(col) {
            conn.execute(&format!("ALTER TABLE history_entries ADD COLUMN {col} {def}"), [])?;
        }
    }
    Ok(())
}

fn ensure_formal_learning_columns(conn: &Connection) -> Result<(), rusqlite::Error> {
    let rule_cols = table_columns(conn, "correction_rules")?;
    for (col, def) in [
        ("pair_key", "TEXT NOT NULL DEFAULT ''"),
        ("rule_key", "TEXT NOT NULL DEFAULT ''"),
        ("updated_at", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !rule_cols.contains(col) {
            conn.execute(
                &format!("ALTER TABLE correction_rules ADD COLUMN {col} {def}"),
                [],
            )?;
        }
    }
    Ok(())
}

fn formal_hash_key(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
}

fn normalize_formal_rule_text(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .chars()
        .map(|c| if c.is_ascii() { c.to_ascii_lowercase() } else { c })
        .collect()
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn ensure_schema(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA foreign_keys=ON;
         PRAGMA synchronous=NORMAL;
         PRAGMA journal_size_limit=4194304;
         PRAGMA busy_timeout=3000;
         CREATE TABLE IF NOT EXISTS nsh_schema_meta (
           key TEXT PRIMARY KEY,
           value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS nsh_formal_id_map (
           record_id TEXT PRIMARY KEY,
           formal_id TEXT NOT NULL UNIQUE
         );
         CREATE TABLE IF NOT EXISTS nsh_formal_rule_id_map (
           formal_id TEXT PRIMARY KEY,
           rule_id TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS nsh_formal_rule_map_rule_idx ON nsh_formal_rule_id_map(rule_id);
         CREATE TABLE IF NOT EXISTS nsh_formal_tombstones (
           formal_id TEXT PRIMARY KEY
         );
         CREATE TABLE IF NOT EXISTS nsh_history_records (
           id TEXT PRIMARY KEY,
           created_at INTEGER NOT NULL,
           payload_json TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS nsh_history_created_idx ON nsh_history_records(created_at DESC);
         CREATE TABLE IF NOT EXISTS nsh_learned_rules (
           id TEXT PRIMARY KEY,
           created_at INTEGER NOT NULL,
           payload_json TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS nsh_learned_created_idx ON nsh_learned_rules(created_at DESC);
         CREATE TABLE IF NOT EXISTS nsh_usage_totals (
           id INTEGER PRIMARY KEY CHECK (id = 1),
           actions INTEGER NOT NULL DEFAULT 0,
           chars INTEGER NOT NULL DEFAULT 0,
           spoken_ms INTEGER NOT NULL DEFAULT 0,
           saved_ms INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS nsh_preference_draft (
           id INTEGER PRIMARY KEY CHECK (id = 1),
           draft_text TEXT NOT NULL DEFAULT ''
         );
         CREATE TABLE IF NOT EXISTS history_entries (
           id TEXT PRIMARY KEY,
           created_at INTEGER NOT NULL,
           task_kind TEXT NOT NULL,
           source_text TEXT NOT NULL,
           output_text TEXT NOT NULL,
           final_text TEXT,
           final_text_baseline TEXT,
           final_text_confidence TEXT,
           final_text_source TEXT,
           final_text_observed_at INTEGER,
           smart_processing_applied INTEGER NOT NULL DEFAULT 0,
           learning_status TEXT NOT NULL DEFAULT 'none',
           correction_kind TEXT,
           learning_scope TEXT,
           applied_rule_ids TEXT NOT NULL DEFAULT '[]',
           smart_input TEXT,
           instruction TEXT NOT NULL DEFAULT '',
           app_name TEXT NOT NULL DEFAULT '',
           process_name TEXT NOT NULL DEFAULT '',
           provider_id TEXT NOT NULL DEFAULT '',
           model_id TEXT NOT NULL DEFAULT '',
           status TEXT NOT NULL,
           error TEXT,
           duration_ms INTEGER NOT NULL DEFAULT 0,
           audio_path TEXT,
           assistant_meta TEXT
         );
         CREATE INDEX IF NOT EXISTS history_created_at_idx ON history_entries(created_at DESC);
         CREATE INDEX IF NOT EXISTS history_status_idx ON history_entries(status);
         CREATE INDEX IF NOT EXISTS history_task_kind_created_at_idx ON history_entries(task_kind, created_at DESC);
         CREATE TABLE IF NOT EXISTS correction_rules (
           id TEXT PRIMARY KEY,
           pair_key TEXT NOT NULL,
           rule_key TEXT NOT NULL UNIQUE,
           before_text TEXT NOT NULL,
           after_text TEXT NOT NULL,
           app_name TEXT NOT NULL DEFAULT '',
           scope TEXT NOT NULL DEFAULT 'app',
           origin TEXT NOT NULL DEFAULT 'observed',
           status TEXT NOT NULL DEFAULT 'candidate',
           evidence_count INTEGER NOT NULL DEFAULT 0,
           confirmed_count INTEGER NOT NULL DEFAULT 0,
           negative_count INTEGER NOT NULL DEFAULT 0,
           created_at INTEGER NOT NULL,
           updated_at INTEGER NOT NULL,
           last_used_at INTEGER
         );
         CREATE INDEX IF NOT EXISTS correction_rules_lookup_idx ON correction_rules(status, scope, app_name);
         CREATE TABLE IF NOT EXISTS preference_profiles (
           id TEXT PRIMARY KEY,
           scope TEXT NOT NULL,
           app_name TEXT NOT NULL DEFAULT '',
           summary_text TEXT NOT NULL,
           profile_json TEXT NOT NULL,
           status TEXT NOT NULL DEFAULT 'draft',
           sample_count INTEGER NOT NULL DEFAULT 0,
           generation_method TEXT NOT NULL DEFAULT 'llm',
           created_at INTEGER NOT NULL,
           confirmed_at INTEGER
         );
         CREATE TABLE IF NOT EXISTS usage_totals (
           id INTEGER PRIMARY KEY CHECK (id = 1),
           successful_actions INTEGER NOT NULL DEFAULT 0,
           output_chars INTEGER NOT NULL DEFAULT 0,
           spoken_duration_ms INTEGER NOT NULL DEFAULT 0,
           estimated_time_saved_ms INTEGER NOT NULL DEFAULT 0
         );",
    )?;
    ensure_formal_history_columns(conn)?;
    ensure_formal_learning_columns(conn)?;
    Ok(())
}

fn formal_entry_id(conn: &Connection, record_id: &uuid::Uuid) -> Result<String, rusqlite::Error> {
    let record_id_str = record_id.to_string();
    let mapped: Option<String> = conn
        .query_row(
            "SELECT formal_id FROM nsh_formal_id_map WHERE record_id = ?1",
            params![&record_id_str],
            |row| row.get(0),
        )
        .optional()?;
    Ok(mapped.unwrap_or(record_id_str))
}

fn is_formal_draft_cleared(conn: &Connection) -> Result<bool, rusqlite::Error> {
    if !table_exists(conn, "nsh_schema_meta")? {
        return Ok(false);
    }
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM nsh_schema_meta WHERE key = ?1",
            params![META_FORMAL_DRAFT_CLEARED],
            |row| row.get(0),
        )
        .optional()?;
    Ok(val.as_deref() == Some("1"))
}

fn has_pending_formal_incremental_sync(conn: &Connection) -> Result<bool, rusqlite::Error> {
    if table_exists(conn, "history_entries")? {
        let has_new_history: bool = conn.query_row(
            "SELECT EXISTS(
               SELECT 1 FROM history_entries h
               WHERE NOT EXISTS (SELECT 1 FROM nsh_formal_id_map m WHERE m.formal_id = h.id)
                 AND NOT EXISTS (SELECT 1 FROM nsh_history_records r WHERE r.id = h.id)
                 AND NOT EXISTS (SELECT 1 FROM nsh_formal_tombstones t WHERE t.formal_id = h.id)
             )",
            [],
            |row| row.get::<_, i64>(0).map(|v| v != 0),
        )?;
        if has_new_history {
            return Ok(true);
        }
    }
    if table_exists(conn, "correction_rules")? {
        let existing_rules: HashSet<String> = {
            let mut stmt = conn.prepare("SELECT id FROM nsh_learned_rules")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<HashSet<_>, _>>()?
        };
        let mapped_formal_rules: HashSet<String> = if table_exists(conn, "nsh_formal_rule_id_map")? {
            let mut stmt = conn.prepare("SELECT formal_id FROM nsh_formal_rule_id_map")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<HashSet<_>, _>>()?
        } else {
            HashSet::new()
        };
        let rule_tombstones: HashSet<String> = {
            let mut stmt = conn.prepare(
                "SELECT formal_id FROM nsh_formal_tombstones WHERE formal_id LIKE 'rule:%'",
            )?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<HashSet<_>, _>>()?
        };
        let mut stmt = conn.prepare(
            "SELECT id, before_text, after_text, status FROM correction_rules",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        for row in rows {
            let (raw_id, before_text, after_text, status) = row?;
            if status.trim().eq_ignore_ascii_case("rejected")
                || before_text.trim().is_empty()
                || after_text.trim().is_empty()
                || before_text == after_text
            {
                continue;
            }
            if mapped_formal_rules.contains(&raw_id) {
                continue;
            }
            let id_str = parse_or_derive_uuid(&raw_id).to_string();
            if !existing_rules.contains(&id_str)
                && !rule_tombstones.contains(&format!("rule:{id_str}"))
            {
                return Ok(true);
            }
        }
    }
    if table_exists(conn, "usage_totals")? {
        let formal_totals: Option<(i64, i64, i64, i64)> = conn
            .query_row(
                "SELECT successful_actions, output_chars, spoken_duration_ms, estimated_time_saved_ms
                 FROM usage_totals WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        if let Some((fa, fc, fsp, fsa)) = formal_totals {
            let existing: Option<(i64, i64, i64, i64)> = conn
                .query_row(
                    "SELECT actions, chars, spoken_ms, saved_ms FROM nsh_usage_totals WHERE id = 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?;
            let needs_merge = match existing {
                None => true,
                Some((ea, ec, esp, esa)) => fa > ea || fc > ec || fsp > esp || fsa > esa,
            };
            if needs_merge {
                return Ok(true);
            }
        }
    }
    if table_exists(conn, "preference_profiles")? && !is_formal_draft_cleared(conn)? {
        let existing_draft: String = conn
            .query_row(
                "SELECT draft_text FROM nsh_preference_draft WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default();
        if existing_draft.trim().is_empty() {
            let has_draft: bool = conn.query_row(
                "SELECT EXISTS(
                   SELECT 1 FROM preference_profiles
                   WHERE status = 'draft' AND trim(summary_text) != ''
                 )",
                [],
                |row| row.get::<_, i64>(0).map(|v| v != 0),
            )?;
            if has_draft {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn sync_formal_tables_in_tx(tx: &rusqlite::Transaction<'_>) -> Result<(), OpenDbError> {
    // 1. 增量合并正式版 history_entries（含可选 correction_samples 词对）至 nsh_history_records；
    // 仅合并尚未映射、未入原生表且不在删除墓碑表中的新增行，防止回退正式版再升原生时丢数据或复活已删项。
    if table_exists(tx, "history_entries")? {
        struct FormalHistoryRow {
            raw_id: String,
            raw_created_at: i64,
            task_kind: String,
            source_text: String,
            output_text: String,
            final_text: Option<String>,
            smart_applied: i64,
            learning_status: String,
            correction_kind: Option<String>,
            applied_rule_ids_raw: String,
            smart_input_raw: Option<String>,
            instruction: String,
            app_name: String,
            process_name: String,
            provider_id: String,
            model_id: String,
            status: String,
            error: Option<String>,
            duration_ms: i64,
            audio_path: Option<String>,
            assistant_meta_col: Option<String>,
            final_text_confidence: Option<String>,
            final_text_source: Option<String>,
        }

        let formal_rows = {
            let mut stmt = tx.prepare(
                "SELECT h.id, h.created_at, h.task_kind, h.source_text, h.output_text, h.final_text,
                        h.smart_processing_applied, h.learning_status, h.correction_kind,
                        h.applied_rule_ids, h.smart_input, h.instruction, h.app_name, h.process_name,
                        h.provider_id, h.model_id, h.status, h.error, h.duration_ms, h.audio_path,
                        h.assistant_meta, h.final_text_confidence, h.final_text_source
                 FROM history_entries h
                 WHERE NOT EXISTS (SELECT 1 FROM nsh_formal_id_map m WHERE m.formal_id = h.id)
                   AND NOT EXISTS (SELECT 1 FROM nsh_history_records r WHERE r.id = h.id)
                   AND NOT EXISTS (SELECT 1 FROM nsh_formal_tombstones t WHERE t.formal_id = h.id)
                 ORDER BY h.created_at DESC",
            )?;
            let mapped = stmt.query_map([], |row| {
                Ok(FormalHistoryRow {
                    raw_id: row.get(0)?,
                    raw_created_at: row.get(1)?,
                    task_kind: row.get(2)?,
                    source_text: row.get(3)?,
                    output_text: row.get(4)?,
                    final_text: row.get(5)?,
                    smart_applied: row.get(6)?,
                    learning_status: row.get(7)?,
                    correction_kind: row.get(8)?,
                    applied_rule_ids_raw: row.get(9)?,
                    smart_input_raw: row.get(10)?,
                    instruction: row.get(11)?,
                    app_name: row.get(12)?,
                    process_name: row.get(13)?,
                    provider_id: row.get(14)?,
                    model_id: row.get(15)?,
                    status: row.get(16)?,
                    error: row.get(17)?,
                    duration_ms: row.get(18)?,
                    audio_path: row.get(19)?,
                    assistant_meta_col: row.get(20)?,
                    final_text_confidence: row.get(21)?,
                    final_text_source: row.get(22)?,
                })
            })?;
            mapped.collect::<Result<Vec<_>, _>>()?
        };

        if !formal_rows.is_empty() {
            let mut samples_by_entry: HashMap<String, Vec<(String, String)>> = HashMap::new();
            if table_exists(tx, "correction_samples")? {
                let sample_cols = table_columns(tx, "correction_samples")?;
                let has_status = sample_cols.contains("learning_status");
                let sql = if has_status {
                    "SELECT entry_id, before_text, after_text FROM correction_samples
                     WHERE learning_status != 'rejected' ORDER BY created_at ASC"
                } else {
                    "SELECT entry_id, before_text, after_text FROM correction_samples ORDER BY created_at ASC"
                };
                let mut stmt = tx.prepare(sql)?;
                let rows = stmt.query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?;
                for row in rows {
                    let (entry_id, before, after) = row?;
                    if !before.trim().is_empty() && !after.trim().is_empty() && before != after {
                        let list = samples_by_entry.entry(entry_id).or_default();
                        let pair = (before, after);
                        if !list.contains(&pair) {
                            list.push(pair);
                        }
                    }
                }
            }

            let mut insert_rec = tx.prepare(
                "INSERT OR IGNORE INTO nsh_history_records (id, created_at, payload_json) VALUES (?1, ?2, ?3)",
            )?;
            let mut insert_id_map = tx.prepare(
                "INSERT OR IGNORE INTO nsh_formal_id_map (record_id, formal_id) VALUES (?1, ?2)",
            )?;
            for FormalHistoryRow {
                raw_id,
                raw_created_at,
                task_kind,
                source_text,
                output_text,
                final_text,
                smart_applied,
                learning_status,
                correction_kind,
                applied_rule_ids_raw,
                smart_input_raw,
                instruction,
                app_name,
                process_name,
                provider_id,
                model_id,
                status,
                error,
                duration_ms,
                audio_path,
                assistant_meta_col,
                final_text_confidence,
                final_text_source,
            } in formal_rows
            {
                let id = parse_or_derive_uuid(&raw_id);
                let created_at = normalize_unix_secs(raw_created_at);
                let kind = formal_task_kind_to_native(&task_kind);
                let native_status = formal_status_to_native(&status);
                let is_ask = task_kind.trim() == "ask" || kind == "智能助手";
                let is_edit = task_kind.trim() == "editSelection" || kind == "选区编辑";

                let (latest_meta_question, assistant_meta) = if is_ask {
                    parse_formal_assistant_meta(
                        assistant_meta_col.as_deref(),
                        &instruction,
                        &provider_id,
                        &model_id,
                        &output_text,
                    )
                } else {
                    (None, String::new())
                };

                let (text, original) = match final_text
                    .as_deref()
                    .filter(|ft| !ft.is_empty() && *ft != output_text)
                {
                    Some(ft) => (ft.to_owned(), output_text.clone()),
                    None => (output_text.clone(), String::new()),
                };

                let source = if is_ask {
                    latest_meta_question
                        .filter(|q| !q.trim().is_empty())
                        .or_else(|| {
                            let trimmed = instruction.trim();
                            (!trimmed.is_empty() && !trimmed.starts_with('{'))
                                .then(|| trimmed.to_owned())
                        })
                        .unwrap_or(source_text)
                } else if is_edit {
                    if !source_text.is_empty() {
                        source_text
                    } else {
                        instruction
                    }
                } else if !source_text.is_empty()
                    && (source_text != output_text || output_text.is_empty())
                {
                    source_text
                } else {
                    String::new()
                };

                let resolved_app = if !app_name.trim().is_empty() {
                    app_name
                } else {
                    process_name
                };
                let (smart_input, smart_output) =
                    parse_formal_smart_input(smart_input_raw.as_deref());
                let applied_rule_ids: Vec<uuid::Uuid> =
                    serde_json::from_str::<Vec<String>>(&applied_rule_ids_raw)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| parse_or_derive_uuid(&s))
                        .collect();
                let pairs = samples_by_entry.remove(&raw_id).unwrap_or_default();

                let payload = MigratedRecordPayload {
                    id,
                    kind,
                    status: native_status,
                    text,
                    created_at,
                    spoken_ms: duration_ms.max(0) as u64,
                    source,
                    original,
                    app_name: resolved_app,
                    audio_file: formal_audio_path_to_filename(audio_path.as_deref()),
                    smart_input,
                    smart_output,
                    error: error.unwrap_or_default(),
                    smart_processing_applied: smart_applied != 0,
                    final_text_confidence: final_text_confidence.unwrap_or_default(),
                    final_text_source: final_text_source.unwrap_or_default(),
                    correction_kind: correction_kind.unwrap_or_default(),
                    assistant_meta,
                    applied_rule_ids,
                    learning: formal_learning_status_to_native(&learning_status),
                    pairs,
                    stats_excluded: false,
                };
                let json = serde_json::to_string(&payload).map_err(|e| {
                    OpenDbError::Other(format!("序列化迁移历史记录（{raw_id}）失败：{e}"))
                })?;
                serde_json::from_str::<Record>(&json).map_err(|e| {
                    OpenDbError::Other(format!("校验迁移历史记录（{raw_id}）失败：{e}"))
                })?;
                let record_id_str = id.to_string();
                insert_rec.execute(params![&record_id_str, created_at, json])?;
                insert_id_map.execute(params![&record_id_str, &raw_id])?;
            }
        }
    }

    // 2. 增量同步正式版 correction_rules 至 nsh_learned_rules（跳过已存在规则与已删除墓碑）
    if table_exists(tx, "correction_rules")? {
        let existing_rules: HashSet<String> = {
            let mut stmt = tx.prepare("SELECT id FROM nsh_learned_rules")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<HashSet<_>, _>>()?
        };
        let mapped_formal_rules: HashSet<String> = {
            let mut stmt = tx.prepare("SELECT formal_id FROM nsh_formal_rule_id_map")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<HashSet<_>, _>>()?
        };
        let rule_tombstones: HashSet<String> = {
            let mut stmt = tx.prepare(
                "SELECT formal_id FROM nsh_formal_tombstones WHERE formal_id LIKE 'rule:%'",
            )?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<HashSet<_>, _>>()?
        };
        let formal_rules = {
            let mut stmt = tx.prepare(
                "SELECT id, before_text, after_text, app_name, scope, origin, status,
                        evidence_count, confirmed_count, negative_count, created_at, updated_at, last_used_at
                 FROM correction_rules
                 ORDER BY created_at DESC",
            )?;
            let mapped = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i64>(10)?,
                    row.get::<_, Option<i64>>(11)?,
                    row.get::<_, Option<i64>>(12)?,
                ))
            })?;
            mapped.collect::<Result<Vec<_>, _>>()?
        };
        let mut insert_rule = tx.prepare(
            "INSERT OR IGNORE INTO nsh_learned_rules (id, created_at, payload_json) VALUES (?1, ?2, ?3)",
        )?;
        let mut insert_rule_map = tx.prepare(
            "INSERT OR IGNORE INTO nsh_formal_rule_id_map (formal_id, rule_id) VALUES (?1, ?2)",
        )?;
        for (
            raw_id,
            before_text,
            after_text,
            app_name,
            scope,
            origin,
            status,
            evidence_count,
            confirmed_count,
            negative_count,
            created_at,
            updated_at,
            last_used_at,
        ) in formal_rules
        {
            if status.trim().eq_ignore_ascii_case("rejected") {
                continue;
            }
            if before_text.trim().is_empty()
                || after_text.trim().is_empty()
                || before_text == after_text
            {
                continue;
            }
            if mapped_formal_rules.contains(&raw_id) {
                continue;
            }
            let id = parse_or_derive_uuid(&raw_id);
            let id_str = id.to_string();
            if existing_rules.contains(&id_str)
                || rule_tombstones.contains(&format!("rule:{id_str}"))
            {
                continue;
            }
            let created_secs = normalize_unix_secs(created_at);
            let (active, candidate) = match status.trim().to_ascii_lowercase().as_str() {
                "active" => (true, false),
                "candidate" => (false, true),
                _ => (false, false),
            };
            let norm_scope = if scope.trim().eq_ignore_ascii_case("global") {
                "global".to_owned()
            } else {
                "app".to_owned()
            };
            let norm_origin = if origin.trim().eq_ignore_ascii_case("manual") {
                "manual".to_owned()
            } else {
                "observed".to_owned()
            };
            let seen_apps = if !app_name.trim().is_empty() {
                vec![app_name.trim().to_owned()]
            } else {
                Vec::new()
            };
            let rule = LearnedRule {
                id,
                record_id: None,
                pairs: vec![(before_text, after_text)],
                app_name,
                scope: norm_scope,
                scope_locked_app: false,
                origin: norm_origin,
                active,
                candidate,
                evidence_count: evidence_count.max(0) as u32,
                confirmed_count: confirmed_count.max(0) as u32,
                negative_count: negative_count.max(0) as u32,
                created_at: created_secs,
                updated_at: updated_at.filter(|&v| v > 0).map(normalize_unix_secs),
                last_used_at: last_used_at.map(normalize_unix_secs),
                seen_apps,
            };
            let json = serde_json::to_string(&rule).map_err(|e| {
                OpenDbError::Other(format!("序列化迁移学习规则（{raw_id}）失败：{e}"))
            })?;
            insert_rule.execute(params![&id_str, created_secs, json])?;
            insert_rule_map.execute(params![&raw_id, &id_str])?;
        }
    }

    // 3. 合并正式版 usage_totals 至 nsh_usage_totals（与现有统计取大值，绝不丢数也不重复翻倍）
    if table_exists(tx, "usage_totals")? {
        let formal_totals: Option<(i64, i64, i64, i64)> = tx
            .query_row(
                "SELECT successful_actions, output_chars, spoken_duration_ms, estimated_time_saved_ms
                 FROM usage_totals WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        if let Some((f_actions, f_chars, f_spoken, f_saved)) = formal_totals {
            let existing: Option<(i64, i64, i64, i64)> = tx
                .query_row(
                    "SELECT actions, chars, spoken_ms, saved_ms FROM nsh_usage_totals WHERE id = 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?;
            let (actions, chars, spoken, saved) = match existing {
                Some((e_a, e_c, e_sp, e_sa)) => (
                    e_a.max(f_actions).max(0),
                    e_c.max(f_chars).max(0),
                    e_sp.max(f_spoken).max(0),
                    e_sa.max(f_saved).max(0),
                ),
                None => (
                    f_actions.max(0),
                    f_chars.max(0),
                    f_spoken.max(0),
                    f_saved.max(0),
                ),
            };
            tx.execute(
                "INSERT INTO nsh_usage_totals (id, actions, chars, spoken_ms, saved_ms)
                 VALUES (1, ?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET
                   actions = excluded.actions,
                   chars = excluded.chars,
                   spoken_ms = excluded.spoken_ms,
                   saved_ms = excluded.saved_ms",
                params![actions, chars, spoken, saved],
            )?;
        }
    }

    // 4. 仅迁移 status='draft' 的正式版表达偏好草稿（status='active' 直接供 Preferences.expression 承接，绝不降级成草稿）
    if table_exists(tx, "preference_profiles")? && !is_formal_draft_cleared(tx)? {
        let existing_draft: String = tx
            .query_row(
                "SELECT draft_text FROM nsh_preference_draft WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default();
        if existing_draft.trim().is_empty() {
            let formal_draft: Option<String> = tx
                .query_row(
                    "SELECT summary_text FROM preference_profiles
                     WHERE status = 'draft' AND trim(summary_text) != ''
                     ORDER BY created_at DESC LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(summary) = formal_draft.filter(|s| !s.trim().is_empty()) {
                tx.execute(
                    "INSERT INTO nsh_preference_draft (id, draft_text) VALUES (1, ?1)
                     ON CONFLICT(id) DO UPDATE SET draft_text = excluded.draft_text",
                    params![summary],
                )?;
            }
        }
    }

    Ok(())
}

fn migrate_formal_v2_in_tx(conn: &mut Connection) -> Result<(), OpenDbError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if is_formal_v2_migrated(&tx)? {
        tx.commit()?;
        return Ok(());
    }
    sync_formal_tables_in_tx(&tx)?;
    tx.execute(
        "INSERT OR REPLACE INTO nsh_schema_meta (key, value) VALUES (?1, '1')",
        params![META_FORMAL_V2_MIGRATED],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO nsh_schema_meta (key, value) VALUES (?1, '1')",
        params![META_FORMAL_LEARNING_BACKFILLED],
    )?;
    tx.commit()?;
    Ok(())
}

fn backfill_nsh_to_formal_in_tx(conn: &mut Connection) -> Result<(), rusqlite::Error> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if is_formal_v2_migrated(&tx)? {
        tx.commit()?;
        return Ok(());
    }
    let existing_jsons: Vec<String> = {
        let mut stmt = tx.prepare("SELECT payload_json FROM nsh_history_records ORDER BY created_at DESC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for raw in existing_jsons {
        if let Ok(rec) = serde_json::from_str::<Record>(&raw) {
            upsert_formal_history_entry(&tx, &rec, &raw)?;
        }
    }
    let existing_rule_jsons: Vec<String> = {
        let mut stmt = tx.prepare("SELECT payload_json FROM nsh_learned_rules ORDER BY created_at DESC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for raw in existing_rule_jsons {
        if let Ok(rule) = serde_json::from_str::<LearnedRule>(&raw) {
            upsert_formal_correction_rule(&tx, &rule)?;
        }
    }
    let existing_draft = load_expression_draft(&tx)?;
    if !existing_draft.trim().is_empty() {
        sync_formal_expression_draft(&tx, &existing_draft)?;
    }
    if let Some(totals) = load_totals(&tx)? {
        upsert_formal_usage_totals(&tx, totals)?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO nsh_schema_meta (key, value) VALUES (?1, '1')",
        params![META_FORMAL_V2_MIGRATED],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO nsh_schema_meta (key, value) VALUES (?1, '1')",
        params![META_FORMAL_LEARNING_BACKFILLED],
    )?;
    tx.commit()?;
    Ok(())
}

fn backfill_formal_learning_v1_in_tx(conn: &mut Connection) -> Result<(), rusqlite::Error> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if is_formal_learning_backfilled(&tx)? {
        tx.commit()?;
        return Ok(());
    }
    let existing_rules: Vec<(String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT id, payload_json FROM nsh_learned_rules ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let existing_nsh_ids: HashSet<String> =
        existing_rules.iter().map(|(id, _)| id.clone()).collect();
    // 先按 parse_or_derive_uuid 补建既有 correction_rules 与 nsh_learned_rules 的映射，
    // 确保回填时原位更新非 UUID formal_id，且删除旧规则时可同步删净正式表。
    if table_exists(&tx, "correction_rules")? && !existing_nsh_ids.is_empty() {
        let formal_ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM correction_rules")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut insert_map = tx.prepare(
            "INSERT OR IGNORE INTO nsh_formal_rule_id_map (formal_id, rule_id) VALUES (?1, ?2)",
        )?;
        for formal_id in formal_ids {
            let derived_id = parse_or_derive_uuid(&formal_id).to_string();
            if existing_nsh_ids.contains(&derived_id) {
                insert_map.execute(params![&formal_id, &derived_id])?;
            }
        }
    }
    let mut parsed_rules: Vec<LearnedRule> = existing_rules
        .iter()
        .filter_map(|(_, raw)| serde_json::from_str::<LearnedRule>(raw).ok())
        .collect();
    backfill_rule_updated_at_from_formal(&tx, &mut parsed_rules)?;
    for rule in &parsed_rules {
        upsert_formal_correction_rule(&tx, rule)?;
    }
    let existing_draft = load_expression_draft(&tx)?;
    if !existing_draft.trim().is_empty() {
        sync_formal_expression_draft(&tx, &existing_draft)?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO nsh_schema_meta (key, value) VALUES (?1, '1')",
        params![META_FORMAL_LEARNING_BACKFILLED],
    )?;
    tx.commit()?;
    Ok(())
}

fn upsert_formal_history_entry(
    conn: &Connection,
    rec: &Record,
    rec_json: &str,
) -> Result<(), rusqlite::Error> {
    let entry_id = formal_entry_id(conn, &rec.id)?;
    let task_kind = native_kind_to_formal(&rec.kind);
    let status = native_status_to_formal(&rec.status);
    let (output_text, final_text): (&str, Option<&str>) = if !rec.original.is_empty() {
        (&rec.original, Some(rec.text.as_str()))
    } else {
        (&rec.text, None)
    };
    let source_text: &str = if !rec.source.is_empty() {
        &rec.source
    } else {
        output_text
    };
    let smart_applied = rec.smart_processing_applied
        || task_kind == "ask"
        || (!rec.source.is_empty() && rec.source != output_text);
    let instruction: &str = if task_kind == "ask" {
        &rec.source
    } else {
        ""
    };
    let error: Option<&str> = (!rec.error.is_empty()).then_some(rec.error.as_str());
    let audio_path: Option<String> =
        (!rec.audio_file.is_empty()).then(|| format!("history-audio/{}", rec.audio_file));
    let assistant_meta =
        build_formal_assistant_meta_json(conn, &entry_id, &task_kind, rec, output_text);
    let final_conf: Option<&str> =
        (!rec.final_text_confidence.is_empty()).then_some(rec.final_text_confidence.as_str());
    let final_src: Option<&str> =
        (!rec.final_text_source.is_empty()).then_some(rec.final_text_source.as_str());
    let corr_kind: Option<&str> =
        (!rec.correction_kind.is_empty()).then_some(rec.correction_kind.as_str());
    let applied_ids = serde_json::to_string(
        &rec.applied_rule_ids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".into());
    // 旧版 clear_learning_memory 会对本列执行 SQLite json_remove，非空时必须始终写入合法 JSON。
    let smart_input = encode_formal_smart_input(&rec.smart_input, &rec.smart_output);
    let learning_status = serde_json::from_str::<RecordLearningExtract>(rec_json)
        .ok()
        .map(|x| x.learning.trim().to_ascii_lowercase())
        .filter(|s| matches!(s.as_str(), "pending" | "candidate" | "active" | "disabled" | "rejected"))
        .unwrap_or_else(|| "none".into());

    conn.execute(
        "INSERT INTO history_entries
         (id, created_at, task_kind, source_text, output_text, final_text,
          final_text_confidence, final_text_source, smart_processing_applied,
          learning_status, correction_kind, applied_rule_ids, smart_input,
          instruction, app_name, process_name, provider_id, model_id,
          status, error, duration_ms, audio_path, assistant_meta)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, '', '', '', ?16, ?17, ?18, ?19, ?20)
         ON CONFLICT(id) DO UPDATE SET
           created_at = excluded.created_at,
           task_kind = excluded.task_kind,
           source_text = excluded.source_text,
           output_text = excluded.output_text,
           final_text = excluded.final_text,
           final_text_confidence = excluded.final_text_confidence,
           final_text_source = excluded.final_text_source,
           smart_processing_applied = excluded.smart_processing_applied,
           learning_status = excluded.learning_status,
           correction_kind = excluded.correction_kind,
           applied_rule_ids = excluded.applied_rule_ids,
           smart_input = excluded.smart_input,
           instruction = excluded.instruction,
           app_name = excluded.app_name,
           status = excluded.status,
           error = excluded.error,
           duration_ms = excluded.duration_ms,
           audio_path = excluded.audio_path,
           assistant_meta = excluded.assistant_meta",
        params![
            entry_id,
            rec.created_at,
            task_kind,
            source_text,
            output_text,
            final_text,
            final_conf,
            final_src,
            i64::from(smart_applied),
            learning_status,
            corr_kind,
            applied_ids,
            smart_input,
            instruction,
            rec.app_name,
            status,
            error,
            rec.spoken_ms as i64,
            audio_path,
            assistant_meta,
        ],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO nsh_formal_id_map (record_id, formal_id) VALUES (?1, ?2)",
        params![rec.id.to_string(), &entry_id],
    )?;
    conn.execute(
        "DELETE FROM nsh_formal_tombstones WHERE formal_id = ?1",
        params![&entry_id],
    )?;
    Ok(())
}

fn upsert_formal_usage_totals(conn: &Connection, totals: UsageTotals) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO usage_totals (id, successful_actions, output_chars, spoken_duration_ms, estimated_time_saved_ms)
         VALUES (1, ?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET
           successful_actions = excluded.successful_actions,
           output_chars = excluded.output_chars,
           spoken_duration_ms = excluded.spoken_duration_ms,
           estimated_time_saved_ms = excluded.estimated_time_saved_ms",
        params![
            totals.actions as i64,
            totals.chars as i64,
            totals.spoken_ms as i64,
            totals.saved_ms as i64,
        ],
    )?;
    Ok(())
}

fn open_connection(path: &Path) -> Result<Connection, OpenDbError> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA busy_timeout=3000;")?;
    let already_migrated = is_formal_v2_migrated(&conn)?;
    let has_formal = !already_migrated && has_any_formal_table(&conn)?;
    if has_formal {
        // 任何 schema/数据变更前先做原子在线备份（拒绝符号链接，不覆盖已有有效备份）。
        backup_before_formal_migration(path, &conn)?;
    }
    ensure_schema(&conn)?;
    if has_formal {
        migrate_formal_v2_in_tx(&mut conn)?;
    } else if !already_migrated {
        backfill_nsh_to_formal_in_tx(&mut conn)?;
    } else {
        if !is_formal_learning_backfilled(&conn)? {
            backfill_formal_learning_v1_in_tx(&mut conn)?;
        }
        if has_pending_formal_incremental_sync(&conn)? {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            sync_formal_tables_in_tx(&tx)?;
            tx.commit()?;
        }
    }
    if std::fs::metadata(wal_path_for(path))
        .map(|m| m.len())
        .unwrap_or(0)
        > WAL_AUTO_TRUNCATE_THRESHOLD_BYTES
    {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    Ok(conn)
}

fn drop_cached_connection_for(path: &Path) {
    let key = normalize_db_path(path);
    let mut slot = lock_cached();
    if slot.as_ref().is_some_and(|(p, _)| *p == key) {
        slot.take();
    }
}

fn with_connection<T>(
    path: &Path,
    f: impl FnOnce(&mut Connection) -> Result<T, String>,
) -> Result<T, String> {
    let key = normalize_db_path(path);
    let mut slot = lock_cached();
    let reuse = slot.as_ref().is_some_and(|(p, _)| *p == key);
    if !reuse {
        slot.take();
        let conn = open_connection(path).map_err(|e| format!("打开历史数据库失败：{e}"))?;
        *slot = Some((key, conn));
    }
    let result = {
        let (_, conn) = slot.as_mut().expect("cached sqlite connection");
        f(conn)
    };
    if result.is_err() {
        slot.take();
    }
    result
}

fn quarantine_corrupt_db(path: &Path) -> String {
    drop_cached_connection_for(path);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let backup = path.with_file_name(format!("{HISTORY_DB_FILE}.corrupt-{ts}"));
    let _ = std::fs::rename(path, &backup);
    // 将 -wal/-shm 随主库一并重命名备份，避免丢失尚未 checkpoint 的历史数据。
    for suffix in ["-wal", "-shm"] {
        let sidecar = path.with_file_name(format!("{HISTORY_DB_FILE}{suffix}"));
        if sidecar.exists() {
            let sidecar_backup =
                path.with_file_name(format!("{HISTORY_DB_FILE}{suffix}.corrupt-{ts}"));
            let _ = std::fs::rename(&sidecar, &sidecar_backup);
        }
    }
    let notice = format!(
        "历史数据库异常，已自动重建空库并将原文件备份为 {}",
        backup
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("history.sqlite3.corrupt")
    );
    if let Some(dir) = path.parent() {
        let _ = std::fs::write(
            dir.join(RECOVERY_NOTICE_FILE),
            serde_json::json!({
                "notice": notice,
                "message": notice,
                "createdAt": ts,
            })
            .to_string(),
        );
    }
    notice
}

fn read_recovery_notice(dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(dir.join(RECOVERY_NOTICE_FILE)).ok()?;
    let val = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
    val.get("notice")
        .or_else(|| val.get("message"))
        .and_then(|n| n.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn load_from(dir: &Path) -> LoadedHistoryDb {
    let path = db_path_in(dir);
    let mut recovery_notice = read_recovery_notice(dir);
    let key = normalize_db_path(&path);
    let mut slot = lock_cached();
    let read_all = |conn: &Connection| -> Result<
        (
            Vec<Record>,
            Vec<LearnedRule>,
            Option<UsageTotals>,
            String,
            Option<String>,
        ),
        rusqlite::Error,
    > {
        let records = load_records(conn)?;
        let learned = load_rules(conn)?;
        let totals = load_totals(conn)?;
        let expression_draft = load_expression_draft(conn)?;
        let active_expression = load_formal_active_expression_if_unimported(conn)?;
        Ok((records, learned, totals, expression_draft, active_expression))
    };

    if slot.as_ref().is_some_and(|(p, _)| *p == key) {
        let (_, conn) = slot.as_mut().expect("cached sqlite connection");
        let sync_ok = match has_pending_formal_incremental_sync(conn) {
            Ok(true) => (|| -> Result<(), OpenDbError> {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                sync_formal_tables_in_tx(&tx)?;
                tx.commit()?;
                Ok(())
            })()
            .is_ok(),
            Ok(false) => true,
            Err(_) => false,
        };
        if sync_ok {
            if let Ok((records, learned, totals, expression_draft, active_expression)) =
                read_all(conn)
            {
                return LoadedHistoryDb {
                    records,
                    learned,
                    totals,
                    expression_draft,
                    active_expression,
                    recovery_notice,
                    writable: true,
                };
            }
        }
        // 复用连接异常或底层文件已变，丢弃脏句柄后走完整冷开与损坏恢复逻辑。
        slot.take();
    } else {
        slot.take();
    }

    let open_and_read = |slot: &mut Option<(PathBuf, Connection)>| -> Result<_, OpenDbError> {
        let conn = open_connection(&path)?;
        let loaded = read_all(&conn)?;
        *slot = Some((key.clone(), conn));
        Ok(loaded)
    };

    let loaded = match open_and_read(&mut slot) {
        Ok(data) => data,
        Err(err) if err.is_corrupt() => {
            drop(slot);
            let notice = quarantine_corrupt_db(&path);
            recovery_notice = Some(notice);
            let mut retry_slot = lock_cached();
            match open_and_read(&mut retry_slot) {
                Ok(data) => data,
                Err(retry_err) => {
                    return LoadedHistoryDb {
                        recovery_notice: Some(format!(
                            "{}（重建后仍无法打开：{retry_err}）",
                            recovery_notice.unwrap_or_default()
                        )),
                        writable: false,
                        ..Default::default()
                    };
                }
            }
        }
        Err(err) => {
            return LoadedHistoryDb {
                recovery_notice: Some(format!(
                    "历史数据库打开或迁移失败，已切换为只读保护：{err}"
                )),
                writable: false,
                ..Default::default()
            };
        }
    };
    let (records, learned, totals, expression_draft, active_expression) = loaded;
    LoadedHistoryDb {
        records,
        learned,
        totals,
        expression_draft,
        active_expression,
        recovery_notice,
        writable: true,
    }
}

pub fn dismiss_recovery_notice(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(RECOVERY_NOTICE_FILE));
}

fn load_records(conn: &Connection) -> Result<Vec<Record>, rusqlite::Error> {
    let mut stmt =
        conn.prepare("SELECT payload_json FROM nsh_history_records ORDER BY created_at DESC")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let raw = row?;
        if let Ok(mut rec) = serde_json::from_str::<Record>(&raw) {
            rec.mark_persisted_loaded();
            out.push(rec);
        }
    }
    Ok(out)
}

fn backfill_rule_updated_at_from_formal(
    conn: &Connection,
    rules: &mut [LearnedRule],
) -> Result<(), rusqlite::Error> {
    if !rules.iter().any(|r| r.updated_at.is_none()) || !table_exists(conn, "correction_rules")? {
        return Ok(());
    }
    if !table_columns(conn, "correction_rules")?.contains("updated_at") {
        return Ok(());
    }
    let mut updated_by_rule_id = std::collections::HashMap::<String, i64>::new();
    let has_map = table_exists(conn, "nsh_formal_rule_id_map")?;
    let mut stmt = if has_map {
        conn.prepare(
            "SELECT c.id, m.rule_id, c.updated_at
             FROM correction_rules c
             LEFT JOIN nsh_formal_rule_id_map m ON m.formal_id = c.id
             WHERE c.updated_at > 0",
        )?
    } else {
        conn.prepare("SELECT id, NULL, updated_at FROM correction_rules WHERE updated_at > 0")?
    };
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (formal_id, mapped_rule_id, updated_at) = row?;
        let rule_id =
            mapped_rule_id.unwrap_or_else(|| parse_or_derive_uuid(&formal_id).to_string());
        let norm = normalize_unix_secs(updated_at);
        updated_by_rule_id
            .entry(rule_id)
            .and_modify(|cur| *cur = (*cur).max(norm))
            .or_insert(norm);
    }
    for rule in rules.iter_mut() {
        if rule.updated_at.is_none()
            && let Some(&ts) = updated_by_rule_id.get(&rule.id.to_string())
        {
            rule.updated_at = Some(ts);
        }
    }
    Ok(())
}

fn load_rules(conn: &Connection) -> Result<Vec<LearnedRule>, rusqlite::Error> {
    let mut stmt =
        conn.prepare("SELECT payload_json FROM nsh_learned_rules ORDER BY created_at DESC")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let raw = row?;
        if let Ok(rule) = serde_json::from_str::<LearnedRule>(&raw) {
            out.push(rule);
        }
    }
    backfill_rule_updated_at_from_formal(conn, &mut out)?;
    Ok(out)
}

fn load_totals(conn: &Connection) -> Result<Option<UsageTotals>, rusqlite::Error> {
    conn.query_row(
        "SELECT actions, chars, spoken_ms, saved_ms FROM nsh_usage_totals WHERE id = 1",
        [],
        |row| {
            Ok(UsageTotals {
                actions: row.get::<_, i64>(0)?.max(0) as u64,
                chars: row.get::<_, i64>(1)?.max(0) as u64,
                spoken_ms: row.get::<_, i64>(2)?.max(0) as u64,
                saved_ms: row.get::<_, i64>(3)?.max(0) as u64,
            })
        },
    )
    .optional()
}

fn load_expression_draft(conn: &Connection) -> Result<String, rusqlite::Error> {
    conn.query_row(
        "SELECT draft_text FROM nsh_preference_draft WHERE id = 1",
        [],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map(|opt| opt.unwrap_or_default())
}

fn load_formal_active_expression_if_unimported(
    conn: &Connection,
) -> Result<Option<String>, rusqlite::Error> {
    let already: Option<String> = conn
        .query_row(
            "SELECT value FROM nsh_schema_meta WHERE key = ?1",
            params![META_ACTIVE_EXPRESSION_IMPORTED],
            |row| row.get(0),
        )
        .optional()?;
    if already.as_deref() == Some("1") || !table_exists(conn, "preference_profiles")? {
        return Ok(None);
    }
    let summary: Option<String> = conn
        .query_row(
            "SELECT summary_text FROM preference_profiles
             WHERE status = 'active' AND trim(summary_text) != ''
             ORDER BY COALESCE(confirmed_at, created_at) DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(summary
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty()))
}

/// 只读探测指定数据目录中正式版 `history.sqlite3` 是否存在尚未导入的已确认表达偏好（`status = 'active'`）。
pub fn read_formal_active_expression(dir: &Path) -> Option<String> {
    let path = db_path_in(dir);
    if !path.is_file() {
        return None;
    }
    let conn = Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    let _ = conn.execute_batch("PRAGMA busy_timeout=1000;");
    if table_exists(&conn, "nsh_schema_meta").unwrap_or(false) {
        let already: Option<String> = conn
            .query_row(
                "SELECT value FROM nsh_schema_meta WHERE key = ?1",
                params![META_ACTIVE_EXPRESSION_IMPORTED],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten();
        if already.as_deref() == Some("1") {
            return None;
        }
    }
    if !table_exists(&conn, "preference_profiles").unwrap_or(false) {
        return None;
    }
    conn.query_row(
        "SELECT summary_text FROM preference_profiles
         WHERE status = 'active' AND trim(summary_text) != ''
         ORDER BY COALESCE(confirmed_at, created_at) DESC LIMIT 1",
        [],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .map(|s| s.trim().to_owned())
    .filter(|s| !s.is_empty())
}

pub fn mark_active_expression_imported(dir: &Path) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        conn.execute(
            "INSERT OR REPLACE INTO nsh_schema_meta (key, value) VALUES (?1, '1')",
            params![META_ACTIVE_EXPRESSION_IMPORTED],
        )
        .map_err(|e| format!("记录表达偏好导入标记失败：{e}"))?;
        Ok(())
    })
}

fn upsert_formal_correction_rule(
    conn: &Connection,
    rule: &LearnedRule,
) -> Result<(), rusqlite::Error> {
    let rule_id_str = rule.id.to_string();
    let existing_mapped: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT formal_id FROM nsh_formal_rule_id_map WHERE rule_id = ?1 ORDER BY length(formal_id) ASC, formal_id ASC",
        )?;
        let rows = stmt.query_map(params![&rule_id_str], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let base_formal_id = existing_mapped
        .iter()
        .find(|fid| !fid.contains(':'))
        .or_else(|| existing_mapped.first())
        .cloned()
        .unwrap_or_else(|| rule_id_str.clone());

    let scope = if rule.scope.trim().eq_ignore_ascii_case("global") {
        "global"
    } else {
        "app"
    };
    let scoped_app = if scope == "global" {
        ""
    } else {
        rule.app_name.trim()
    };
    let origin = if rule.origin.trim().eq_ignore_ascii_case("manual") {
        "manual"
    } else {
        "observed"
    };
    let status = if rule.active {
        "active"
    } else if rule.candidate {
        "candidate"
    } else {
        "disabled"
    };
    let created_at = normalize_unix_secs(rule.created_at);
    let last_used_at = rule.last_used_at.map(normalize_unix_secs);
    let updated_at = rule
        .updated_at
        .filter(|&ts| ts > 0)
        .map(normalize_unix_secs)
        .or_else(|| last_used_at.filter(|&ts| ts > 0))
        .unwrap_or_else(|| {
            if created_at > 0 {
                created_at
            } else {
                now_unix_secs()
            }
        })
        .max(created_at);

    let mut kept_formal_ids = HashSet::new();
    for (idx, (before, after)) in rule
        .pairs
        .iter()
        .filter(|(b, a)| !b.trim().is_empty() && !a.trim().is_empty() && b != a)
        .enumerate()
    {
        let formal_id = if idx == 0 {
            base_formal_id.clone()
        } else {
            format!("{base_formal_id}:{idx}")
        };
        let norm_before = normalize_formal_rule_text(before);
        let norm_after = normalize_formal_rule_text(after);
        let pair_key = formal_hash_key(&[&norm_before, &norm_after]);
        let rule_key = formal_hash_key(&[&pair_key, scope, &scoped_app.to_ascii_lowercase()]);

        conn.execute(
            "DELETE FROM correction_rules WHERE rule_key = ?1 AND id != ?2",
            params![&rule_key, &formal_id],
        )?;
        conn.execute(
            "INSERT INTO correction_rules
             (id, pair_key, rule_key, before_text, after_text, app_name, scope, origin, status,
              evidence_count, confirmed_count, negative_count, created_at, updated_at, last_used_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(id) DO UPDATE SET
               pair_key = excluded.pair_key,
               rule_key = excluded.rule_key,
               before_text = excluded.before_text,
               after_text = excluded.after_text,
               app_name = excluded.app_name,
               scope = excluded.scope,
               origin = excluded.origin,
               status = excluded.status,
               evidence_count = excluded.evidence_count,
               confirmed_count = excluded.confirmed_count,
               negative_count = excluded.negative_count,
               updated_at = excluded.updated_at,
               last_used_at = excluded.last_used_at",
            params![
                &formal_id,
                &pair_key,
                &rule_key,
                before,
                after,
                scoped_app,
                scope,
                origin,
                status,
                i64::from(rule.evidence_count),
                i64::from(rule.confirmed_count),
                i64::from(rule.negative_count),
                created_at,
                updated_at,
                last_used_at,
            ],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO nsh_formal_rule_id_map (formal_id, rule_id) VALUES (?1, ?2)",
            params![&formal_id, &rule_id_str],
        )?;
        kept_formal_ids.insert(formal_id);
    }

    for stale_fid in existing_mapped {
        if !kept_formal_ids.contains(&stale_fid) {
            conn.execute("DELETE FROM correction_rules WHERE id = ?1", params![&stale_fid])?;
            conn.execute(
                "DELETE FROM nsh_formal_rule_id_map WHERE formal_id = ?1",
                params![&stale_fid],
            )?;
        }
    }
    Ok(())
}

fn delete_formal_correction_rule(
    conn: &Connection,
    rule_id: &str,
) -> Result<(), rusqlite::Error> {
    let mapped: Vec<String> = {
        let mut stmt =
            conn.prepare("SELECT formal_id FROM nsh_formal_rule_id_map WHERE rule_id = ?1")?;
        let rows = stmt.query_map(params![rule_id], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    if mapped.is_empty() {
        conn.execute(
            "DELETE FROM correction_rules WHERE id = ?1 OR id LIKE ?2",
            params![rule_id, format!("{rule_id}:%")],
        )?;
    } else {
        for fid in mapped {
            conn.execute("DELETE FROM correction_rules WHERE id = ?1", params![&fid])?;
            conn.execute(
                "DELETE FROM nsh_formal_rule_id_map WHERE formal_id = ?1",
                params![&fid],
            )?;
        }
    }
    Ok(())
}

fn sync_formal_expression_draft(conn: &Connection, draft: &str) -> Result<(), rusqlite::Error> {
    let trimmed = draft.trim();
    if trimmed.is_empty() {
        // 仅移除原生双写的草稿行并置清空标记，保留正式版既有行与已确认 active 行以防回退丢失并防增量同步复活。
        conn.execute(
            "DELETE FROM preference_profiles WHERE id LIKE ?1 AND status = 'draft'",
            params![format!("{NSH_DRAFT_PROFILE_PREFIX}%")],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO nsh_schema_meta (key, value) VALUES (?1, '1')",
            params![META_FORMAL_DRAFT_CLEARED],
        )?;
        return Ok(());
    }
    conn.execute(
        "DELETE FROM nsh_schema_meta WHERE key = ?1",
        params![META_FORMAL_DRAFT_CLEARED],
    )?;
    let existing_draft_id: Option<String> = conn
        .query_row(
            "SELECT id FROM preference_profiles
             WHERE id LIKE ?1 AND status = 'draft'
             ORDER BY CASE WHEN id = ?2 THEN 0 ELSE 1 END, created_at DESC, rowid DESC
             LIMIT 1",
            params![format!("{NSH_DRAFT_PROFILE_PREFIX}%"), NSH_DRAFT_PROFILE_ID],
            |row| row.get(0),
        )
        .optional()?;
    let profile_json = serde_json::json!({ "summary": trimmed }).to_string();
    if let Some(target_id) = existing_draft_id {
        let max_other_created: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(created_at), 0) FROM preference_profiles
                 WHERE status = 'draft' AND id != ?1",
                params![&target_id],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let created_at = now_unix_secs().max(max_other_created.saturating_add(1));
        let updated = conn.execute(
            "UPDATE preference_profiles
             SET scope = 'global',
                 app_name = '',
                 summary_text = ?2,
                 profile_json = ?3,
                 created_at = ?4,
                 confirmed_at = NULL
             WHERE id = ?1 AND status = 'draft'",
            params![&target_id, draft, &profile_json, created_at],
        )?;
        if updated > 0 {
            return Ok(());
        }
    }
    // 若 nsh-draft:global 已被正式版确认为 active（或占用于其他非 draft 状态），绝不覆写它，改为新建独立草稿行。
    let global_occupied: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM preference_profiles WHERE id = ?1)",
        params![NSH_DRAFT_PROFILE_ID],
        |row| row.get::<_, i64>(0).map(|v| v != 0),
    )?;
    let new_id = if global_occupied {
        format!("{NSH_DRAFT_PROFILE_PREFIX}{}", uuid::Uuid::new_v4())
    } else {
        NSH_DRAFT_PROFILE_ID.to_owned()
    };
    let max_other_created: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(created_at), 0) FROM preference_profiles
             WHERE status = 'draft' AND id != ?1",
            params![&new_id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let created_at = now_unix_secs().max(max_other_created.saturating_add(1));
    conn.execute(
        "INSERT INTO preference_profiles
         (id, scope, app_name, summary_text, profile_json, status, sample_count,
          generation_method, created_at, confirmed_at)
         VALUES (?1, 'global', '', ?2, ?3, 'draft', 0, 'llm', ?4, NULL)",
        params![&new_id, draft, &profile_json, created_at],
    )?;
    Ok(())
}

fn replace_learned_rules_with_tombstones(
    tx: &rusqlite::Transaction<'_>,
    rules: &[LearnedRule],
) -> Result<(), String> {
    let existing_ids: Vec<String> = {
        let mut stmt = tx
            .prepare("SELECT id FROM nsh_learned_rules")
            .map_err(|e| format!("查询已有学习规则失败：{e}"))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| format!("读取已有学习规则失败：{e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("收集已有学习规则失败：{e}"))?
    };
    let incoming_ids: HashSet<String> = rules.iter().map(|r| r.id.to_string()).collect();
    {
        let mut ins_tomb = tx
            .prepare("INSERT OR IGNORE INTO nsh_formal_tombstones (formal_id) VALUES (?1)")
            .map_err(|e| format!("准备记录规则删除标记失败：{e}"))?;
        for old_id in existing_ids {
            if !incoming_ids.contains(&old_id) {
                ins_tomb
                    .execute(params![format!("rule:{old_id}")])
                    .map_err(|e| format!("记录规则删除标记失败：{e}"))?;
                delete_formal_correction_rule(tx, &old_id)
                    .map_err(|e| format!("同步删除正式学习规则失败：{e}"))?;
            }
        }
    }
    tx.execute("DELETE FROM nsh_learned_rules", [])
        .map_err(|e| format!("更新学习规则失败：{e}"))?;
    {
        let mut stmt = tx
            .prepare("INSERT OR REPLACE INTO nsh_learned_rules (id, created_at, payload_json) VALUES (?1, ?2, ?3)")
            .map_err(|e| format!("准备写入学习规则失败：{e}"))?;
        let mut del_tomb = tx
            .prepare("DELETE FROM nsh_formal_tombstones WHERE formal_id = ?1")
            .map_err(|e| format!("准备清理规则删除标记失败：{e}"))?;
        for rule in rules {
            let id_str = rule.id.to_string();
            let json = serde_json::to_string(rule).map_err(|e| e.to_string())?;
            stmt.execute(params![&id_str, rule.created_at, json])
                .map_err(|e| format!("保存学习规则失败：{e}"))?;
            del_tomb
                .execute(params![format!("rule:{id_str}")])
                .map_err(|e| format!("清理规则删除标记失败：{e}"))?;
            upsert_formal_correction_rule(tx, rule)
                .map_err(|e| format!("同步写入正式学习规则失败：{e}"))?;
        }
    }
    Ok(())
}

pub fn save_expression_draft(dir: &Path, draft: &str) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let tx = conn
            .transaction()
            .map_err(|e| format!("写入表达偏好草稿事务失败：{e}"))?;
        tx.execute(
            "INSERT INTO nsh_preference_draft (id, draft_text) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET draft_text = excluded.draft_text",
            params![draft],
        )
        .map_err(|e| format!("保存表达偏好草稿失败：{e}"))?;
        sync_formal_expression_draft(&tx, draft)
            .map_err(|e| format!("同步正式表达偏好草稿失败：{e}"))?;
        tx.commit()
            .map_err(|e| format!("提交表达偏好草稿失败：{e}"))
    })
}

/// 在单事务内原子提交历史记录增删改与学习规则全量快照，并同步正式版 `history_entries` 表。
pub fn commit_history_and_rules(
    dir: &Path,
    delete_id: Option<uuid::Uuid>,
    upsert_records: &[Record],
    rules: Option<&[LearnedRule]>,
) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let tx = conn.transaction().map_err(|e| format!("写入历史事务失败：{e}"))?;
        if let Some(id) = delete_id {
            let id_str = id.to_string();
            let formal_id = formal_entry_id(&tx, &id)
                .map_err(|e| format!("查询正式历史映射失败：{e}"))?;
            tx.execute(
                "INSERT OR IGNORE INTO nsh_formal_tombstones (formal_id) VALUES (?1)",
                params![&formal_id],
            )
            .map_err(|e| format!("记录正式历史删除标记失败：{e}"))?;
            tx.execute(
                "DELETE FROM nsh_history_records WHERE id = ?1",
                params![&id_str],
            )
            .map_err(|e| format!("删除历史记录失败：{e}"))?;
            tx.execute(
                "DELETE FROM history_entries WHERE id = ?1",
                params![&formal_id],
            )
            .map_err(|e| format!("同步删除正式历史记录失败：{e}"))?;
            tx.execute(
                "DELETE FROM nsh_formal_id_map WHERE record_id = ?1",
                params![&id_str],
            )
            .map_err(|e| format!("清理正式历史映射失败：{e}"))?;
        }
        if !upsert_records.is_empty() {
            let mut stmt = tx
                .prepare("INSERT OR REPLACE INTO nsh_history_records (id, created_at, payload_json) VALUES (?1, ?2, ?3)")
                .map_err(|e| format!("准备写入历史失败：{e}"))?;
            for rec in upsert_records.iter().filter(|r| !r.is_transient()) {
                let json = serde_json::to_string(rec).map_err(|e| e.to_string())?;
                stmt.execute(params![rec.id.to_string(), rec.created_at, &json])
                    .map_err(|e| format!("保存历史记录失败：{e}"))?;
                upsert_formal_history_entry(&tx, rec, &json)
                    .map_err(|e| format!("同步正式历史记录失败：{e}"))?;
            }
        }
        if let Some(rules) = rules {
            replace_learned_rules_with_tombstones(&tx, rules)?;
        }
        tx.commit().map_err(|e| format!("提交历史与学习记录失败：{e}"))
    })
}

/// 回退旧版前用单条 SQL 将 `history_entries.smart_input` 中存量非 JSON 值转为合法 JSON，
/// 已合法的 JSON 与 NULL 保持原样；若数据库打开或更新失败则返回错误以中止回退。
pub fn normalize_formal_smart_input_json(dir: &Path) -> Result<(), String> {
    let path = db_path_in(dir);
    if !path.exists() {
        return Ok(());
    }
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&path, |conn| {
        if !table_exists(conn, "history_entries").unwrap_or(false) {
            return Ok(());
        }
        conn.execute(
            "UPDATE history_entries
             SET smart_input = CASE
                 WHEN TRIM(smart_input) = '' THEN NULL
                 ELSE json_object('input', smart_input)
             END
             WHERE smart_input IS NOT NULL
               AND NOT json_valid(smart_input)",
            [],
        )
        .map_err(|e| format!("转换历史库 smart_input 为合法 JSON 失败：{e}"))?;
        Ok(())
    })
}

/// 在单事务内原子清空全部历史记录与学习规则，并同步清空正式版 `history_entries` 与 `correction_rules`。
/// 事务一旦提交即视为清空成功；若后续清理 MCP 明文快照失败，返回 `Ok(Some(warning))` 供上层单独提示。
pub fn clear_all_history_and_rules(dir: &Path) -> Result<Option<String>, String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let tx = conn.transaction().map_err(|e| format!("写入历史事务失败：{e}"))?;
        tx.execute(
            "INSERT OR IGNORE INTO nsh_formal_tombstones (formal_id) SELECT id FROM history_entries",
            [],
        )
        .map_err(|e| format!("记录历史清空标记失败：{e}"))?;
        tx.execute(
            "INSERT OR IGNORE INTO nsh_formal_tombstones (formal_id) SELECT 'rule:' || id FROM nsh_learned_rules",
            [],
        )
        .map_err(|e| format!("记录规则清空标记失败：{e}"))?;
        tx.execute("DELETE FROM nsh_history_records", [])
            .map_err(|e| format!("清空历史记录失败：{e}"))?;
        tx.execute("DELETE FROM nsh_learned_rules", [])
            .map_err(|e| format!("清空学习规则失败：{e}"))?;
        tx.execute("DELETE FROM history_entries", [])
            .map_err(|e| format!("同步清空正式历史记录失败：{e}"))?;
        tx.execute("DELETE FROM nsh_formal_id_map", [])
            .map_err(|e| format!("清空正式历史映射失败：{e}"))?;
        tx.execute("DELETE FROM nsh_formal_rule_id_map", [])
            .map_err(|e| format!("清空正式规则映射失败：{e}"))?;
        if table_exists(&tx, "correction_rules").unwrap_or(false) {
            tx.execute("DELETE FROM correction_rules", [])
                .map_err(|e| format!("同步清空正式学习规则失败：{e}"))?;
        }
        if table_exists(&tx, "preference_profiles").unwrap_or(false) {
            tx.execute("DELETE FROM preference_profiles", [])
                .map_err(|e| format!("同步清空正式表达偏好失败：{e}"))?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO nsh_schema_meta (key, value) VALUES (?1, '1')",
            params![META_ACTIVE_EXPRESSION_IMPORTED],
        )
        .map_err(|e| format!("更新表达偏好导入标记失败：{e}"))?;
        tx.commit().map_err(|e| format!("提交清空历史事务失败：{e}"))
    })?;
    match crate::mcp::clear_snapshots_on_history_clear(dir) {
        Ok(()) => Ok(None),
        Err(err) => {
            crate::dlog!("[mcp] 清空历史后清理快照失败：{err}");
            Ok(Some(err))
        }
    }
}

pub fn save_all_records(dir: &Path, records: &[Record]) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let tx = conn.transaction().map_err(|e| format!("写入历史事务失败：{e}"))?;
        tx.execute("DELETE FROM nsh_history_records", [])
            .map_err(|e| format!("更新历史记录失败：{e}"))?;
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS _nsh_keep_history_ids (id TEXT PRIMARY KEY);
             DELETE FROM _nsh_keep_history_ids;",
        )
        .map_err(|e| format!("准备同步正式历史失败：{e}"))?;
        {
            let mut stmt = tx
                .prepare("INSERT OR REPLACE INTO nsh_history_records (id, created_at, payload_json) VALUES (?1, ?2, ?3)")
                .map_err(|e| format!("准备写入历史失败：{e}"))?;
            let mut keep_stmt = tx
                .prepare("INSERT OR IGNORE INTO _nsh_keep_history_ids (id) VALUES (?1)")
                .map_err(|e| format!("准备同步历史索引失败：{e}"))?;
            for rec in records.iter().filter(|r| !r.is_transient()) {
                let id_str = rec.id.to_string();
                let formal_id = formal_entry_id(&tx, &rec.id)
                    .map_err(|e| format!("查询正式历史映射失败：{e}"))?;
                let json = serde_json::to_string(rec).map_err(|e| e.to_string())?;
                stmt.execute(params![&id_str, rec.created_at, &json])
                    .map_err(|e| format!("保存历史记录失败：{e}"))?;
                keep_stmt
                    .execute(params![&formal_id])
                    .map_err(|e| format!("记录保留历史索引失败：{e}"))?;
                upsert_formal_history_entry(&tx, rec, &json)
                    .map_err(|e| format!("同步正式历史记录失败：{e}"))?;
            }
        }
        tx.execute(
            "INSERT OR IGNORE INTO nsh_formal_tombstones (formal_id)
             SELECT id FROM history_entries WHERE id NOT IN (SELECT id FROM _nsh_keep_history_ids)",
            [],
        )
        .map_err(|e| format!("记录已清理正式历史标记失败：{e}"))?;
        tx.execute(
            "DELETE FROM history_entries WHERE id NOT IN (SELECT id FROM _nsh_keep_history_ids)",
            [],
        )
        .map_err(|e| format!("清理已删除的正式历史记录失败：{e}"))?;
        tx.execute(
            "DELETE FROM nsh_formal_id_map WHERE formal_id NOT IN (SELECT id FROM _nsh_keep_history_ids)",
            [],
        )
        .map_err(|e| format!("清理已删除的正式历史映射失败：{e}"))?;
        tx.execute("DELETE FROM _nsh_keep_history_ids", [])
            .map_err(|e| format!("清理临时历史索引失败：{e}"))?;
        tx.commit().map_err(|e| format!("提交历史记录失败：{e}"))
    })
}

pub fn upsert_record(dir: &Path, record: &Record) -> Result<(), String> {
    if record.is_transient() {
        return Ok(());
    }
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let json = serde_json::to_string(record).map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| format!("写入历史事务失败：{e}"))?;
        tx.execute(
            "INSERT OR REPLACE INTO nsh_history_records (id, created_at, payload_json) VALUES (?1, ?2, ?3)",
            params![record.id.to_string(), record.created_at, &json],
        )
        .map_err(|e| format!("保存历史记录失败：{e}"))?;
        upsert_formal_history_entry(&tx, record, &json)
            .map_err(|e| format!("同步正式历史记录失败：{e}"))?;
        tx.commit().map_err(|e| format!("提交历史记录失败：{e}"))
    })
}

pub fn delete_record(dir: &Path, id: uuid::Uuid) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let id_str = id.to_string();
        let tx = conn.transaction().map_err(|e| format!("删除历史事务失败：{e}"))?;
        let formal_id = formal_entry_id(&tx, &id)
            .map_err(|e| format!("查询正式历史映射失败：{e}"))?;
        tx.execute(
            "INSERT OR IGNORE INTO nsh_formal_tombstones (formal_id) VALUES (?1)",
            params![&formal_id],
        )
        .map_err(|e| format!("记录正式历史删除标记失败：{e}"))?;
        tx.execute(
            "DELETE FROM nsh_history_records WHERE id = ?1",
            params![&id_str],
        )
        .map_err(|e| format!("删除历史记录失败：{e}"))?;
        tx.execute(
            "DELETE FROM history_entries WHERE id = ?1",
            params![&formal_id],
        )
        .map_err(|e| format!("同步删除正式历史记录失败：{e}"))?;
        tx.execute(
            "DELETE FROM nsh_formal_id_map WHERE record_id = ?1",
            params![&id_str],
        )
        .map_err(|e| format!("清理正式历史映射失败：{e}"))?;
        tx.commit().map_err(|e| format!("提交删除历史事务失败：{e}"))
    })
}

pub fn save_all_rules(dir: &Path, rules: &[LearnedRule]) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let tx = conn.transaction().map_err(|e| format!("写入学习事务失败：{e}"))?;
        replace_learned_rules_with_tombstones(&tx, rules)?;
        tx.commit().map_err(|e| format!("提交学习规则失败：{e}"))
    })
}

pub fn save_totals(dir: &Path, totals: UsageTotals) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let tx = conn.transaction().map_err(|e| format!("写入统计事务失败：{e}"))?;
        tx.execute(
            "INSERT INTO nsh_usage_totals (id, actions, chars, spoken_ms, saved_ms)
             VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET
               actions = excluded.actions,
               chars = excluded.chars,
               spoken_ms = excluded.spoken_ms,
               saved_ms = excluded.saved_ms",
            params![
                totals.actions as i64,
                totals.chars as i64,
                totals.spoken_ms as i64,
                totals.saved_ms as i64
            ],
        )
        .map_err(|e| format!("保存使用统计失败：{e}"))?;
        upsert_formal_usage_totals(&tx, totals)
            .map_err(|e| format!("同步正式使用统计失败：{e}"))?;
        tx.commit().map_err(|e| format!("提交使用统计失败：{e}"))
    })
}

/// 删除历史 SQLite 及恢复提示文件：文件本就不存在算成功，任一文件删除失败返回真实错误，避免旧库残留却误标可写。
pub fn reset_files(dir: &Path) -> Result<(), String> {
    wal_checkpoint_truncate(dir);
    let mut errors = Vec::new();
    for name in [
        HISTORY_DB_FILE,
        HISTORY_DB_WAL_FILE,
        HISTORY_DB_SHM_FILE,
        RECOVERY_NOTICE_FILE,
    ] {
        let path = dir.join(name);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!("清理历史库文件失败（{}）", errors.join("；")))
    }
}

/// 迁移或重置数据目录前将 WAL 截断回主库并释放缓存连接，确保单文件拷贝完整且 Windows 下无文件锁。
pub fn wal_checkpoint_truncate(dir: &Path) {
    let path = db_path_in(dir);
    let key = normalize_db_path(&path);
    let cached = {
        let mut slot = lock_cached();
        if slot.as_ref().is_some_and(|(p, _)| *p == key) {
            slot.take().map(|(_, conn)| conn)
        } else {
            None
        }
    };
    if let Some(conn) = cached {
        let _ = conn.execute_batch("PRAGMA busy_timeout=3000; PRAGMA wal_checkpoint(TRUNCATE);");
        drop(conn);
        return;
    }
    if !path.is_file() {
        return;
    }
    if let Ok(conn) = Connection::open(&path) {
        let _ = conn.execute_batch("PRAGMA busy_timeout=3000; PRAGMA wal_checkpoint(TRUNCATE);");
    }
}

/// 应用退出前收口并关闭当前缓存的历史数据库连接，触发正常的 WAL 合并。
pub fn release_cached_connection() {
    let cached = lock_cached().take().map(|(_, conn)| conn);
    if let Some(conn) = cached {
        let _ = conn.execute_batch("PRAGMA busy_timeout=3000; PRAGMA wal_checkpoint(TRUNCATE);");
        drop(conn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::AssistantConversationMeta;

    fn create_formal_v2_database(dir: &Path) {
        let conn = Connection::open(db_path_in(dir)).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA foreign_keys=ON;
             CREATE TABLE history_entries (
               id TEXT PRIMARY KEY,
               created_at INTEGER NOT NULL,
               task_kind TEXT NOT NULL,
               source_text TEXT NOT NULL,
               output_text TEXT NOT NULL,
               final_text TEXT,
               final_text_baseline TEXT,
               final_text_confidence TEXT,
               final_text_source TEXT,
               final_text_observed_at INTEGER,
               smart_processing_applied INTEGER NOT NULL DEFAULT 0,
               learning_status TEXT NOT NULL DEFAULT 'none',
               correction_kind TEXT,
               learning_scope TEXT,
               applied_rule_ids TEXT NOT NULL DEFAULT '[]',
               smart_input TEXT,
               instruction TEXT NOT NULL DEFAULT '',
               app_name TEXT NOT NULL DEFAULT '',
               process_name TEXT NOT NULL DEFAULT '',
               provider_id TEXT NOT NULL DEFAULT '',
               model_id TEXT NOT NULL DEFAULT '',
               status TEXT NOT NULL,
               error TEXT,
               duration_ms INTEGER NOT NULL DEFAULT 0,
               audio_path TEXT,
               assistant_meta TEXT
             );
             CREATE TABLE correction_samples (
               id TEXT PRIMARY KEY,
               entry_id TEXT NOT NULL,
               before_text TEXT NOT NULL,
               after_text TEXT NOT NULL,
               app_name TEXT NOT NULL DEFAULT '',
               origin TEXT NOT NULL DEFAULT 'manual',
               confidence TEXT NOT NULL DEFAULT 'confirmed',
               capture_confidence TEXT NOT NULL DEFAULT 'confirmed',
               learning_status TEXT NOT NULL DEFAULT 'active',
               correction_kind TEXT NOT NULL DEFAULT 'lexical',
               normalized_before TEXT NOT NULL DEFAULT '',
               normalized_after TEXT NOT NULL DEFAULT '',
               pair_key TEXT NOT NULL DEFAULT '',
               rule_key TEXT NOT NULL DEFAULT '',
               scope TEXT NOT NULL DEFAULT 'app',
               confirmed_at INTEGER,
               created_at INTEGER NOT NULL,
               FOREIGN KEY(entry_id) REFERENCES history_entries(id) ON DELETE CASCADE
             );
             CREATE TABLE correction_rules (
               id TEXT PRIMARY KEY,
               pair_key TEXT NOT NULL,
               rule_key TEXT NOT NULL UNIQUE,
               before_text TEXT NOT NULL,
               after_text TEXT NOT NULL,
               app_name TEXT NOT NULL DEFAULT '',
               scope TEXT NOT NULL DEFAULT 'app',
               origin TEXT NOT NULL DEFAULT 'observed',
               status TEXT NOT NULL DEFAULT 'candidate',
               evidence_count INTEGER NOT NULL DEFAULT 0,
               confirmed_count INTEGER NOT NULL DEFAULT 0,
               negative_count INTEGER NOT NULL DEFAULT 0,
               created_at INTEGER NOT NULL,
               updated_at INTEGER NOT NULL,
               last_used_at INTEGER
             );
             CREATE TABLE preference_profiles (
               id TEXT PRIMARY KEY,
               scope TEXT NOT NULL,
               app_name TEXT NOT NULL DEFAULT '',
               summary_text TEXT NOT NULL,
               profile_json TEXT NOT NULL,
               status TEXT NOT NULL DEFAULT 'draft',
               sample_count INTEGER NOT NULL DEFAULT 0,
               generation_method TEXT NOT NULL DEFAULT 'llm',
               created_at INTEGER NOT NULL,
               confirmed_at INTEGER
             );
             CREATE TABLE history_rule_applications (
               history_id TEXT NOT NULL,
               rule_id TEXT NOT NULL,
               before_text TEXT NOT NULL,
               after_text TEXT NOT NULL,
               created_at INTEGER NOT NULL,
               negative_feedback_at INTEGER,
               PRIMARY KEY(history_id, rule_id),
               FOREIGN KEY(history_id) REFERENCES history_entries(id) ON DELETE CASCADE,
               FOREIGN KEY(rule_id) REFERENCES correction_rules(id) ON DELETE CASCADE
             );
             CREATE TABLE usage_totals (
               id INTEGER PRIMARY KEY CHECK (id = 1),
               successful_actions INTEGER NOT NULL DEFAULT 0,
               output_chars INTEGER NOT NULL DEFAULT 0,
               spoken_duration_ms INTEGER NOT NULL DEFAULT 0,
               estimated_time_saved_ms INTEGER NOT NULL DEFAULT 0
             );",
        )
        .unwrap();

        let dict_id = "11111111-1111-4111-8111-111111111111";
        let ask_id = "22222222-2222-4222-8222-222222222222";
        let fail_id = "33333333-3333-4333-8333-333333333333";
        let rule_active_id = "44444444-4444-4444-8444-444444444444";
        let rule_cand_id = "55555555-5555-4555-8555-555555555555";

        let ask_meta = serde_json::json!({
            "turns": [
                { "question": "Rust 怎么做异步？", "userPayload": "Rust 怎么做异步？", "assistant": "使用 async/await 和 tokio。" },
                { "question": "怎么取消任务？", "userPayload": "怎么取消任务？", "assistant": "使用 CancellationToken 或 JoinHandle::abort。" }
            ],
            "acpSessionId": "sess-99",
            "acpProviderId": "acp-codex",
            "acpCwd": "C:\\Users\\example\\repo",
            "acpPermissionMode": "auto",
            "acpAllowWeb": true
        })
        .to_string();

        conn.execute(
            "INSERT INTO history_entries
             (id, created_at, task_kind, source_text, output_text, final_text,
              final_text_confidence, final_text_source, smart_processing_applied,
              learning_status, correction_kind, applied_rule_ids, smart_input,
              instruction, app_name, process_name, provider_id, model_id,
              status, error, duration_ms, audio_path, assistant_meta)
             VALUES (?1, 1740000100, 'dictation', '明天开汇', '明天开汇。', '明天开会。',
                     'confirmed', 'manual', 1, 'active', 'lexical', ?2,
                     '{\"input\":\"sys+user\",\"output\":\"raw-out\"}',
                     '', 'WeChat', 'WeChat.exe', 'bailian', 'paraformer-realtime-v2',
                     'succeeded', NULL, 3200, 'history-audio/11111111-1111-4111-8111-111111111111.wav', NULL)",
            params![dict_id, serde_json::json!([rule_active_id]).to_string()],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO history_entries
             (id, created_at, task_kind, source_text, output_text, final_text,
              smart_processing_applied, instruction, app_name, process_name,
              provider_id, model_id, status, error, duration_ms, assistant_meta)
             VALUES (?1, 1740000200, 'ask', '选中代码片段', '使用 CancellationToken 或 JoinHandle::abort。', NULL,
                     1, '怎么取消任务？', 'Code', 'Code.exe',
                     'llm-deepseek', 'deepseek-v4-pro', 'succeeded', NULL, 1800, ?2)",
            params![ask_id, ask_meta],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO history_entries
             (id, created_at, task_kind, source_text, output_text, final_text,
              smart_processing_applied, instruction, app_name, process_name,
              provider_id, model_id, status, error, duration_ms)
             VALUES (?1, 1740000050, 'translateSpeech', 'hello world', '', NULL,
                     0, '', '', 'Notepad.exe',
                     'bailian', 'gummy-realtime-v1', 'failed', '网络超时', 950)",
            params![fail_id],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO correction_samples
             (id, entry_id, before_text, after_text, app_name, learning_status, created_at)
             VALUES ('sample-1', ?1, '开汇', '开会', 'WeChat', 'active', 1740000105)",
            params![dict_id],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO correction_rules
             (id, pair_key, rule_key, before_text, after_text, app_name, scope, origin, status,
              evidence_count, confirmed_count, negative_count, created_at, updated_at, last_used_at)
             VALUES (?1, 'pk1', 'rk1', '开汇', '开会', 'WeChat', 'app', 'manual', 'active',
                     4, 2, 0, 1740000105, 1740000105, 1740000150)",
            params![rule_active_id],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO correction_rules
             (id, pair_key, rule_key, before_text, after_text, app_name, scope, origin, status,
              evidence_count, confirmed_count, negative_count, created_at, updated_at, last_used_at)
             VALUES (?1, 'pk2', 'rk2', '克劳德', 'Claude', '', 'global', 'observed', 'candidate',
                     1, 0, 0, 1740000120, 1740000120, NULL)",
            params![rule_cand_id],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO usage_totals (id, successful_actions, output_chars, spoken_duration_ms, estimated_time_saved_ms)
             VALUES (1, 42, 3600, 95000, 210000)",
            [],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO preference_profiles
             (id, scope, app_name, summary_text, profile_json, status, sample_count, generation_method, created_at, confirmed_at)
             VALUES ('prof-1', 'global', '', '保留技术英文缩写，句末使用中文句号。', '{}', 'draft', 8, 'llm', 1740000300, NULL)",
            [],
        )
        .unwrap();
    }

    #[test]
    fn formal_v2_database_migrates_losslessly_idempotently_and_mirrors_for_mcp() {
        let dir = std::env::temp_dir().join(format!("sayit-formal-hist-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        create_formal_v2_database(&dir);

        let loaded = load_from(&dir);
        assert!(loaded.writable);
        assert!(dir.join(PRE_UPGRADE_BACKUP_FILE).is_file(), "迁移前必须生成原子备份");
        assert_eq!(loaded.records.len(), 3);

        // 1. 听写记录字段完整映射（含秒级时间戳、终稿拆分、音频文件名、智能输入与学习状态）
        let dict = loaded
            .records
            .iter()
            .find(|r| r.id == uuid::Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap())
            .expect("dictation record migrated");
        assert_eq!(dict.kind, "语音输入");
        assert_eq!(dict.status, "已完成");
        assert_eq!(dict.created_at, 1_740_000_100);
        assert_eq!(dict.source, "明天开汇");
        assert_eq!(dict.original, "明天开汇。");
        assert_eq!(dict.text, "明天开会。");
        assert_eq!(dict.app_name, "WeChat");
        assert_eq!(dict.spoken_ms, 3200);
        assert_eq!(dict.audio_file, "11111111-1111-4111-8111-111111111111.wav");
        assert_eq!(dict.smart_input, "sys+user");
        assert_eq!(dict.smart_output, "raw-out");
        assert!(dict.smart_processing_applied);
        assert_eq!(dict.final_text_confidence, "confirmed");
        assert_eq!(dict.final_text_source, "manual");
        assert_eq!(dict.correction_kind, "lexical");
        assert_eq!(dict.applied_rule_ids.len(), 1);

        // 2. 智能助手多轮记录去重末轮并保留 ACP 元数据
        let ask = loaded
            .records
            .iter()
            .find(|r| r.id == uuid::Uuid::parse_str("22222222-2222-4222-8222-222222222222").unwrap())
            .expect("assistant record migrated");
        assert_eq!(ask.kind, "智能助手");
        assert_eq!(ask.status, "已完成");
        assert_eq!(ask.source, "怎么取消任务？");
        assert_eq!(ask.text, "使用 CancellationToken 或 JoinHandle::abort。");
        let parsed_meta: AssistantConversationMeta =
            serde_json::from_str(&ask.assistant_meta).unwrap();
        assert_eq!(parsed_meta.turns.len(), 1);
        assert_eq!(parsed_meta.turns[0].question, "Rust 怎么做异步？");
        assert_eq!(parsed_meta.acp_session_id.as_deref(), Some("sess-99"));
        assert_eq!(parsed_meta.acp_allow_web, Some(true));

        // 3. 失败记录保留 process_name 回退与错误文本
        let fail = loaded
            .records
            .iter()
            .find(|r| r.id == uuid::Uuid::parse_str("33333333-3333-4333-8333-333333333333").unwrap())
            .expect("failed record migrated");
        assert_eq!(fail.kind, "翻译输入");
        assert_eq!(fail.status, "失败");
        assert_eq!(fail.app_name, "Notepad.exe");
        assert_eq!(fail.error, "网络超时");
        assert_eq!(fail.source, "hello world");

        // 4. 纠错规则、使用统计与表达偏好草稿
        assert_eq!(loaded.learned.len(), 2);
        let active_rule = loaded
            .learned
            .iter()
            .find(|r| r.pairs == vec![("开汇".into(), "开会".into())])
            .unwrap();
        assert!(active_rule.active && !active_rule.candidate);
        assert_eq!(active_rule.app_name, "WeChat");
        assert_eq!(active_rule.evidence_count, 4);
        assert_eq!(active_rule.confirmed_count, 2);
        assert_eq!(active_rule.last_used_at, Some(1_740_000_150));
        let cand_rule = loaded
            .learned
            .iter()
            .find(|r| r.pairs == vec![("克劳德".into(), "Claude".into())])
            .unwrap();
        assert!(!cand_rule.active && cand_rule.candidate);
        assert_eq!(cand_rule.scope, "global");

        assert_eq!(
            loaded.totals,
            Some(UsageTotals {
                actions: 42,
                chars: 3600,
                spoken_ms: 95_000,
                saved_ms: 210_000,
            })
        );
        assert_eq!(
            loaded.expression_draft,
            "保留技术英文缩写，句末使用中文句号。"
        );

        // 5. 冷重开 100% 幂等（无重复记录、统计不翻倍）
        wal_checkpoint_truncate(&dir);
        let reloaded = load_from(&dir);
        assert_eq!(reloaded.records.len(), 3);
        assert_eq!(reloaded.learned.len(), 2);
        assert_eq!(reloaded.totals, loaded.totals);
        assert_eq!(reloaded.expression_draft, loaded.expression_draft);

        // 6. 原生后续写入双向同步至正式版 history_entries & usage_totals，供 sayit-mcp 直接查询
        let mut new_rec = Record::new("语音输入", "已完成", "原生新增听写记录。".into());
        new_rec.mark_persisted_loaded();
        new_rec.created_at = 1_740_000_500;
        new_rec.app_name = "Cursor".into();
        new_rec.source = "原生新增听写记录".into();
        new_rec.spoken_ms = 1500;
        new_rec.smart_processing_applied = true;
        new_rec.audio_file = format!("{}.wav", new_rec.id);
        upsert_record(&dir, &new_rec).unwrap();

        let next_totals = UsageTotals {
            actions: 43,
            chars: 3609,
            spoken_ms: 96_500,
            saved_ms: 212_000,
        };
        save_totals(&dir, next_totals).unwrap();
        wal_checkpoint_truncate(&dir);

        let verify_conn = Connection::open(db_path_in(&dir)).unwrap();
        let mcp_rows: Vec<(i64, String, String, String, Option<String>, i64)> = {
            let mut stmt = verify_conn
                .prepare(
                    "SELECT created_at, app_name, source_text, output_text, final_text, smart_processing_applied
                     FROM history_entries
                     WHERE status = 'succeeded' AND task_kind = 'dictation' AND created_at >= 1740000000
                     ORDER BY created_at DESC",
                )
                .unwrap();
            stmt.query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
        };
        assert_eq!(mcp_rows.len(), 2);
        assert_eq!(mcp_rows[0].0, 1_740_000_500);
        assert_eq!(mcp_rows[0].1, "Cursor");
        assert_eq!(mcp_rows[0].2, "原生新增听写记录");
        assert_eq!(mcp_rows[0].3, "原生新增听写记录。");
        assert_eq!(mcp_rows[0].5, 1);

        let formal_audio: Option<String> = verify_conn
            .query_row(
                "SELECT audio_path FROM history_entries WHERE id = ?1",
                params![new_rec.id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        let expected_audio = format!("history-audio/{}.wav", new_rec.id);
        assert_eq!(formal_audio.as_deref(), Some(expected_audio.as_str()));

        let formal_actions: i64 = verify_conn
            .query_row(
                "SELECT successful_actions FROM usage_totals WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(formal_actions, 43);
        drop(verify_conn);

        // 删除后正式表同步移除
        delete_record(&dir, new_rec.id).unwrap();
        wal_checkpoint_truncate(&dir);
        let check_del = Connection::open(db_path_in(&dir)).unwrap();
        let count_after_del: i64 = check_del
            .query_row(
                "SELECT COUNT(*) FROM history_entries WHERE id = ?1",
                params![new_rec.id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count_after_del, 0);
        drop(check_del);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovery_notice_accepts_both_formal_message_and_native_notice_keys() {
        let dir = std::env::temp_dir().join(format!("sayit-hist-notice-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(
            dir.join(RECOVERY_NOTICE_FILE),
            serde_json::json!({ "message": "正式版历史库恢复提示", "createdAt": 1740000000 }).to_string(),
        )
        .unwrap();
        let from_formal = load_from(&dir);
        assert_eq!(
            from_formal.recovery_notice.as_deref(),
            Some("正式版历史库恢复提示")
        );

        std::fs::write(
            dir.join(RECOVERY_NOTICE_FILE),
            serde_json::json!({ "notice": "原生版历史库恢复提示" }).to_string(),
        )
        .unwrap();
        let from_native = load_from(&dir);
        assert_eq!(
            from_native.recovery_notice.as_deref(),
            Some("原生版历史库恢复提示")
        );

        dismiss_recovery_notice(&dir);
        assert!(load_from(&dir).recovery_notice.is_none());

        wal_checkpoint_truncate(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sqlite_persists_more_than_100_records_and_recovers_corrupt_db() {
        let dir = std::env::temp_dir().join(format!("sayit-hist-db-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut records = Vec::new();
        for i in 0..135 {
            let mut r = Record::new("语音输入", "已完成", format!("第 {i} 条听写记录"));
            r.mark_persisted_loaded();
            r.created_at = 1_700_000_000 + i;
            records.push(r);
        }
        save_all_records(&dir, &records).unwrap();
        let totals = UsageTotals {
            actions: 135,
            chars: 1200,
            spoken_ms: 45_000,
            saved_ms: 120_000,
        };
        save_totals(&dir, totals).unwrap();
        let loaded = load_from(&dir);
        assert!(loaded.writable);
        assert_eq!(loaded.records.len(), 135);
        assert_eq!(loaded.totals, Some(totals));
        assert!(loaded.recovery_notice.is_none());

        // 模拟数据库损坏，应自动备份重建并返回恢复横幅
        wal_checkpoint_truncate(&dir);
        std::fs::write(db_path_in(&dir), b"not a valid sqlite file!").unwrap();
        let recovered = load_from(&dir);
        assert!(recovered.writable);
        assert!(recovered.records.is_empty());
        assert!(recovered.recovery_notice.is_some());
        wal_checkpoint_truncate(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reused_connection_keeps_wal_bounded_and_releases_handle_on_truncate() {
        let dir = std::env::temp_dir().join(format!("sayit-hist-wal-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let body = "测试文本".repeat(600);
        // 连续写入超过 wal_autocheckpoint（1000 页 ≈ 4 MiB）的数据量，验证复用连接会让 WAL 回卷截短。
        for i in 0..700i64 {
            let mut r = Record::new("语音输入", "已完成", format!("{i}-{body}"));
            r.mark_persisted_loaded();
            r.created_at = 1_700_000_000 + i;
            upsert_record(&dir, &r).unwrap();
        }
        let wal_bytes = std::fs::metadata(dir.join(HISTORY_DB_WAL_FILE))
            .map(|m| m.len())
            .unwrap_or(0);
        assert!(
            wal_bytes <= 8 * 1024 * 1024,
            "WAL 应自动回卷截短，实际 {} bytes",
            wal_bytes
        );
        wal_checkpoint_truncate(&dir);
        assert_eq!(
            std::fs::metadata(dir.join(HISTORY_DB_WAL_FILE))
                .map(|m| m.len())
                .unwrap_or(0),
            0,
            "truncate 后 WAL 应归零"
        );
        // 再次写入建立缓存连接后，验证通过不同大小写路径（Windows）也能命中并释放句柄。
        let mut r2 = Record::new("语音输入", "已完成", "重置前释放句柄验证".into());
        r2.mark_persisted_loaded();
        r2.created_at = 1_700_001_000;
        upsert_record(&dir, &r2).unwrap();
        #[cfg(windows)]
        let alt_dir = PathBuf::from(dir.to_string_lossy().to_ascii_uppercase());
        #[cfg(not(windows))]
        let alt_dir = dir.clone();
        wal_checkpoint_truncate(&alt_dir);
        std::fs::remove_dir_all(&dir).expect("truncate 释放缓存连接后目录应可直接删除");
    }

    #[test]
    fn non_uuid_formal_id_preserves_fk_children_standalone_backup_and_skips_rejected_rules() {
        let dir = std::env::temp_dir().join(format!("sayit-formal-nonuuid-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let seed_conn = Connection::open(db_path_in(&dir)).unwrap();
        seed_conn
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 PRAGMA foreign_keys=ON;
                 CREATE TABLE history_entries (
                   id TEXT PRIMARY KEY,
                   created_at INTEGER NOT NULL,
                   task_kind TEXT NOT NULL,
                   source_text TEXT NOT NULL,
                   output_text TEXT NOT NULL,
                   final_text TEXT,
                   smart_processing_applied INTEGER NOT NULL DEFAULT 0,
                   learning_status TEXT NOT NULL DEFAULT 'none',
                   applied_rule_ids TEXT NOT NULL DEFAULT '[]',
                   instruction TEXT NOT NULL DEFAULT '',
                   app_name TEXT NOT NULL DEFAULT '',
                   process_name TEXT NOT NULL DEFAULT '',
                   provider_id TEXT NOT NULL DEFAULT '',
                   model_id TEXT NOT NULL DEFAULT '',
                   status TEXT NOT NULL,
                   error TEXT,
                   duration_ms INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE TABLE correction_samples (
                   id TEXT PRIMARY KEY,
                   entry_id TEXT NOT NULL,
                   before_text TEXT NOT NULL,
                   after_text TEXT NOT NULL,
                   learning_status TEXT NOT NULL DEFAULT 'active',
                   created_at INTEGER NOT NULL,
                   FOREIGN KEY(entry_id) REFERENCES history_entries(id) ON DELETE CASCADE
                 );
                 CREATE TABLE correction_rules (
                   id TEXT PRIMARY KEY,
                   before_text TEXT NOT NULL,
                   after_text TEXT NOT NULL,
                   app_name TEXT NOT NULL DEFAULT '',
                   scope TEXT NOT NULL DEFAULT 'app',
                   origin TEXT NOT NULL DEFAULT 'observed',
                   status TEXT NOT NULL DEFAULT 'candidate',
                   evidence_count INTEGER NOT NULL DEFAULT 0,
                   confirmed_count INTEGER NOT NULL DEFAULT 0,
                   negative_count INTEGER NOT NULL DEFAULT 0,
                   created_at INTEGER NOT NULL,
                   last_used_at INTEGER
                 );
                 CREATE TABLE history_rule_applications (
                   history_id TEXT NOT NULL,
                   rule_id TEXT NOT NULL,
                   before_text TEXT NOT NULL,
                   after_text TEXT NOT NULL,
                   created_at INTEGER NOT NULL,
                   PRIMARY KEY(history_id, rule_id),
                   FOREIGN KEY(history_id) REFERENCES history_entries(id) ON DELETE CASCADE,
                   FOREIGN KEY(rule_id) REFERENCES correction_rules(id) ON DELETE CASCADE
                 );",
            )
            .unwrap();
        seed_conn
            .execute(
                "INSERT INTO history_entries
                 (id, created_at, task_kind, source_text, output_text, final_text,
                  smart_processing_applied, learning_status, app_name, status, duration_ms)
                 VALUES ('legacy-rec-001', 1740001000, 'dictation', '明天开汇', '明天开汇。', '明天开会。',
                         1, 'active', 'WeChat', 'succeeded', 2100)",
                [],
            )
            .unwrap();
        seed_conn
            .execute(
                "INSERT INTO correction_samples (id, entry_id, before_text, after_text, learning_status, created_at)
                 VALUES ('smp-1', 'legacy-rec-001', '开汇', '开会', 'active', 1740001005)",
                [],
            )
            .unwrap();
        seed_conn
            .execute(
                "INSERT INTO correction_rules
                 (id, before_text, after_text, app_name, scope, origin, status, evidence_count, confirmed_count, negative_count, created_at, last_used_at)
                 VALUES ('rule-active', '开汇', '开会', 'WeChat', 'app', 'manual', 'active', 3, 2, 0, 1740001005, 1740001010)",
                [],
            )
            .unwrap();
        seed_conn
            .execute(
                "INSERT INTO correction_rules
                 (id, before_text, after_text, app_name, scope, origin, status, evidence_count, confirmed_count, negative_count, created_at, last_used_at)
                 VALUES ('rule-rejected', '旧错词', '绝不复活', 'WeChat', 'app', 'observed', 'rejected', 1, 0, 2, 1740001006, NULL)",
                [],
            )
            .unwrap();
        seed_conn
            .execute(
                "INSERT INTO history_rule_applications (history_id, rule_id, before_text, after_text, created_at)
                 VALUES ('legacy-rec-001', 'rule-active', '开汇', '开会', 1740001008)",
                [],
            )
            .unwrap();

        // 保持 seed_conn 空闲打开，使 WAL 页尚未自动 checkpoint 回主库，验证在线备份自包含。
        let mut loaded = load_from(&dir);
        drop(seed_conn);

        assert!(loaded.writable);
        assert!(loaded.recovery_notice.is_none());
        assert_eq!(loaded.records.len(), 1);
        let derived_id = parse_or_derive_uuid("legacy-rec-001");
        assert_eq!(loaded.records[0].id, derived_id);

        // rejected 规则必须跳过，不能复活
        assert_eq!(loaded.learned.len(), 1);
        assert_eq!(loaded.learned[0].pairs, vec![("开汇".into(), "开会".into())]);

        // 将 `.pre-native-upgrade.bak` 单独复制到无 `-wal`/`-shm` 的空目录打开，验证在线备份独立完整
        let bak_src = dir.join(PRE_UPGRADE_BACKUP_FILE);
        assert!(bak_src.is_file());
        let isolated_bak_dir =
            std::env::temp_dir().join(format!("sayit-bak-verify-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&isolated_bak_dir).unwrap();
        let standalone_bak = isolated_bak_dir.join("standalone.sqlite3");
        std::fs::copy(&bak_src, &standalone_bak).unwrap();
        let bak_conn = Connection::open(&standalone_bak).unwrap();
        let bak_text: String = bak_conn
            .query_row(
                "SELECT output_text FROM history_entries WHERE id = 'legacy-rec-001'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(bak_text, "明天开汇。");
        drop(bak_conn);
        let _ = std::fs::remove_dir_all(&isolated_bak_dir);

        // 全量保存时按映射原位更新 legacy-rec-001，不产生重复行也不触发 FK 级联清空子表
        loaded.records[0].text = "明天开会（已修订）。".into();
        save_all_records(&dir, &loaded.records).unwrap();
        wal_checkpoint_truncate(&dir);

        let check_conn = Connection::open(db_path_in(&dir)).unwrap();
        let formal_count: i64 = check_conn
            .query_row("SELECT COUNT(*) FROM history_entries", [], |row| row.get(0))
            .unwrap();
        assert_eq!(formal_count, 1, "不得为非 UUID 历史生成重复记录");
        let (formal_id, formal_final): (String, Option<String>) = check_conn
            .query_row(
                "SELECT id, final_text FROM history_entries LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(formal_id, "legacy-rec-001");
        assert_eq!(formal_final.as_deref(), Some("明天开会（已修订）。"));
        let sample_count: i64 = check_conn
            .query_row(
                "SELECT COUNT(*) FROM correction_samples WHERE entry_id = 'legacy-rec-001'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(sample_count, 1, "correction_samples 子行不得因外键级联丢失");
        let app_count: i64 = check_conn
            .query_row(
                "SELECT COUNT(*) FROM history_rule_applications WHERE history_id = 'legacy-rec-001'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(app_count, 1, "history_rule_applications 子行不得因外键级联丢失");
        drop(check_conn);

        // 删除原生记录时按映射同步删除正式表中的 legacy-rec-001 及映射项，避免 MCP 泄漏已删历史
        delete_record(&dir, derived_id).unwrap();
        wal_checkpoint_truncate(&dir);
        let check_del = Connection::open(db_path_in(&dir)).unwrap();
        let remaining_formal: i64 = check_del
            .query_row(
                "SELECT COUNT(*) FROM history_entries WHERE id = 'legacy-rec-001'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(remaining_formal, 0);
        let remaining_map: i64 = check_del
            .query_row("SELECT COUNT(*) FROM nsh_formal_id_map", [], |row| row.get(0))
            .unwrap();
        assert_eq!(remaining_map, 0);
        drop(check_del);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_corrupt_backup_failure_aborts_migration_and_surfaces_readonly_notice() {
        let dir = std::env::temp_dir().join(format!("sayit-bak-fail-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        create_formal_v2_database(&dir);
        // 在备份路径占位目录，模拟非损坏型备份失败
        std::fs::create_dir(dir.join(PRE_UPGRADE_BACKUP_FILE)).unwrap();

        let loaded = load_from(&dir);
        assert!(!loaded.writable, "备份失败时必须降级为只读保护");
        assert!(
            loaded
                .recovery_notice
                .as_deref()
                .is_some_and(|msg| msg.contains("只读保护")),
            "非损坏失败不得静默吞错：{:?}",
            loaded.recovery_notice
        );

        // 确认未继续执行迁移、未写入 formal_v2_migrated 标记
        let conn = Connection::open(db_path_in(&dir)).unwrap();
        assert!(!is_formal_v2_migrated(&conn).unwrap());
        drop(conn);

        wal_checkpoint_truncate(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_to_webview_and_reupgrade_merges_new_entries_and_respects_tombstones() {
        let dir = std::env::temp_dir().join(format!("sayit-rollback-merge-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        create_formal_v2_database(&dir);

        // 首次升级到原生
        let first = load_from(&dir);
        assert!(first.writable);
        assert_eq!(first.records.len(), 3);
        let deleted_id =
            uuid::Uuid::parse_str("33333333-3333-4333-8333-333333333333").unwrap();
        // 在原生版中显式删除第 3 条记录与第 2 条规则，写入 tombstone
        delete_record(&dir, deleted_id).unwrap();
        let kept_rules: Vec<LearnedRule> = first
            .learned
            .iter()
            .filter(|r| r.pairs != vec![("克劳德".into(), "Claude".into())])
            .cloned()
            .collect();
        save_all_rules(&dir, &kept_rules).unwrap();
        wal_checkpoint_truncate(&dir);

        // 模拟用户回退到 WebView，在正式表写入新的历史记录和新的纠错规则
        let wv_conn = Connection::open(db_path_in(&dir)).unwrap();
        let wv_new_id = "44444444-4444-4444-8444-444444444444";
        wv_conn
            .execute(
                "INSERT INTO history_entries
                 (id, created_at, task_kind, source_text, output_text, final_text,
                  smart_processing_applied, learning_status, app_name, status, duration_ms)
                 VALUES (?1, 1740009000, 'dictation', '回退期间新增听写', '回退期间新增听写。', NULL,
                         0, 'none', 'Cursor', 'succeeded', 1800)",
                params![wv_new_id],
            )
            .unwrap();
        wv_conn
            .execute(
                "INSERT INTO correction_rules
                 (id, pair_key, rule_key, before_text, after_text, app_name, scope, origin, status,
                  evidence_count, confirmed_count, negative_count, created_at, updated_at, last_used_at)
                 VALUES ('rule-webview-new', 'pk3', 'rk3', '回退错词', '回退正词', 'Cursor', 'app', 'manual', 'active',
                         2, 1, 0, 1740009010, 1740009010, NULL)",
                [],
            )
            .unwrap();
        drop(wv_conn);

        // 再次升级回到原生：必须增量合并 WebView 新增记录与规则，且被原生删掉的记录/规则不复活
        let second = load_from(&dir);
        assert!(second.writable);
        assert!(
            second
                .records
                .iter()
                .any(|r| r.id == uuid::Uuid::parse_str(wv_new_id).unwrap()
                    && r.text == "回退期间新增听写。"),
            "回退 WebView 期间新增的历史记录必须增量合并"
        );
        assert!(
            !second.records.iter().any(|r| r.id == deleted_id),
            "原生版显式删除的记录不得复活"
        );
        assert!(
            second
                .learned
                .iter()
                .any(|r| r.pairs == vec![("回退错词".into(), "回退正词".into())]),
            "回退期间新增的正式纠错规则必须增量合并"
        );
        assert!(
            !second
                .learned
                .iter()
                .any(|r| r.pairs == vec![("克劳德".into(), "Claude".into())]),
            "原生版显式删除的纠错规则不得复活"
        );

        // 随后原生执行全量写回 save_all_records，绝不得物理删除刚刚合并进来的 WebView 新增记录
        save_all_records(&dir, &second.records).unwrap();
        wal_checkpoint_truncate(&dir);
        let check = Connection::open(db_path_in(&dir)).unwrap();
        let wv_exists: i64 = check
            .query_row(
                "SELECT COUNT(*) FROM history_entries WHERE id = ?1",
                params![wv_new_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(wv_exists, 1);
        drop(check);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn active_preference_profile_stays_active_and_does_not_downgrade_to_draft() {
        let dir = std::env::temp_dir().join(format!("sayit-active-expr-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        create_formal_v2_database(&dir);
        // 把样例中的 draft 改为 active，验证不降级成草稿，而是通过 active_expression 暴露
        let conn = Connection::open(db_path_in(&dir)).unwrap();
        conn.execute(
            "UPDATE preference_profiles SET status = 'active', confirmed_at = 1740000400 WHERE id = 'prof-1'",
            [],
        )
        .unwrap();
        drop(conn);

        assert_eq!(
            read_formal_active_expression(&dir).as_deref(),
            Some("保留技术英文缩写，句末使用中文句号。")
        );
        let loaded = load_from(&dir);
        assert!(
            loaded.expression_draft.is_empty(),
            "已确认的 active 表达偏好不得降级写入草稿"
        );
        assert_eq!(
            loaded.active_expression.as_deref(),
            Some("保留技术英文缩写，句末使用中文句号。")
        );

        // 标记已导入后不再重复回填，避免清空学习记忆后复活
        mark_active_expression_imported(&dir).unwrap();
        assert!(load_from(&dir).active_expression.is_none());
        assert!(read_formal_active_expression(&dir).is_none());

        wal_checkpoint_truncate(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clearing_expression_draft_prevents_formal_draft_resurrection_and_preserves_formal_row() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-draft-clear-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        create_formal_v2_database(&dir);

        // 首次加载将正式版 status='draft' 迁入原生草稿。
        let first = load_from(&dir);
        assert!(first.writable);
        assert_eq!(
            first.expression_draft,
            "保留技术英文缩写，句末使用中文句号。"
        );

        // 用户清空草稿后，formal_draft_cleared 置位且正式版 preference_profiles 保持完好供回退。
        save_expression_draft(&dir, "").unwrap();
        wal_checkpoint_truncate(&dir);

        let conn = Connection::open(db_path_in(&dir)).unwrap();
        assert!(is_formal_draft_cleared(&conn).unwrap());
        assert!(!has_pending_formal_incremental_sync(&conn).unwrap());
        let formal_draft_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM preference_profiles WHERE status = 'draft'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(formal_draft_count, 1, "正式版草稿行必须保留以支持回退");

        // 即使后续正式表有新历史记录触发增量同步，也不得复活已清空的表达偏好草稿。
        conn.execute(
            "INSERT INTO history_entries
             (id, created_at, task_kind, source_text, output_text, final_text,
              smart_processing_applied, learning_status, app_name, status, duration_ms)
             VALUES ('55555555-5555-4555-8555-555555555555', 1740009500, 'dictation',
                     '新增测试', '新增测试。', NULL, 0, 'none', 'Cursor', 'succeeded', 1000)",
            [],
        )
        .unwrap();
        drop(conn);

        let reloaded = load_from(&dir);
        assert!(reloaded.writable);
        assert!(
            reloaded.expression_draft.is_empty(),
            "已清空的表达偏好草稿在增量同步后绝不得复活"
        );
        assert!(
            reloaded
                .records
                .iter()
                .any(|r| r.text == "新增测试。"),
            "其他增量记录仍应正常同步"
        );

        wal_checkpoint_truncate(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn assistant_multi_turn_writeback_restores_last_turn_and_preserves_acp_provider_id() {
        let dir = std::env::temp_dir().join(format!("sayit-ask-wb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        create_formal_v2_database(&dir);

        let loaded = load_from(&dir);
        let ask_id = uuid::Uuid::parse_str("22222222-2222-4222-8222-222222222222").unwrap();
        let mut ask = loaded
            .records
            .into_iter()
            .find(|r| r.id == ask_id)
            .unwrap();
        // 模拟原生侧重新保存该条多轮助手记录
        upsert_record(&dir, &ask).unwrap();
        wal_checkpoint_truncate(&dir);

        let conn = Connection::open(db_path_in(&dir)).unwrap();
        let raw_meta: String = conn
            .query_row(
                "SELECT assistant_meta FROM history_entries WHERE id = ?1",
                params![ask_id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        let formal_meta: FormalAssistantMeta = serde_json::from_str(&raw_meta).unwrap();
        assert_eq!(formal_meta.turns.len(), 2, "回写必须把末轮还原进 turns");
        assert_eq!(formal_meta.turns[0].question, "Rust 怎么做异步？");
        assert_eq!(formal_meta.turns[1].question, "怎么取消任务？");
        assert_eq!(
            formal_meta.turns[1].assistant,
            "使用 CancellationToken 或 JoinHandle::abort。"
        );
        assert_eq!(formal_meta.acp_provider_id.as_deref(), Some("acp-codex"));
        assert_eq!(formal_meta.acp_session_id.as_deref(), Some("sess-99"));

        // 即使原生侧用不含 acpProviderId 的 AssistantConversationMeta 覆写，仍应保留 acpProviderId
        let stripped = AssistantConversationMeta {
            turns: vec![AssistantConversationTurn {
                question: "Rust 怎么做异步？".into(),
                user_payload: "Rust 怎么做异步？".into(),
                assistant: "可以使用 tokio。".into(),
            }],
            service_id: Some("provider:acp-codex:gpt-5.4".into()),
            acp_session_id: Some("sess-99".into()),
            acp_cwd: Some("D:/demo".into()),
            acp_permission_mode: Some("auto".into()),
            acp_allow_web: Some(true),
        };
        ask.assistant_meta = serde_json::to_string(&stripped).unwrap();
        upsert_record(&dir, &ask).unwrap();
        wal_checkpoint_truncate(&dir);

        let raw_meta2: String = conn
            .query_row(
                "SELECT assistant_meta FROM history_entries WHERE id = ?1",
                params![ask_id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        let formal_meta2: FormalAssistantMeta = serde_json::from_str(&raw_meta2).unwrap();
        assert_eq!(formal_meta2.turns.len(), 2);
        assert_eq!(formal_meta2.acp_provider_id.as_deref(), Some("acp-codex"));
        drop(conn);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn learned_rules_and_expression_draft_dual_write_to_formal_tables_and_sync_tombstones() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-dual-write-learning-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. 纯原生新建规则与表达偏好草稿，双写回 WebView v2.2.12 旧表 correction_rules 与 preference_profiles
        let rule_a = LearnedRule {
            id: uuid::Uuid::new_v4(),
            record_id: None,
            pairs: vec![("克劳德".into(), "Claude".into())],
            app_name: "Cursor".into(),
            scope: "app".into(),
            scope_locked_app: false,
            origin: "manual".into(),
            active: true,
            candidate: false,
            evidence_count: 3,
            confirmed_count: 2,
            negative_count: 0,
            created_at: 1_740_010_000,
            updated_at: None,
            last_used_at: Some(1_740_010_050),
            seen_apps: vec!["Cursor".into()],
        };
        let rule_b = LearnedRule {
            id: uuid::Uuid::new_v4(),
            record_id: None,
            pairs: vec![("帕森".into(), "Python".into())],
            app_name: String::new(),
            scope: "global".into(),
            scope_locked_app: false,
            origin: "observed".into(),
            active: false,
            candidate: true,
            evidence_count: 1,
            confirmed_count: 0,
            negative_count: 0,
            created_at: 1_740_010_100,
            updated_at: None,
            last_used_at: None,
            seen_apps: Vec::new(),
        };
        save_all_rules(&dir, &[rule_a.clone(), rule_b.clone()]).unwrap();
        save_expression_draft(&dir, "技术术语保留英文原词，输出简洁明确。").unwrap();
        wal_checkpoint_truncate(&dir);

        let conn = Connection::open(db_path_in(&dir)).unwrap();
        assert!(!has_pending_formal_incremental_sync(&conn).unwrap());
        let (a_before, a_after, a_app, a_scope, a_origin, a_status, a_ev, a_conf): (
            String,
            String,
            String,
            String,
            String,
            String,
            i64,
            i64,
        ) = conn
            .query_row(
                "SELECT before_text, after_text, app_name, scope, origin, status, evidence_count, confirmed_count
                 FROM correction_rules WHERE id = ?1",
                params![rule_a.id.to_string()],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!((a_before.as_str(), a_after.as_str()), ("克劳德", "Claude"));
        assert_eq!(a_app, "Cursor");
        assert_eq!(a_scope, "app");
        assert_eq!(a_origin, "manual");
        assert_eq!(a_status, "active");
        assert_eq!((a_ev, a_conf), (3, 2));

        let b_status: String = conn
            .query_row(
                "SELECT status FROM correction_rules WHERE id = ?1",
                params![rule_b.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(b_status, "candidate");

        let (draft_summary, draft_json, draft_status): (String, String, String) = conn
            .query_row(
                "SELECT summary_text, profile_json, status FROM preference_profiles
                 WHERE status = 'draft' ORDER BY created_at DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(draft_summary, "技术术语保留英文原词，输出简洁明确。");
        assert_eq!(draft_status, "draft");
        assert!(serde_json::from_str::<serde_json::Value>(&draft_json).is_ok());
        drop(conn);

        // 2. 编辑规则 A（改为 global 且停用）并删除规则 B：验证旧表原位更新、删除同步旧表且写入 tombstone
        let mut rule_a_edited = rule_a.clone();
        rule_a_edited.scope = "global".into();
        rule_a_edited.active = false;
        rule_a_edited.candidate = false;
        save_all_rules(&dir, &[rule_a_edited.clone()]).unwrap();
        save_expression_draft(&dir, "").unwrap();
        wal_checkpoint_truncate(&dir);

        let conn2 = Connection::open(db_path_in(&dir)).unwrap();
        let (edited_scope, edited_app, edited_status): (String, String, String) = conn2
            .query_row(
                "SELECT scope, app_name, status FROM correction_rules WHERE id = ?1",
                params![rule_a.id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(edited_scope, "global");
        assert_eq!(edited_app, "");
        assert_eq!(edited_status, "disabled");

        let b_count: i64 = conn2
            .query_row(
                "SELECT COUNT(*) FROM correction_rules WHERE id = ?1",
                params![rule_b.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(b_count, 0, "删除原生规则必须同步移除旧表 correction_rules 中的对应行");

        let tomb_exists: i64 = conn2
            .query_row(
                "SELECT COUNT(*) FROM nsh_formal_tombstones WHERE formal_id = ?1",
                params![format!("rule:{}", rule_b.id)],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tomb_exists, 1);

        let native_draft_count: i64 = conn2
            .query_row(
                "SELECT COUNT(*) FROM preference_profiles WHERE id = ?1",
                params![NSH_DRAFT_PROFILE_ID],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(native_draft_count, 0, "清空原生草稿应同步清理原生双写的草稿行");
        drop(conn2);

        // 3. 冷重开后闭环校验：规则 B 不复活，规则 A 保留最新编辑态，草稿为空
        let reloaded = load_from(&dir);
        assert_eq!(reloaded.learned.len(), 1);
        assert_eq!(reloaded.learned[0].id, rule_a.id);
        assert_eq!(reloaded.learned[0].scope, "global");
        assert!(!reloaded.learned[0].active && !reloaded.learned[0].candidate);
        assert!(reloaded.expression_draft.is_empty());

        wal_checkpoint_truncate(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_migrated_native_db_backfills_learning_rules_draft_and_non_uuid_rule_map_once() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-legacy-learning-backfill-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let legacy_formal_id = "legacy-rule-nonuuid-1";
        let derived_id = parse_or_derive_uuid(legacy_formal_id);
        let native_only_rule = LearnedRule {
            id: uuid::Uuid::new_v4(),
            record_id: None,
            pairs: vec![("帕森".into(), "Python".into())],
            app_name: "Cursor".into(),
            scope: "app".into(),
            scope_locked_app: false,
            origin: "manual".into(),
            active: true,
            candidate: false,
            evidence_count: 2,
            confirmed_count: 1,
            negative_count: 0,
            created_at: 1_740_020_100,
            updated_at: None,
            last_used_at: None,
            seen_apps: vec!["Cursor".into()],
        };
        let legacy_migrated_rule = LearnedRule {
            id: derived_id,
            record_id: None,
            pairs: vec![("开汇".into(), "开会".into())],
            app_name: "WeChat".into(),
            scope: "app".into(),
            scope_locked_app: false,
            origin: "manual".into(),
            active: true,
            candidate: false,
            evidence_count: 5,
            confirmed_count: 3,
            negative_count: 0,
            created_at: 1_740_020_000,
            updated_at: None,
            last_used_at: Some(1_740_020_050),
            seen_apps: vec!["WeChat".into()],
        };

        // 构造已设置 formal_v2_migrated='1' 但尚未建立 nsh_formal_rule_id_map 且未回填学习数据的老原生库
        let seed = Connection::open(db_path_in(&dir)).unwrap();
        seed.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE nsh_schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO nsh_schema_meta (key, value) VALUES ('formal_v2_migrated', '1');
             CREATE TABLE nsh_learned_rules (
               id TEXT PRIMARY KEY,
               created_at INTEGER NOT NULL,
               payload_json TEXT NOT NULL
             );
             CREATE TABLE nsh_preference_draft (
               id INTEGER PRIMARY KEY CHECK (id = 1),
               draft_text TEXT NOT NULL DEFAULT ''
             );
             CREATE TABLE correction_rules (
               id TEXT PRIMARY KEY,
               pair_key TEXT NOT NULL,
               rule_key TEXT NOT NULL UNIQUE,
               before_text TEXT NOT NULL,
               after_text TEXT NOT NULL,
               app_name TEXT NOT NULL DEFAULT '',
               scope TEXT NOT NULL DEFAULT 'app',
               origin TEXT NOT NULL DEFAULT 'observed',
               status TEXT NOT NULL DEFAULT 'candidate',
               evidence_count INTEGER NOT NULL DEFAULT 0,
               confirmed_count INTEGER NOT NULL DEFAULT 0,
               negative_count INTEGER NOT NULL DEFAULT 0,
               created_at INTEGER NOT NULL,
               updated_at INTEGER NOT NULL,
               last_used_at INTEGER
             );
             CREATE TABLE preference_profiles (
               id TEXT PRIMARY KEY,
               scope TEXT NOT NULL,
               app_name TEXT NOT NULL DEFAULT '',
               summary_text TEXT NOT NULL,
               profile_json TEXT NOT NULL,
               status TEXT NOT NULL DEFAULT 'draft',
               sample_count INTEGER NOT NULL DEFAULT 0,
               generation_method TEXT NOT NULL DEFAULT 'llm',
               created_at INTEGER NOT NULL,
               confirmed_at INTEGER
             );",
        )
        .unwrap();
        seed.execute(
            "INSERT INTO correction_rules
             (id, pair_key, rule_key, before_text, after_text, app_name, scope, origin, status,
              evidence_count, confirmed_count, negative_count, created_at, updated_at, last_used_at)
             VALUES (?1, 'legacy-pk', 'legacy-rk', '开汇', '开会', 'WeChat', 'app', 'manual', 'active',
                     1, 1, 0, 1740020000, 1740020000, NULL)",
            params![legacy_formal_id],
        )
        .unwrap();
        seed.execute(
            "INSERT INTO nsh_learned_rules (id, created_at, payload_json) VALUES (?1, ?2, ?3)",
            params![
                legacy_migrated_rule.id.to_string(),
                legacy_migrated_rule.created_at,
                serde_json::to_string(&legacy_migrated_rule).unwrap()
            ],
        )
        .unwrap();
        seed.execute(
            "INSERT INTO nsh_learned_rules (id, created_at, payload_json) VALUES (?1, ?2, ?3)",
            params![
                native_only_rule.id.to_string(),
                native_only_rule.created_at,
                serde_json::to_string(&native_only_rule).unwrap()
            ],
        )
        .unwrap();
        seed.execute(
            "INSERT INTO nsh_preference_draft (id, draft_text) VALUES (1, '老原生库待同步表达草稿。')",
            [],
        )
        .unwrap();
        drop(seed);

        // 1. 升级打开后自动执行一次性补回填：补建非 UUID 映射、原位更新旧规则、回填纯原生规则与活跃草稿
        let loaded = load_from(&dir);
        assert!(loaded.writable);
        assert_eq!(loaded.learned.len(), 2);
        assert_eq!(loaded.expression_draft, "老原生库待同步表达草稿。");
        wal_checkpoint_truncate(&dir);

        let check = Connection::open(db_path_in(&dir)).unwrap();
        assert!(is_formal_learning_backfilled(&check).unwrap());
        let mapped_rule_id: String = check
            .query_row(
                "SELECT rule_id FROM nsh_formal_rule_id_map WHERE formal_id = ?1",
                params![legacy_formal_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(mapped_rule_id, derived_id.to_string());
        let formal_rule_count: i64 = check
            .query_row("SELECT COUNT(*) FROM correction_rules", [], |r| r.get(0))
            .unwrap();
        assert_eq!(formal_rule_count, 2, "旧非 UUID 规则应原位更新且纯原生规则已回填");
        let legacy_ev: i64 = check
            .query_row(
                "SELECT evidence_count FROM correction_rules WHERE id = ?1",
                params![legacy_formal_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(legacy_ev, 5);
        let native_exists: i64 = check
            .query_row(
                "SELECT COUNT(*) FROM correction_rules WHERE id = ?1",
                params![native_only_rule.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(native_exists, 1);
        let draft_summary: String = check
            .query_row(
                "SELECT summary_text FROM preference_profiles WHERE status = 'draft' ORDER BY created_at DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(draft_summary, "老原生库待同步表达草稿。");
        drop(check);

        // 2. 删除非 UUID 旧规则时，借助补建的映射同步删净 correction_rules 中的原始非 UUID 行且不再复活
        save_all_rules(&dir, &[native_only_rule.clone()]).unwrap();
        wal_checkpoint_truncate(&dir);

        let check_after_del = Connection::open(db_path_in(&dir)).unwrap();
        let legacy_remaining: i64 = check_after_del
            .query_row(
                "SELECT COUNT(*) FROM correction_rules WHERE id = ?1",
                params![legacy_formal_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(legacy_remaining, 0, "删除非 UUID 旧规则必须同步删净旧表对应行");
        let total_remaining: i64 = check_after_del
            .query_row("SELECT COUNT(*) FROM correction_rules", [], |r| r.get(0))
            .unwrap();
        assert_eq!(total_remaining, 1);
        drop(check_after_del);

        let reloaded = load_from(&dir);
        assert_eq!(reloaded.learned.len(), 1);
        assert_eq!(reloaded.learned[0].id, native_only_rule.id);

        wal_checkpoint_truncate(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_expression_draft_never_overwrites_confirmed_active_nsh_draft_profile() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-draft-preserve-active-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. 原生先保存草稿（落盘到 nsh-draft:global）
        save_expression_draft(&dir, "已确认的正式表达偏好。").unwrap();
        wal_checkpoint_truncate(&dir);

        // 2. 模拟 WebView 正式版将该行确认为 status = 'active'
        let conn = Connection::open(db_path_in(&dir)).unwrap();
        conn.execute(
            "UPDATE preference_profiles SET status = 'active', confirmed_at = 1740030000 WHERE id = ?1",
            params![NSH_DRAFT_PROFILE_ID],
        )
        .unwrap();
        drop(conn);

        // 3. 原生随后保存新草稿：绝不得覆写 nsh-draft:global，必须写入独立的 nsh-draft:<uuid> 草稿行
        save_expression_draft(&dir, "第二版新草稿。").unwrap();
        wal_checkpoint_truncate(&dir);

        let check = Connection::open(db_path_in(&dir)).unwrap();
        let (active_status, active_summary, active_confirmed): (String, String, Option<i64>) = check
            .query_row(
                "SELECT status, summary_text, confirmed_at FROM preference_profiles WHERE id = ?1",
                params![NSH_DRAFT_PROFILE_ID],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(active_status, "active");
        assert_eq!(active_summary, "已确认的正式表达偏好。");
        assert_eq!(active_confirmed, Some(1_740_030_000));

        let (draft_id, draft_summary): (String, String) = check
            .query_row(
                "SELECT id, summary_text FROM preference_profiles WHERE status = 'draft' AND id LIKE ?1",
                params![format!("{NSH_DRAFT_PROFILE_PREFIX}%")],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_ne!(draft_id, NSH_DRAFT_PROFILE_ID);
        assert_eq!(draft_summary, "第二版新草稿。");
        drop(check);

        // 4. 再次更新草稿应原位复用该 nsh-draft:<uuid> 行而非无限新建，且清空草稿时仅清理草稿行不动 active 行
        save_expression_draft(&dir, "第三版修订草稿。").unwrap();
        wal_checkpoint_truncate(&dir);

        let check2 = Connection::open(db_path_in(&dir)).unwrap();
        let draft_rows: Vec<(String, String)> = {
            let mut stmt = check2
                .prepare("SELECT id, summary_text FROM preference_profiles WHERE status = 'draft'")
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(draft_rows, vec![(draft_id.clone(), "第三版修订草稿。".into())]);
        drop(check2);

        save_expression_draft(&dir, "").unwrap();
        wal_checkpoint_truncate(&dir);

        let check3 = Connection::open(db_path_in(&dir)).unwrap();
        let remaining_drafts: i64 = check3
            .query_row(
                "SELECT COUNT(*) FROM preference_profiles WHERE status = 'draft'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(remaining_drafts, 0);
        let active_still_intact: i64 = check3
            .query_row(
                "SELECT COUNT(*) FROM preference_profiles WHERE id = ?1 AND status = 'active' AND confirmed_at = 1740030000",
                params![NSH_DRAFT_PROFILE_ID],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(active_still_intact, 1);
        drop(check3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_files_removes_db_sidecars_and_ignores_missing_files() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-reset-files-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [HISTORY_DB_FILE, HISTORY_DB_WAL_FILE, RECOVERY_NOTICE_FILE] {
            std::fs::write(dir.join(name), b"dummy").unwrap();
        }
        assert!(reset_files(&dir).is_ok());
        assert!(!dir.join(HISTORY_DB_FILE).exists());
        assert!(!dir.join(HISTORY_DB_WAL_FILE).exists());
        assert!(!dir.join(RECOVERY_NOTICE_FILE).exists());
        // 再次调用时所有文件均不存在，仍应返回 Ok
        assert!(reset_files(&dir).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn formal_smart_input_writes_valid_json_when_output_empty_and_survives_legacy_json_remove() {
        let _serial = crate::settings_ext::test_data_root_lock();
        let dir = std::env::temp_dir().join(format!(
            "sayit-smart-input-json-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let mut input_only =
            Record::new("语音输入", "已完成", "润色后文本。".into());
        input_only.mark_persisted_loaded();
        input_only.created_at = 1_740_300_001;
        input_only.source = "原始文本".into();
        input_only.smart_input = "[System]\n润色\n\n[User]\n原始文本".into();
        input_only.smart_output.clear();

        let mut both = Record::new("语音输入", "已完成", "结果二。".into());
        both.mark_persisted_loaded();
        both.created_at = 1_740_300_002;
        both.source = "原文二".into();
        both.smart_input = "[System]\n润色\n\n[User]\n原文二".into();
        both.smart_output = "模型输出二".into();

        let mut empty = Record::new("语音输入", "已完成", "结果三。".into());
        empty.mark_persisted_loaded();
        empty.created_at = 1_740_300_003;

        upsert_record(&dir, &input_only).unwrap();
        upsert_record(&dir, &both).unwrap();
        upsert_record(&dir, &empty).unwrap();
        wal_checkpoint_truncate(&dir);
        release_cached_connection();

        let conn = Connection::open(db_path_in(&dir)).unwrap();
        let raw_input_only: Option<String> = conn
            .query_row(
                "SELECT smart_input FROM history_entries WHERE id = ?1",
                params![input_only.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        let raw_str = raw_input_only.as_deref().expect("smart_input must be present");
        let parsed: serde_json::Value =
            serde_json::from_str(raw_str).expect("smart_input must be valid JSON");
        assert_eq!(parsed["input"], "[System]\n润色\n\n[User]\n原始文本");
        assert!(parsed.get("output").is_none());

        // 模拟旧版 v2.2.12 clear_learning_memory 的 SQL，不得报 malformed JSON。
        conn.execute(
            "UPDATE history_entries
             SET learning_status = 'none',
                 correction_kind = NULL,
                 learning_scope = NULL,
                 applied_rule_ids = '[]',
                 smart_input = json_remove(smart_input, '$.learningContext')",
            [],
        )
        .expect("legacy json_remove must succeed on native rows");

        let after_input_only: Option<String> = conn
            .query_row(
                "SELECT smart_input FROM history_entries WHERE id = ?1",
                params![input_only.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            parse_formal_smart_input(after_input_only.as_deref()),
            ("[System]\n润色\n\n[User]\n原始文本".into(), String::new())
        );

        let after_both: Option<String> = conn
            .query_row(
                "SELECT smart_input FROM history_entries WHERE id = ?1",
                params![both.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            parse_formal_smart_input(after_both.as_deref()),
            ("[System]\n润色\n\n[User]\n原文二".into(), "模型输出二".into())
        );

        let after_empty: Option<String> = conn
            .query_row(
                "SELECT smart_input FROM history_entries WHERE id = ?1",
                params![empty.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert!(after_empty.is_none());
        drop(conn);

        // 清空历史应同步清理残留的 MCP 历史快照（MCP 未开启时一并清理个性快照）。
        std::fs::write(dir.join(crate::mcp::NSH_MCP_HISTORY_FILE), b"{}").unwrap();
        std::fs::write(dir.join(crate::mcp::NSH_MCP_PERSONA_FILE), b"{}").unwrap();
        assert_eq!(clear_all_history_and_rules(&dir).unwrap(), None);
        assert!(!dir.join(crate::mcp::NSH_MCP_HISTORY_FILE).exists());
        assert!(!dir.join(crate::mcp::NSH_MCP_PERSONA_FILE).exists());

        // 若快照路径异常无法删除，事务已提交仍返回 Ok(Some(warning)) 而非 Err，且数据库已清空。
        upsert_record(&dir, &both).unwrap();
        std::fs::create_dir(dir.join(crate::mcp::NSH_MCP_HISTORY_FILE)).unwrap();
        let warn = clear_all_history_and_rules(&dir)
            .expect("DB commit succeeded so clear must return Ok")
            .expect("failed snapshot cleanup must surface warning");
        assert!(!warn.is_empty());
        let check_conn = Connection::open(db_path_in(&dir)).unwrap();
        let remaining: i64 = check_conn
            .query_row("SELECT COUNT(*) FROM history_entries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(remaining, 0);
        drop(check_conn);
        let _ = std::fs::remove_dir(dir.join(crate::mcp::NSH_MCP_HISTORY_FILE));

        // 存量非 JSON smart_input 归一化：已合法 JSON 保持逐字节不变，纯文本转为合法 JSON，空串转 NULL。
        let legacy_smart_run = r#"{"templateId":"t1","inputText":"原句","learningContext":{"rules":[]},"output":"润色"}"#;
        let legacy_empty_out = r#"{"templateId":"t1","inputText":"仅输入","output":""}"#;
        let seed = Connection::open(db_path_in(&dir)).unwrap();
        seed.execute(
            "INSERT INTO history_entries
             (id, created_at, task_kind, source_text, output_text, smart_input, status)
             VALUES ('legacy-plain', 1740300010, 'dictation', 's1', 'o1', '[System]\n旧版纯文本', 'succeeded'),
                    ('legacy-blank', 1740300011, 'dictation', 's2', 'o2', '   ', 'succeeded'),
                    ('legacy-valid', 1740300012, 'dictation', 's3', 'o3', ?1, 'succeeded'),
                    ('legacy-empty-out', 1740300013, 'dictation', 's4', 'o4', ?2, 'succeeded')",
            params![legacy_smart_run, legacy_empty_out],
        )
        .unwrap();
        drop(seed);

        normalize_formal_smart_input_json(&dir).unwrap();
        wal_checkpoint_truncate(&dir);
        release_cached_connection();

        let verify = Connection::open(db_path_in(&dir)).unwrap();
        let plain_after: String = verify
            .query_row("SELECT smart_input FROM history_entries WHERE id = 'legacy-plain'", [], |r| r.get(0))
            .unwrap();
        let plain_json: serde_json::Value = serde_json::from_str(&plain_after).unwrap();
        assert_eq!(plain_json["input"], "[System]\n旧版纯文本");

        let blank_after: Option<String> = verify
            .query_row("SELECT smart_input FROM history_entries WHERE id = 'legacy-blank'", [], |r| r.get(0))
            .unwrap();
        assert!(blank_after.is_none());

        let valid_after: String = verify
            .query_row("SELECT smart_input FROM history_entries WHERE id = 'legacy-valid'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(valid_after, legacy_smart_run);

        verify
            .execute(
                "UPDATE history_entries SET smart_input = json_remove(smart_input, '$.learningContext')",
                [],
            )
            .expect("json_remove must succeed after normalize_formal_smart_input_json");
        drop(verify);

        // 解析旧版 SmartTextRun（含非空 output 与空 output）时不丢输入侧上下文。
        assert_eq!(
            parse_formal_smart_input(Some(legacy_smart_run)),
            (legacy_smart_run.to_owned(), "润色".to_owned())
        );
        assert_eq!(
            parse_formal_smart_input(Some(legacy_empty_out)),
            (legacy_empty_out.to_owned(), String::new())
        );

        // 损坏数据库时 normalize_formal_smart_input_json 必须报错以便中止回退。
        let bad_dir = std::env::temp_dir().join(format!(
            "sayit-smart-input-corrupt-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&bad_dir).unwrap();
        std::fs::write(db_path_in(&bad_dir), b"not-a-valid-sqlite-database").unwrap();
        assert!(normalize_formal_smart_input_json(&bad_dir).is_err());

        release_cached_connection();
        let _ = std::fs::remove_dir_all(&bad_dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrated_and_existing_rules_preserve_formal_updated_at_semantics() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-rule-updated-at-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let created = 1_700_000_000i64;
        let recent_updated = 1_730_000_000i64;

        // 1. 首次从 2.2.12 correction_rules 迁移：保留 updated_at，effective_ts 使用 updated_at
        {
            let conn = Connection::open(db_path_in(&dir)).unwrap();
            conn.execute_batch(
                "CREATE TABLE correction_rules (
                   id TEXT PRIMARY KEY,
                   pair_key TEXT NOT NULL,
                   rule_key TEXT NOT NULL UNIQUE,
                   before_text TEXT NOT NULL,
                   after_text TEXT NOT NULL,
                   app_name TEXT NOT NULL DEFAULT '',
                   scope TEXT NOT NULL DEFAULT 'app',
                   origin TEXT NOT NULL DEFAULT 'manual',
                   status TEXT NOT NULL DEFAULT 'active',
                   evidence_count INTEGER NOT NULL DEFAULT 1,
                   confirmed_count INTEGER NOT NULL DEFAULT 1,
                   negative_count INTEGER NOT NULL DEFAULT 0,
                   created_at INTEGER NOT NULL,
                   updated_at INTEGER NOT NULL,
                   last_used_at INTEGER
                 );",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO correction_rules
                 (id, pair_key, rule_key, before_text, after_text, app_name, scope, origin, status,
                  evidence_count, confirmed_count, negative_count, created_at, updated_at, last_used_at)
                 VALUES ('legacy-edited-rule', 'pk1', 'rk1', '旧称', '新称', 'WeChat', 'app', 'manual', 'active',
                         2, 2, 0, ?1, ?2, NULL)",
                params![created, recent_updated],
            )
            .unwrap();
        }
        let first = load_from(&dir);
        assert_eq!(first.learned.len(), 1);
        assert_eq!(first.learned[0].created_at, created);
        assert_eq!(first.learned[0].updated_at, Some(recent_updated));
        assert_eq!(first.learned[0].last_used_at, None);
        assert_eq!(first.learned[0].effective_ts(), recent_updated);
        wal_checkpoint_truncate(&dir);

        // 2. 模拟已迁移过的旧版 nsh_learned_rules（payload_json 中无 updated_at 字段）：
        // 重载时应兼容并从旧表 correction_rules 补齐 updated_at。
        {
            let conn = Connection::open(db_path_in(&dir)).unwrap();
            let raw: String = conn
                .query_row("SELECT payload_json FROM nsh_learned_rules LIMIT 1", [], |r| {
                    r.get(0)
                })
                .unwrap();
            let mut obj: serde_json::Map<String, serde_json::Value> =
                serde_json::from_str(&raw).unwrap();
            obj.remove("updated_at");
            let stripped = serde_json::to_string(&obj).unwrap();
            conn.execute(
                "UPDATE nsh_learned_rules SET payload_json = ?1",
                params![stripped],
            )
            .unwrap();
        }
        release_cached_connection();
        let reloaded = load_from(&dir);
        assert_eq!(reloaded.learned.len(), 1);
        assert_eq!(reloaded.learned[0].updated_at, Some(recent_updated));
        assert_eq!(reloaded.learned[0].effective_ts(), recent_updated);

        wal_checkpoint_truncate(&dir);
        release_cached_connection();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
