use std::collections::HashSet;
use std::ffi::c_void;
use std::fs;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HLOCAL, HWND, LPARAM, WPARAM};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW, SDDL_REVISION_1,
    SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR,
};
use windows::Win32::Storage::FileSystem::{
    GetFileAttributesW, MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, INVALID_FILE_ATTRIBUTES,
    MOVEFILE_DELAY_UNTIL_REBOOT,
};
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetSystemWow64DirectoryW};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{
    FOLDERID_ProgramData, SHGetKnownFolderPath, ShellExecuteExW, KF_FLAG_DEFAULT,
    SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SW_HIDE, WM_SETTINGCHANGE,
};
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
use winreg::RegKey;

use crate::ime::ImeDownloadProgress;

pub(crate) const SAYIT_TSF_CLSID: &str = "{7C4A91E2-8D35-4F0B-9A6E-2E5B1C8D4A10}";
pub(crate) const PRODUCTION_INSTALL_SUBDIR: &str = "SayItIME";
/// 当前分发的 `sayit-tsf-x64/x86.dll`（sayit-weasel v0.1.9）在编译期硬编码正式版 CLSID 与命名管道，
/// 尚未提供具备独立 CLSID/TIP/Pipe 的测试版 DLL；在独立 DLL 就绪前必须禁用测试版系统级 IME 冲突操作。
pub(crate) const NSH_BETA_TSF_DLL_ISOLATED: bool = false;
pub(crate) const DLL_X64_FILENAME: &str = "sayit-tsf-x64.dll";
pub(crate) const DLL_X86_FILENAME: &str = "sayit-tsf-x86.dll";
pub(crate) const CLI_ARG_REGISTER: &str = "--ime-register";
pub(crate) const CLI_ARG_UNREGISTER: &str = "--ime-unregister";
pub(crate) const CLI_ARG_SOURCE_DIR: &str = "--source-dir";

const EMBEDDED_MANIFEST_JSON: &str = include_str!("../../../ime-packs/windows-ime.json");
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TOTAL_TIMEOUT: Duration = Duration::from_secs(180);
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowsImeManifest {
    pub(crate) components: WindowsImeComponents,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowsImeComponents {
    pub(crate) tsf_shell: TsfShellManifest,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TsfShellManifest {
    pub(crate) status: String,
    pub(crate) version: Option<String>,
    #[allow(dead_code)]
    pub(crate) source_repo: String,
    #[allow(dead_code)]
    pub(crate) source_commit: Option<String>,
    #[serde(default)]
    pub(crate) files: Vec<TsfShellFile>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TsfShellFile {
    #[allow(dead_code)]
    pub(crate) arch: String,
    pub(crate) filename: String,
    pub(crate) url: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ImeCliAction {
    Register { source_dir: PathBuf },
    Unregister,
}

pub(crate) fn path_touches_production_dir(path: &Path) -> bool {
    path.components().any(|comp| {
        if let std::path::Component::Normal(seg) = comp {
            let text = seg.to_string_lossy();
            ["SayItData", crate::nsh_wire::PRODUCT_ID_PRODUCTION, PRODUCTION_INSTALL_SUBDIR]
                .iter()
                .any(|bad| text.eq_ignore_ascii_case(bad))
        } else {
            false
        }
    })
}

/// NSH 工作进程调用任何 TSF 系统级操作（注册、卸载、启动管道服务）前的统一硬拦截入口。
pub(crate) fn ensure_nsh_ime_isolated(
    product_id: &str,
    data_root: Option<&Path>,
) -> Result<(), String> {
    match product_id.trim() {
        crate::nsh_wire::NSH_PRODUCT_ID => {}
        crate::nsh_wire::PRODUCT_ID_PRODUCTION => {
            return Err("原生测试版工作进程禁止以正式版身份操作 Windows TSF 输入法".into());
        }
        other => {
            return Err(format!("未知的输入法产品身份「{other}」，已拒绝系统级操作"));
        }
    }
    if let Some(root) = data_root {
        if !root.is_absolute() || path_touches_production_dir(root) {
            return Err("测试版输入法词库数据目录必须独立且不得指向正式版目录".into());
        }
    }
    if !NSH_BETA_TSF_DLL_ISOLATED {
        return Err(crate::nsh_wire::NSH_IME_ISOLATION_BLOCK_REASON.into());
    }
    Ok(())
}

pub(crate) fn load_windows_ime_manifest() -> Result<WindowsImeManifest, String> {
    serde_json::from_str(EMBEDDED_MANIFEST_JSON)
        .map_err(|e| format!("解析 ime-packs/windows-ime.json 失败：{e}"))
}

/// 通过 Win32 Known Folder API 获取受信任的系统 ProgramData 路径，不依赖可被篡改的环境变量。
pub(crate) fn install_dir() -> Result<PathBuf, String> {
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_ProgramData, KF_FLAG_DEFAULT, None)
            .map_err(|e| format!("查询系统 ProgramData 目录失败：{e}"))?;
        let decoded = raw
            .to_string()
            .map_err(|e| format!("解码系统 ProgramData 路径失败：{e}"));
        CoTaskMemFree(Some(raw.0 as *const c_void));
        Ok(PathBuf::from(decoded?).join("SayItIME"))
    }
}

pub(crate) fn is_tsf_registered() -> bool {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let clsid_key = format!(r"SOFTWARE\Classes\CLSID\{SAYIT_TSF_CLSID}\InprocServer32");
    let tip_key = format!(r"SOFTWARE\Microsoft\CTF\TIP\{SAYIT_TSF_CLSID}");
    hklm.open_subkey_with_flags(&clsid_key, KEY_READ).is_ok()
        && hklm.open_subkey_with_flags(&tip_key, KEY_READ).is_ok()
}

/// 按 Windows `CommandLineToArgvW` 规则转义单个命令行参数（处理空格、引号与尾随反斜杠）。
pub(crate) fn quote_windows_arg(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut pending_backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            pending_backslashes += 1;
        } else if ch == '"' {
            for _ in 0..(pending_backslashes * 2 + 1) {
                out.push('\\');
            }
            out.push('"');
            pending_backslashes = 0;
        } else {
            for _ in 0..pending_backslashes {
                out.push('\\');
            }
            pending_backslashes = 0;
            out.push(ch);
        }
    }
    for _ in 0..(pending_backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

pub(crate) fn parse_cli_action<I, S>(args: I) -> Result<Option<ImeCliAction>, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let items: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut is_register = false;
    let mut is_unregister = false;
    let mut source_dir: Option<PathBuf> = None;

    let mut i = 1;
    while i < items.len() {
        match items[i].as_str() {
            CLI_ARG_REGISTER => is_register = true,
            CLI_ARG_UNREGISTER => is_unregister = true,
            CLI_ARG_SOURCE_DIR => {
                let next = items
                    .get(i + 1)
                    .ok_or_else(|| "缺少 --source-dir 参数值".to_string())?;
                source_dir = Some(PathBuf::from(next));
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }

    if is_register && is_unregister {
        return Err("不能同时指定 --ime-register 与 --ime-unregister".to_string());
    }
    if is_register {
        let dir = source_dir.ok_or_else(|| "--ime-register 必须指定 --source-dir".to_string())?;
        return Ok(Some(ImeCliAction::Register { source_dir: dir }));
    }
    if is_unregister {
        return Ok(Some(ImeCliAction::Unregister));
    }
    Ok(None)
}

/// 在 main() 最顶部调用：若进程以提权辅助子命令启动，则静默执行并直接退出进程。
pub(crate) fn handle_cli_subcommand_if_present() -> Option<i32> {
    match parse_cli_action(std::env::args()) {
        Ok(Some(ImeCliAction::Register { source_dir })) => {
            match execute_elevated_register(&source_dir) {
                Ok(()) => Some(0),
                Err(err) => {
                    eprintln!("[ime-register] {err}");
                    Some(1)
                }
            }
        }
        Ok(Some(ImeCliAction::Unregister)) => match execute_elevated_unregister() {
            Ok(()) => Some(0),
            Err(err) => {
                eprintln!("[ime-unregister] {err}");
                Some(1)
            }
        },
        Ok(None) => None,
        Err(err) => {
            eprintln!("[ime-cli] {err}");
            Some(2)
        }
    }
}

fn compute_sha256_direct(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path)
        .map_err(|e| format!("打开文件 {} 计算校验和失败：{e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取文件 {} 计算校验和失败：{e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn expected_tsf_sha256(manifest: &WindowsImeManifest, filename: &str) -> Result<String, String> {
    manifest
        .components
        .tsf_shell
        .files
        .iter()
        .find(|f| f.filename == filename)
        .map(|f| f.sha256.clone())
        .filter(|h| h.len() == 64)
        .ok_or_else(|| format!("内置清单缺少 {filename} 的有效 SHA256"))
}

pub(crate) async fn ensure_tsf_dlls_cached<F>(
    app: &tauri::AppHandle,
    on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(ImeDownloadProgress),
{
    crate::application::data_root::ensure_writable(app)?;
    let root = crate::application::data_root::data_root(app)?;
    ensure_tsf_dlls_cached_in(&root, on_progress).await
}

pub(crate) async fn ensure_tsf_dlls_cached_in<F>(
    data_root: &Path,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(ImeDownloadProgress),
{
    let manifest = load_windows_ime_manifest()?;
    let tsf = manifest.components.tsf_shell;
    if tsf.status != "ready" || tsf.files.len() < 2 {
        return Err("Windows TSF 外壳清单尚未就绪".to_string());
    }
    let version = tsf
        .version
        .as_deref()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "Windows TSF 外壳清单缺少版本号".to_string())?;

    let cache_dir = data_root.join("ime").join("tsf").join(version);
    fs::create_dir_all(&cache_dir).map_err(|e| format!("创建输入法外壳缓存目录失败：{e}"))?;

    let total_bytes: u64 = tsf.files.iter().map(|f| f.size).sum();
    let mut completed_bytes: u64 = 0;

    let client = reqwest::Client::builder()
        .user_agent("SayIt-IME-Installer")
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .read_timeout(DOWNLOAD_READ_TIMEOUT)
        .timeout(DOWNLOAD_TOTAL_TIMEOUT)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                attempt.error("输入法外壳下载重定向次数过多")
            } else if attempt.url().scheme() != "https" {
                attempt.error("输入法外壳下载禁止重定向到非 HTTPS 地址")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|e| format!("创建下载客户端失败：{e}"))?;

    for file in &tsf.files {
        let dest = cache_dir.join(&file.filename);
        if dest.is_file() {
            if let Ok(existing_hash) = crate::providers::model_download::sha256_of(&dest) {
                if existing_hash.eq_ignore_ascii_case(&file.sha256) {
                    completed_bytes += file.size;
                    on_progress(ImeDownloadProgress {
                        filename: file.filename.clone(),
                        downloaded_bytes: completed_bytes,
                        total_bytes,
                    });
                    continue;
                }
            }
        }

        let part = cache_dir.join(format!("{}.part", file.filename));
        let response = client
            .get(&file.url)
            .send()
            .await
            .map_err(|e| format!("下载 {} 失败：{e}", file.filename))?;
        if !response.status().is_success() {
            return Err(format!(
                "下载 {} 失败：HTTP {}",
                file.filename,
                response.status()
            ));
        }
        if let Some(content_len) = response.content_length() {
            if content_len > file.size {
                return Err(format!(
                    "{} 响应体大小超出清单声明上限（响应 {} > 上限 {}）",
                    file.filename, content_len, file.size
                ));
            }
        }

        let mut out = tokio::fs::File::create(&part)
            .await
            .map_err(|e| format!("创建临时文件失败：{e}"))?;
        let mut hasher = Sha256::new();
        let mut stream = response.bytes_stream();
        let mut file_downloaded: u64 = 0;
        let mut last_emit = Instant::now();
        let mut last_emitted_pct: u64 = 0;

        while let Some(chunk) = stream.next().await {
            let bytes = match chunk {
                Ok(b) => b,
                Err(e) => {
                    drop(out);
                    let _ = fs::remove_file(&part);
                    return Err(format!("读取下载流失败：{e}"));
                }
            };
            file_downloaded = file_downloaded.saturating_add(bytes.len() as u64);
            if file_downloaded > file.size {
                drop(out);
                let _ = fs::remove_file(&part);
                return Err(format!(
                    "{} 下载字节数超出清单上限（已下载 {} > 上限 {}）",
                    file.filename, file_downloaded, file.size
                ));
            }
            hasher.update(&bytes);
            if let Err(e) = out.write_all(&bytes).await {
                drop(out);
                let _ = fs::remove_file(&part);
                return Err(format!("写入临时文件失败：{e}"));
            }

            let overall = completed_bytes + file_downloaded;
            let pct = if total_bytes > 0 {
                (overall * 100) / total_bytes
            } else {
                100
            };
            if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL
                || pct >= last_emitted_pct.saturating_add(2)
            {
                last_emit = Instant::now();
                last_emitted_pct = pct;
                on_progress(ImeDownloadProgress {
                    filename: file.filename.clone(),
                    downloaded_bytes: overall,
                    total_bytes,
                });
            }
        }
        out.flush()
            .await
            .map_err(|e| format!("刷盘临时文件失败：{e}"))?;
        drop(out);

        let actual_sha = format!("{:x}", hasher.finalize());
        if !actual_sha.eq_ignore_ascii_case(&file.sha256) {
            let _ = fs::remove_file(&part);
            return Err(format!(
                "{} SHA256 校验失败：期望 {}，实际 {}",
                file.filename, file.sha256, actual_sha
            ));
        }

        fs::rename(&part, &dest).map_err(|e| format!("提交下载文件 {} 失败：{e}", file.filename))?;
        completed_bytes += file.size;
        on_progress(ImeDownloadProgress {
            filename: file.filename.clone(),
            downloaded_bytes: completed_bytes,
            total_bytes,
        });
    }

    Ok(cache_dir)
}

pub(crate) fn invoke_elevated_register(source_dir: &Path) -> Result<(), String> {
    let dir_str = source_dir.as_os_str().to_string_lossy();
    let params = format!(
        "{CLI_ARG_REGISTER} {CLI_ARG_SOURCE_DIR} {}",
        quote_windows_arg(&dir_str)
    );
    run_self_elevated(&params)
}

pub(crate) fn invoke_elevated_unregister() -> Result<(), String> {
    run_self_elevated(CLI_ARG_UNREGISTER)
}

fn run_self_elevated(params: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("定位主程序路径失败：{e}"))?;
    let exe_w: Vec<u16> = exe
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let verb_w: Vec<u16> = "runas\0".encode_utf16().collect();
    let params_w: Vec<u16> = params.encode_utf16().chain(std::iter::once(0)).collect();

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: HWND::default(),
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(exe_w.as_ptr()),
        lpParameters: PCWSTR(params_w.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };

    unsafe {
        ShellExecuteExW(&mut sei)
            .map_err(|e| format!("请求管理员权限失败（或用户取消了 UAC）：{e}"))?;
        if sei.hProcess.is_invalid() {
            return Err("提权子进程未返回有效句柄".to_string());
        }
        WaitForSingleObject(sei.hProcess, INFINITE);
        let mut exit_code: u32 = 1;
        let _ = GetExitCodeProcess(sei.hProcess, &mut exit_code);
        let _ = CloseHandle(sei.hProcess);
        if exit_code != 0 {
            return Err(format!("提权子命令执行失败（退出码 {exit_code}）"));
        }
    }
    Ok(())
}

/// 授予目录与 DLL `ALL APPLICATION PACKAGES` (S-1-15-2-1) 和 `Users` 读取执行权限，
/// 同时仅允许 SYSTEM 与 Administrators 写入，防止非提权进程篡改已部署 DLL。
fn apply_appcontainer_readable_acl(path: &Path) -> Result<(), String> {
    const ACL_SDDL: &str =
        "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;OICI;0x1200a9;;;AC)";
    let sddl_w: Vec<u16> = ACL_SDDL.encode_utf16().chain(std::iter::once(0)).collect();
    let mut path_w: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .map_err(|e| format!("解析目录权限 SDDL 失败：{e}"))?;

        let mut dacl_present = false.into();
        let mut dacl_defaulted = false.into();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let get_res =
            GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl, &mut dacl_defaulted);
        if let Err(e) = get_res {
            let _ = LocalFree(HLOCAL(sd.0));
            return Err(format!("提取安全描述符 DACL 失败：{e}"));
        }

        let err = SetNamedSecurityInfoW(
            PWSTR(path_w.as_mut_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl),
            None,
        );
        let _ = LocalFree(HLOCAL(sd.0));
        if err.0 != 0 {
            return Err(format!(
                "设置 {} 权限失败（Win32 错误码 {}）",
                path.display(),
                err.0
            ));
        }
    }
    Ok(())
}

fn schedule_reboot_delete(path: &Path) -> Result<(), String> {
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        MoveFileExW(
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        )
        .map_err(|e| format!("标记重启清理 {} 失败：{e}", path.display()))
    }
}

/// 删除或替换可能正被宿主进程锁定的 DLL：若直接删除失败，则同目录重命名并标记重启后删除。
/// 返回 `Ok(Some(deferred_path))` 表示已重命名并登记延迟删除；`Ok(None)` 表示已立即清理或不存在。
pub(crate) fn remove_or_schedule_reboot_delete(path: &Path) -> Result<Option<PathBuf>, String> {
    if !path.exists() {
        return Ok(None);
    }
    if fs::remove_file(path).is_ok() {
        return Ok(None);
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("sayit-tsf.dll");
    let deferred = path.with_file_name(format!("{file_name}.old.{ts}"));
    fs::rename(path, &deferred)
        .map_err(|e| format!("DLL {} 正在被占用且重命名失败：{e}", path.display()))?;
    schedule_reboot_delete(&deferred)?;
    Ok(Some(deferred))
}

fn cleanup_historical_old_files(target_dir: &Path, freshly_deferred: &HashSet<PathBuf>) {
    let Ok(entries) = fs::read_dir(target_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if freshly_deferred.contains(&p) {
            continue;
        }
        if p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.contains(".old."))
        {
            // 仅尝试直接删除已解除占用的历史遗留文件，不再对 `.old.` 二次重命名。
            let _ = fs::remove_file(&p);
        }
    }
}

fn reject_reparse_point(path: &Path) -> Result<(), String> {
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
    if attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
        return Err(format!(
            "拒绝操作包含重解析点/符号链接的路径：{}",
            path.display()
        ));
    }
    Ok(())
}

fn regsvr32_exe(is_x86: bool) -> PathBuf {
    let mut buf = vec![0u16; 260];
    let len = unsafe {
        if is_x86 {
            GetSystemWow64DirectoryW(Some(&mut buf))
        } else {
            GetSystemDirectoryW(Some(&mut buf))
        }
    } as usize;
    if len > 0 && len < buf.len() {
        let dir = String::from_utf16_lossy(&buf[..len]);
        return PathBuf::from(dir).join("regsvr32.exe");
    }
    let fallback = if is_x86 {
        r"C:\Windows\SysWOW64\regsvr32.exe"
    } else {
        r"C:\Windows\System32\regsvr32.exe"
    };
    PathBuf::from(fallback)
}

fn run_regsvr32(dll_path: &Path, is_x86: bool, unregister: bool) -> Result<(), String> {
    let exe = regsvr32_exe(is_x86);
    if !exe.is_file() {
        if is_x86 {
            return Ok(());
        }
        return Err(format!("找不到 {}", exe.display()));
    }
    let mut cmd = Command::new(&exe);
    cmd.arg("/s");
    if unregister {
        cmd.arg("/u");
    }
    cmd.arg(dll_path);
    let status = cmd
        .status()
        .map_err(|e| format!("执行 {} 失败：{e}", exe.display()))?;
    if !status.success() {
        return Err(format!(
            "{} 返回失败状态 {:?}（目标 {}）",
            exe.display(),
            status.code(),
            dll_path.display()
        ));
    }
    Ok(())
}

fn broadcast_input_language_refresh() {
    let param: Vec<u16> = "intl\0".encode_utf16().collect();
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(param.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            1000,
            None,
        );
    }
}

fn verify_deployed_dll_hashes(
    manifest: &WindowsImeManifest,
    dst_x64: &Path,
    dst_x86: &Path,
) -> Result<(), String> {
    let expected_x64 = expected_tsf_sha256(manifest, DLL_X64_FILENAME)?;
    let expected_x86 = expected_tsf_sha256(manifest, DLL_X86_FILENAME)?;

    let actual_x64 = compute_sha256_direct(dst_x64)?;
    if !actual_x64.eq_ignore_ascii_case(&expected_x64) {
        return Err(format!(
            "部署后的 {DLL_X64_FILENAME} SHA256 校验失败：期望 {expected_x64}，实际 {actual_x64}"
        ));
    }

    let actual_x86 = compute_sha256_direct(dst_x86)?;
    if !actual_x86.eq_ignore_ascii_case(&expected_x86) {
        return Err(format!(
            "部署后的 {DLL_X86_FILENAME} SHA256 校验失败：期望 {expected_x86}，实际 {actual_x86}"
        ));
    }
    Ok(())
}

fn execute_elevated_register(source_dir: &Path) -> Result<(), String> {
    let manifest = load_windows_ime_manifest()?;
    let src_x64 = source_dir.join(DLL_X64_FILENAME);
    let src_x86 = source_dir.join(DLL_X86_FILENAME);
    if !src_x64.is_file() || !src_x86.is_file() {
        return Err(format!(
            "源目录 {} 缺少 {DLL_X64_FILENAME} 或 {DLL_X86_FILENAME}",
            source_dir.display()
        ));
    }

    let target_dir = install_dir()?;
    reject_reparse_point(&target_dir)?;
    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("创建部署目录 {} 失败：{e}", target_dir.display()))?;
    reject_reparse_point(&target_dir)?;
    // 先锁定目标目录权限，再将文件复制进受保护目录并在目标位置复验 SHA256，杜绝 TOCTOU。
    apply_appcontainer_readable_acl(&target_dir)?;

    let dst_x64 = target_dir.join(DLL_X64_FILENAME);
    let dst_x86 = target_dir.join(DLL_X86_FILENAME);
    reject_reparse_point(&dst_x64)?;
    reject_reparse_point(&dst_x86)?;

    let _ = remove_or_schedule_reboot_delete(&dst_x64)?;
    let _ = remove_or_schedule_reboot_delete(&dst_x86)?;

    fs::copy(&src_x64, &dst_x64).map_err(|e| format!("复制 x64 TSF DLL 失败：{e}"))?;
    fs::copy(&src_x86, &dst_x86).map_err(|e| format!("复制 x86 TSF DLL 失败：{e}"))?;

    apply_appcontainer_readable_acl(&dst_x64)?;
    apply_appcontainer_readable_acl(&dst_x86)?;

    if let Err(err) = verify_deployed_dll_hashes(&manifest, &dst_x64, &dst_x86) {
        let _ = fs::remove_file(&dst_x64);
        let _ = fs::remove_file(&dst_x86);
        return Err(err);
    }

    run_regsvr32(&dst_x64, false, false)?;
    run_regsvr32(&dst_x86, true, false)?;
    broadcast_input_language_refresh();
    Ok(())
}

fn verify_single_dll_hash(
    manifest: &WindowsImeManifest,
    filename: &str,
    path: &Path,
) -> bool {
    let Ok(expected) = expected_tsf_sha256(manifest, filename) else {
        return false;
    };
    let Ok(actual) = compute_sha256_direct(path) else {
        return false;
    };
    actual.eq_ignore_ascii_case(&expected)
}

fn execute_elevated_unregister() -> Result<(), String> {
    let target_dir = install_dir()?;
    reject_reparse_point(&target_dir)?;
    let dst_x64 = target_dir.join(DLL_X64_FILENAME);
    let dst_x86 = target_dir.join(DLL_X86_FILENAME);
    reject_reparse_point(&dst_x64)?;
    reject_reparse_point(&dst_x86)?;

    // 仅在目录与目标 DLL 本身均完成受保护 DACL 锁权、确认非重解析点且通过内置清单 SHA256 校验后，
    // 才以管理员身份调用 regsvr32 /u，防止普通用户预建 ProgramData\SayItIME 并保留子文件写 ACE 触发 TOCTOU LPE。
    let manifest = load_windows_ime_manifest().ok();
    if target_dir.is_dir() {
        apply_appcontainer_readable_acl(&target_dir)?;
    }
    if dst_x64.is_file() {
        apply_appcontainer_readable_acl(&dst_x64)?;
        reject_reparse_point(&dst_x64)?;
        if manifest
            .as_ref()
            .is_some_and(|m| verify_single_dll_hash(m, DLL_X64_FILENAME, &dst_x64))
        {
            let _ = run_regsvr32(&dst_x64, false, true);
        }
    }
    if dst_x86.is_file() {
        apply_appcontainer_readable_acl(&dst_x86)?;
        reject_reparse_point(&dst_x86)?;
        if manifest
            .as_ref()
            .is_some_and(|m| verify_single_dll_hash(m, DLL_X86_FILENAME, &dst_x86))
        {
            let _ = run_regsvr32(&dst_x86, true, true);
        }
    }

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for key_path in [
        format!(r"SOFTWARE\Classes\CLSID\{SAYIT_TSF_CLSID}"),
        format!(r"SOFTWARE\WOW6432Node\Classes\CLSID\{SAYIT_TSF_CLSID}"),
        format!(r"SOFTWARE\Microsoft\CTF\TIP\{SAYIT_TSF_CLSID}"),
    ] {
        let _ = hklm.delete_subkey_all(&key_path);
    }

    let mut freshly_deferred = HashSet::new();
    if let Ok(Some(path)) = remove_or_schedule_reboot_delete(&dst_x64) {
        freshly_deferred.insert(path);
    }
    if let Ok(Some(path)) = remove_or_schedule_reboot_delete(&dst_x86) {
        freshly_deferred.insert(path);
    }
    cleanup_historical_old_files(&target_dir, &freshly_deferred);

    if target_dir.exists() && fs::remove_dir(&target_dir).is_err() {
        // 目录中仍有等待重启删除的占用 DLL：在全部子文件之后登记目录自身，重启后依次清理干净。
        let _ = schedule_reboot_delete(&target_dir);
    }
    broadcast_input_language_refresh();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_manifest_has_valid_x64_and_x86_tsf_entries() {
        let manifest = load_windows_ime_manifest().unwrap();
        let tsf = &manifest.components.tsf_shell;
        assert_eq!(tsf.status, "ready");
        assert!(tsf.version.as_deref().is_some_and(|v| !v.is_empty()));
        assert!(tsf.source_commit.as_deref().is_some_and(|c| c.len() == 40));
        assert!(tsf.files.iter().any(|f| f.arch == "x64" && f.sha256.len() == 64));
        assert!(tsf.files.iter().any(|f| f.arch == "x86" && f.sha256.len() == 64));
    }

    #[test]
    fn install_dir_resolves_via_known_folder_api() {
        let dir = install_dir().unwrap();
        assert_eq!(dir.file_name().and_then(|n| n.to_str()), Some("SayItIME"));
        assert!(dir.is_absolute());
    }

    #[test]
    fn windows_arg_quoting_handles_trailing_backslash_and_quotes() {
        assert_eq!(quote_windows_arg(r"C:\Users\example\ime"), r#""C:\Users\example\ime""#);
        assert_eq!(quote_windows_arg(r"C:\Users\example\ime\"), r#""C:\Users\example\ime\\""#);
        assert_eq!(quote_windows_arg(r#"C:\a "b"\c\"#), r#""C:\a \"b\"\c\\""#);
    }

    #[test]
    fn cli_parser_handles_register_unregister_and_normal_launch() {
        assert_eq!(parse_cli_action(["say-it.exe"]).unwrap(), None);
        assert_eq!(
            parse_cli_action(["say-it.exe", "--ime-unregister"]).unwrap(),
            Some(ImeCliAction::Unregister)
        );
        assert_eq!(
            parse_cli_action([
                "say-it.exe",
                "--ime-register",
                "--source-dir",
                r"C:\Users\example\cache"
            ])
            .unwrap(),
            Some(ImeCliAction::Register {
                source_dir: PathBuf::from(r"C:\Users\example\cache")
            })
        );
        assert!(parse_cli_action(["say-it.exe", "--ime-register"]).is_err());
        assert!(parse_cli_action(["say-it.exe", "--ime-register", "--ime-unregister"]).is_err());
    }

    #[test]
    fn verify_deployed_dll_hashes_rejects_tampered_file() {
        let manifest = load_windows_ime_manifest().unwrap();
        let dir = std::env::temp_dir().join(format!("sayit-ime-hash-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let fake_x64 = dir.join(DLL_X64_FILENAME);
        let fake_x86 = dir.join(DLL_X86_FILENAME);
        fs::write(&fake_x64, b"tampered-x64").unwrap();
        fs::write(&fake_x86, b"tampered-x86").unwrap();

        let err = verify_deployed_dll_hashes(&manifest, &fake_x64, &fake_x86).unwrap_err();
        assert!(err.contains("SHA256 校验失败"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_historical_old_files_skips_freshly_deferred_entries() {
        let dir = std::env::temp_dir().join(format!("sayit-ime-old-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let fresh = dir.join("sayit-tsf-x64.dll.old.200");
        let stale = dir.join("sayit-tsf-x64.dll.old.100");
        fs::write(&fresh, b"fresh").unwrap();
        fs::write(&stale, b"stale").unwrap();

        let mut freshly = HashSet::new();
        freshly.insert(fresh.clone());
        cleanup_historical_old_files(&dir, &freshly);

        assert!(fresh.exists());
        assert!(!stale.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_or_schedule_deletes_unlocked_file_immediately() {
        let dir = std::env::temp_dir().join(format!("sayit-ime-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("dummy.dll");
        fs::write(&file, b"test").unwrap();
        let deferred = remove_or_schedule_reboot_delete(&file).unwrap();
        assert!(deferred.is_none());
        assert!(!file.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn nsh_beta_ime_isolation_blocks_shared_clsid_dir_pipe_and_unisolated_dll() {
        let beta_data = PathBuf::from(r"C:\Users\example\AppData\Local\com.henjicc.sayit.nshbeta");
        let prod_data = PathBuf::from(r"C:\Users\example\AppData\Local\com.henjicc.sayit");
        let prod_install = PathBuf::from(r"C:\ProgramData\SayItIME");

        assert!(ensure_nsh_ime_isolated(crate::nsh_wire::PRODUCT_ID_PRODUCTION, Some(&beta_data))
            .unwrap_err()
            .contains("正式版身份"));
        assert!(ensure_nsh_ime_isolated("com.example.other", Some(&beta_data))
            .unwrap_err()
            .contains("未知"));
        assert!(ensure_nsh_ime_isolated(crate::nsh_wire::NSH_PRODUCT_ID, Some(&prod_data))
            .unwrap_err()
            .contains("正式版目录"));
        assert!(ensure_nsh_ime_isolated(crate::nsh_wire::NSH_PRODUCT_ID, Some(&prod_install))
            .unwrap_err()
            .contains("正式版目录"));
        assert!(ensure_nsh_ime_isolated(
            crate::nsh_wire::NSH_PRODUCT_ID,
            Some(Path::new("relative/ime")),
        )
        .is_err());
        assert!(ensure_nsh_ime_isolated(crate::nsh_wire::NSH_PRODUCT_ID, Some(&beta_data))
            .unwrap_err()
            .contains("sayit-tsf"));
    }
}
