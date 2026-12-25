//! 本地历史、累计使用统计与个性化学习规则的 SQLite WAL 持久化存储。
//!
//! 存放在 `effective_data_dir()/history.sqlite3`，移除 NSH Storage 5 MiB 与 100 条截断限制，
//! 随数据目录迁移与重置一并同步，并在损坏时自动备份重建与呈现恢复横幅。

use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::history::{LearnedRule, Record, UsageTotals};

pub const HISTORY_DB_FILE: &str = "history.sqlite3";
pub const HISTORY_DB_WAL_FILE: &str = "history.sqlite3-wal";
pub const HISTORY_DB_SHM_FILE: &str = "history.sqlite3-shm";
pub const RECOVERY_NOTICE_FILE: &str = "history-recovery.json";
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

fn wal_path_for(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push("-wal");
    PathBuf::from(os)
}

fn open_connection(path: &Path) -> Result<Connection, rusqlite::Error> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA foreign_keys=ON;
         PRAGMA synchronous=NORMAL;
         PRAGMA journal_size_limit=4194304;
         PRAGMA busy_timeout=3000;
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
         );",
    )?;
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
            serde_json::json!({ "notice": notice }).to_string(),
        );
    }
    notice
}

pub fn load_from(dir: &Path) -> LoadedHistoryDb {
    let path = db_path_in(dir);
    let mut recovery_notice = std::fs::read_to_string(dir.join(RECOVERY_NOTICE_FILE))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| v.get("notice").and_then(|n| n.as_str()).map(str::to_owned));
    let key = normalize_db_path(&path);
    let mut slot = lock_cached();
    let read_all = |conn: &Connection| -> Result<
        (Vec<Record>, Vec<LearnedRule>, Option<UsageTotals>, String),
        rusqlite::Error,
    > {
        let records = load_records(conn)?;
        let learned = load_rules(conn)?;
        let totals = load_totals(conn)?;
        let expression_draft = load_expression_draft(conn)?;
        Ok((records, learned, totals, expression_draft))
    };

    if slot.as_ref().is_some_and(|(p, _)| *p == key) {
        let (_, conn) = slot.as_ref().expect("cached sqlite connection");
        match read_all(conn) {
            Ok((records, learned, totals, expression_draft)) => {
                return LoadedHistoryDb {
                    records,
                    learned,
                    totals,
                    expression_draft,
                    recovery_notice,
                    writable: true,
                };
            }
            Err(_) => {
                // 复用连接异常或底层文件已变，丢弃脏句柄后走完整冷开与损坏恢复逻辑。
                slot.take();
            }
        }
    } else {
        slot.take();
    }

    let open_and_read = |slot: &mut Option<(PathBuf, Connection)>| {
        let conn = open_connection(&path)?;
        let loaded = read_all(&conn)?;
        *slot = Some((key.clone(), conn));
        Ok::<_, rusqlite::Error>(loaded)
    };

    let loaded = match open_and_read(&mut slot) {
        Ok(data) => data,
        Err(err) if is_corrupt(&err) => {
            drop(slot);
            let notice = quarantine_corrupt_db(&path);
            recovery_notice = Some(notice);
            let mut retry_slot = lock_cached();
            match open_and_read(&mut retry_slot) {
                Ok(data) => data,
                Err(_) => {
                    return LoadedHistoryDb {
                        recovery_notice,
                        writable: false,
                        ..Default::default()
                    };
                }
            }
        }
        Err(_) => {
            return LoadedHistoryDb {
                recovery_notice,
                writable: false,
                ..Default::default()
            };
        }
    };
    let (records, learned, totals, expression_draft) = loaded;
    LoadedHistoryDb {
        records,
        learned,
        totals,
        expression_draft,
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

pub fn save_expression_draft(dir: &Path, draft: &str) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        conn.execute(
            "INSERT INTO nsh_preference_draft (id, draft_text) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET draft_text = excluded.draft_text",
            params![draft],
        )
        .map_err(|e| format!("保存表达偏好草稿失败：{e}"))?;
        Ok(())
    })
}

/// 在单事务内原子提交历史记录增删改与学习规则全量快照，防止磁盘与内存状态分裂。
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
            tx.execute(
                "DELETE FROM nsh_history_records WHERE id = ?1",
                params![id.to_string()],
            )
            .map_err(|e| format!("删除历史记录失败：{e}"))?;
        }
        if !upsert_records.is_empty() {
            let mut stmt = tx
                .prepare("INSERT OR REPLACE INTO nsh_history_records (id, created_at, payload_json) VALUES (?1, ?2, ?3)")
                .map_err(|e| format!("准备写入历史失败：{e}"))?;
            for rec in upsert_records.iter().filter(|r| !r.is_transient()) {
                let json = serde_json::to_string(rec).map_err(|e| e.to_string())?;
                stmt.execute(params![rec.id.to_string(), rec.created_at, json])
                    .map_err(|e| format!("保存历史记录失败：{e}"))?;
            }
        }
        if let Some(rules) = rules {
            tx.execute("DELETE FROM nsh_learned_rules", [])
                .map_err(|e| format!("更新学习规则失败：{e}"))?;
            let mut stmt = tx
                .prepare("INSERT OR REPLACE INTO nsh_learned_rules (id, created_at, payload_json) VALUES (?1, ?2, ?3)")
                .map_err(|e| format!("准备写入学习规则失败：{e}"))?;
            for rule in rules {
                let json = serde_json::to_string(rule).map_err(|e| e.to_string())?;
                stmt.execute(params![rule.id.to_string(), rule.created_at, json])
                    .map_err(|e| format!("保存学习规则失败：{e}"))?;
            }
        }
        tx.commit().map_err(|e| format!("提交历史与学习记录失败：{e}"))
    })
}

/// 在单事务内原子清空全部历史记录与学习规则。
pub fn clear_all_history_and_rules(dir: &Path) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let tx = conn.transaction().map_err(|e| format!("写入历史事务失败：{e}"))?;
        tx.execute("DELETE FROM nsh_history_records", [])
            .map_err(|e| format!("清空历史记录失败：{e}"))?;
        tx.execute("DELETE FROM nsh_learned_rules", [])
            .map_err(|e| format!("清空学习规则失败：{e}"))?;
        tx.commit().map_err(|e| format!("提交清空历史事务失败：{e}"))
    })
}

pub fn save_all_records(dir: &Path, records: &[Record]) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let tx = conn.transaction().map_err(|e| format!("写入历史事务失败：{e}"))?;
        tx.execute("DELETE FROM nsh_history_records", [])
            .map_err(|e| format!("更新历史记录失败：{e}"))?;
        {
            let mut stmt = tx
                .prepare("INSERT OR REPLACE INTO nsh_history_records (id, created_at, payload_json) VALUES (?1, ?2, ?3)")
                .map_err(|e| format!("准备写入历史失败：{e}"))?;
            for rec in records.iter().filter(|r| !r.is_transient()) {
                let json = serde_json::to_string(rec).map_err(|e| e.to_string())?;
                stmt.execute(params![rec.id.to_string(), rec.created_at, json])
                    .map_err(|e| format!("保存历史记录失败：{e}"))?;
            }
        }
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
        conn.execute(
            "INSERT OR REPLACE INTO nsh_history_records (id, created_at, payload_json) VALUES (?1, ?2, ?3)",
            params![record.id.to_string(), record.created_at, json],
        )
        .map_err(|e| format!("保存历史记录失败：{e}"))?;
        Ok(())
    })
}

pub fn delete_record(dir: &Path, id: uuid::Uuid) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        conn.execute(
            "DELETE FROM nsh_history_records WHERE id = ?1",
            params![id.to_string()],
        )
        .map_err(|e| format!("删除历史记录失败：{e}"))?;
        Ok(())
    })
}

pub fn save_all_rules(dir: &Path, rules: &[LearnedRule]) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        let tx = conn.transaction().map_err(|e| format!("写入学习事务失败：{e}"))?;
        tx.execute("DELETE FROM nsh_learned_rules", [])
            .map_err(|e| format!("更新学习规则失败：{e}"))?;
        {
            let mut stmt = tx
                .prepare("INSERT OR REPLACE INTO nsh_learned_rules (id, created_at, payload_json) VALUES (?1, ?2, ?3)")
                .map_err(|e| format!("准备写入学习规则失败：{e}"))?;
            for rule in rules {
                let json = serde_json::to_string(rule).map_err(|e| e.to_string())?;
                stmt.execute(params![rule.id.to_string(), rule.created_at, json])
                    .map_err(|e| format!("保存学习规则失败：{e}"))?;
            }
        }
        tx.commit().map_err(|e| format!("提交学习规则失败：{e}"))
    })
}

pub fn save_totals(dir: &Path, totals: UsageTotals) -> Result<(), String> {
    let _guard = crate::settings_ext::try_enter_data_write()?;
    with_connection(&db_path_in(dir), |conn| {
        conn.execute(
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
        Ok(())
    })
}

pub fn reset_files(dir: &Path) {
    wal_checkpoint_truncate(dir);
    for name in [
        HISTORY_DB_FILE,
        HISTORY_DB_WAL_FILE,
        HISTORY_DB_SHM_FILE,
        RECOVERY_NOTICE_FILE,
    ] {
        let _ = std::fs::remove_file(dir.join(name));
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
}
