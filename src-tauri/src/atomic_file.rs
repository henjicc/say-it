//! 跨平台原子替换文件实现，供主程序、`sayit-mcp`、`sayit-sdk-host` 与 `sayit-nsh` 共用。
//!
//! 在 Windows 上，杀毒软件或索引服务可能短暂以不允许删除的方式打开目标文件，导致
//! `MoveFileExW` 偶发返回拒绝访问(5)、共享冲突(32)或锁定冲突(33)。此处仅对这三类
//! 瞬时错误做总时长约 200ms 内的短暂退避重试，其余错误立即返回。

use std::io;
use std::path::Path;

#[cfg(windows)]
const ERROR_ACCESS_DENIED: u32 = 5;
#[cfg(windows)]
const ERROR_SHARING_VIOLATION: u32 = 32;
#[cfg(windows)]
const ERROR_LOCK_VIOLATION: u32 = 33;
#[cfg(windows)]
const MAX_RETRY_DURATION: std::time::Duration = std::time::Duration::from_millis(200);
#[cfg(windows)]
const INITIAL_RETRY_BACKOFF: std::time::Duration = std::time::Duration::from_millis(10);
#[cfg(windows)]
const MAX_RETRY_BACKOFF: std::time::Duration = std::time::Duration::from_millis(50);

/// 原子替换目标文件，失败时返回带统一前缀的中文错误文本。
pub(crate) fn replace_file_atomically(source: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        replace_file_win32(source, destination)
            .map_err(|error| format!("原子替换文件失败：{error}"))
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(source, destination).map_err(|error| format!("原子替换文件失败：{error}"))
    }
}

/// 原子替换目标文件，保留 `std::io::Error` 供只需要 I/O 错误类型的调用方使用。
// 仅 sayit-nsh 使用，say-it / sayit-mcp / sayit-sdk-host 只调 replace_file_atomically；
// 待跨 crate #[path] 复用收口为统一库 crate 后移除。
#[allow(dead_code)]
pub(crate) fn replace_file_io(source: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        replace_file_win32(source, destination).map_err(win32_error_to_io)
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(source, destination)
    }
}

#[cfg(windows)]
fn win32_error_code(error: &windows::core::Error) -> Option<u32> {
    let bits = error.code().0 as u32;
    if (bits & 0xFFFF_0000) == 0x8007_0000 {
        Some(bits & 0xFFFF)
    } else {
        None
    }
}

#[cfg(windows)]
fn is_transient_replace_error(error: &windows::core::Error) -> bool {
    matches!(
        win32_error_code(error),
        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
    )
}

#[cfg(windows)]
fn win32_error_to_io(error: windows::core::Error) -> io::Error {
    if let Some(code) = win32_error_code(&error) {
        io::Error::from_raw_os_error(code as i32)
    } else {
        io::Error::other(error.to_string())
    }
}

#[cfg(windows)]
fn replace_file_win32(source: &Path, destination: &Path) -> windows::core::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::time::Instant;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let src_wide: Vec<u16> = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_wide: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let deadline = Instant::now() + MAX_RETRY_DURATION;
    let mut backoff = INITIAL_RETRY_BACKOFF;

    loop {
        let result = unsafe {
            MoveFileExW(
                PCWSTR(src_wide.as_ptr()),
                PCWSTR(dst_wide.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        match result {
            Ok(()) => return Ok(()),
            Err(error) => {
                if !is_transient_replace_error(&error) {
                    return Err(error);
                }
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    return Err(error);
                };
                if remaining.is_zero() {
                    return Err(error);
                }
                std::thread::sleep(backoff.min(remaining));
                backoff = (backoff * 2).min(MAX_RETRY_BACKOFF);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs::{self, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "say-it-atomic-file-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn retries_and_succeeds_after_non_delete_handle_releases() {
        let dir = temp_test_dir("transient-release");
        let target = dir.join("target.json");
        let source = dir.join("target.json.tmp");
        fs::write(&target, b"original-content").unwrap();
        fs::write(&source, b"updated-content").unwrap();

        // 以不含 FILE_SHARE_DELETE 的共享模式打开目标文件，模拟杀毒/索引软件短暂占用。
        let holder = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&target)
            .unwrap();

        let started = Instant::now();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            drop(holder);
        });

        replace_file_atomically(&source, &target).unwrap();
        let elapsed = started.elapsed();
        releaser.join().unwrap();

        assert!(
            elapsed >= Duration::from_millis(45),
            "预期在句柄占用期间触发重试，但耗时过短：{elapsed:?}"
        );
        assert_eq!(fs::read(&target).unwrap(), b"updated-content");
        assert!(!source.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn persistent_non_delete_handle_times_out_and_preserves_original() {
        let dir = temp_test_dir("persistent-hold");
        let target = dir.join("target.json");
        let source = dir.join("target.json.tmp");
        fs::write(&target, b"original-content").unwrap();
        fs::write(&source, b"updated-content").unwrap();

        let holder = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&target)
            .unwrap();

        let started = Instant::now();
        let err = replace_file_atomically(&source, &target).unwrap_err();
        let elapsed = started.elapsed();
        drop(holder);

        assert!(
            err.contains("0x80070005") || err.contains("拒绝访问"),
            "预期返回拒绝访问原错误，实际为：{err}"
        );
        assert!(
            elapsed >= Duration::from_millis(160) && elapsed < Duration::from_millis(1000),
            "预期重试总时长约 200ms 后按时超时，实际耗时：{elapsed:?}"
        );
        assert_eq!(fs::read(&target).unwrap(), b"original-content");
        assert!(source.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn non_transient_error_returns_immediately_without_retry() {
        let dir = temp_test_dir("non-transient");
        let target = dir.join("target.json");
        let missing_source = dir.join("does-not-exist.tmp");
        fs::write(&target, b"original-content").unwrap();

        let started = Instant::now();
        let err = replace_file_atomically(&missing_source, &target).unwrap_err();
        let elapsed = started.elapsed();

        assert!(err.contains("原子替换文件失败"));
        assert!(
            elapsed < Duration::from_millis(100),
            "非瞬时错误不应进入重试，实际耗时：{elapsed:?}"
        );
        assert_eq!(fs::read(&target).unwrap(), b"original-content");
        fs::remove_dir_all(&dir).unwrap();
    }
}
