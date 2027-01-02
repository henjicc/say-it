use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, sync_channel, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, GlobalFree, SetLastError, HANDLE, HWND, LPARAM, LRESULT,
    WIN32_ERROR, WPARAM,
};
use windows::Win32::Graphics::Gdi::{HBITMAP, HENHMETAFILE};
use windows::Win32::System::Com::{
    STGMEDIUM, STGMEDIUM_0, TYMED_ENHMF, TYMED_GDI, TYMED_HGLOBAL, TYMED_MFPICT,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardOwner,
    OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{
    OleDuplicateData, OleInitialize, OleUninitialize, ReleaseStgMedium, CF_BITMAP, CF_DSPBITMAP,
    CF_DSPENHMETAFILE, CF_DSPMETAFILEPICT, CF_ENHMETAFILE, CF_GDIOBJFIRST, CF_GDIOBJLAST,
    CF_METAFILEPICT, CF_OWNERDISPLAY, CF_PALETTE, CF_PRIVATEFIRST, CF_PRIVATELAST,
    CF_UNICODETEXT, CLIPBOARD_FORMAT,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_CONTROL, VK_LWIN,
    VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW,
    RegisterClassW, HMENU, HWND_MESSAGE, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_DESTROYCLIPBOARD, WM_RENDERALLFORMATS, WM_RENDERFORMAT,
    WNDCLASSW,
};

/// 本应用自行注入的按键标记（关闭已开启的锁定键、长按模式短按补发、屏蔽修饰键抬起、模拟粘贴/键入）。
/// 钩子识别到此标记后始终放行且绝不触发热键，避免自我回环，同时放开 Logi Options+ 等外设软件映射。
/// Windows 低级鼠标钩子只保留 dwExtraInfo 的低 32 位，键盘和鼠标注入共用同一标记。
pub(crate) const INTERNAL_EXTRA_INFO: usize = 0x5341_5954;

const CLIPBOARD_OPEN_ATTEMPTS: usize = 10;
const CLIPBOARD_OPEN_RETRY_DELAY: Duration = Duration::from_millis(5);

struct OleGuard;
impl Drop for OleGuard {
    fn drop(&mut self) {
        unsafe { OleUninitialize() }
    }
}

struct ClipboardGuard;

impl ClipboardGuard {
    /// `owner` 为空时清空后的剪贴板没有所有者；粘贴时传入粘贴窗口，读取请求才会发给它。
    fn open(owner: HWND) -> Result<Self, String> {
        let mut last_error = None;
        for _ in 0..CLIPBOARD_OPEN_ATTEMPTS {
            match unsafe { OpenClipboard(owner) } {
                Ok(()) => return Ok(Self),
                Err(error) => {
                    last_error = Some(error);
                    // 占着剪贴板的程序可能正等粘贴窗口交出数据，等待时要照常处理消息。
                    pump_messages_until(Instant::now() + CLIPBOARD_OPEN_RETRY_DELAY, || false);
                }
            }
        }
        Err(format!(
            "打开 Windows 剪贴板失败：{}",
            last_error
                .map(|error| error.to_string())
                .unwrap_or_else(|| "未知错误".into())
        ))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClipboardMedium {
    Global,
    Gdi,
    MetafilePicture,
    EnhancedMetafile,
}

impl ClipboardMedium {
    fn for_format(format: u32) -> Self {
        let format = format as u16;
        if format == CF_METAFILEPICT.0 || format == CF_DSPMETAFILEPICT.0 {
            Self::MetafilePicture
        } else if format == CF_ENHMETAFILE.0 || format == CF_DSPENHMETAFILE.0 {
            Self::EnhancedMetafile
        } else if format == CF_BITMAP.0
            || format == CF_PALETTE.0
            || format == CF_DSPBITMAP.0
            || (CF_GDIOBJFIRST.0..=CF_GDIOBJLAST.0).contains(&format)
        {
            Self::Gdi
        } else {
            Self::Global
        }
    }
}

struct OwnedClipboardFormat {
    format: u32,
    handle: HANDLE,
    medium: ClipboardMedium,
}

impl OwnedClipboardFormat {
    fn duplicate(format: u32, source: HANDLE) -> Result<Self, String> {
        let handle =
            unsafe { OleDuplicateData(source, CLIPBOARD_FORMAT(format as u16), GMEM_MOVEABLE) };
        if handle.is_invalid() {
            return Err(format!("复制 Windows 剪贴板格式 {format} 失败"));
        }
        Ok(Self {
            format,
            handle,
            medium: ClipboardMedium::for_format(format),
        })
    }

    fn transfer_to_clipboard(&mut self) -> Result<(), String> {
        unsafe { SetClipboardData(self.format, self.handle) }
            .map_err(|error| format!("恢复 Windows 剪贴板格式 {} 失败：{error}", self.format))?;
        self.handle = HANDLE::default();
        Ok(())
    }
}

impl Drop for OwnedClipboardFormat {
    fn drop(&mut self) {
        if self.handle.is_invalid() {
            return;
        }
        let mut medium = STGMEDIUM::default();
        medium.tymed = match self.medium {
            ClipboardMedium::Global => {
                medium.u = STGMEDIUM_0 {
                    hGlobal: windows::Win32::Foundation::HGLOBAL(self.handle.0),
                };
                TYMED_HGLOBAL.0 as u32
            }
            ClipboardMedium::Gdi => {
                medium.u = STGMEDIUM_0 {
                    hBitmap: HBITMAP(self.handle.0),
                };
                TYMED_GDI.0 as u32
            }
            ClipboardMedium::MetafilePicture => {
                medium.u = STGMEDIUM_0 {
                    hMetaFilePict: self.handle.0,
                };
                TYMED_MFPICT.0 as u32
            }
            ClipboardMedium::EnhancedMetafile => {
                medium.u = STGMEDIUM_0 {
                    hEnhMetaFile: HENHMETAFILE(self.handle.0),
                };
                TYMED_ENHMF.0 as u32
            }
        };
        unsafe { ReleaseStgMedium(&mut medium) };
        self.handle = HANDLE::default();
    }
}

struct ClipboardSnapshot {
    formats: Vec<OwnedClipboardFormat>,
}

/// 备份剪贴板时，单个格式失败只跳过它。
///
/// 剪贴板里经常有拿不到或复制不了的格式（延迟渲染的格式、源进程已退出的 GDI
/// 对象等）。以前这里一律 `?`，一个格式失败就放弃整份备份，而 `paste_text` 在备份失败时
/// 直接返回错误——听写结果因此完全无法注入。备份里少一种格式，总好过整条注入路径不可用。
/// context-probe 的 C++ 移植版一直就是跳过式的（`if (!source) continue;`）。
fn duplicate_available<T>(
    formats: &[u32],
    mut duplicate: impl FnMut(u32) -> Result<T, String>,
) -> Vec<T> {
    formats
        .iter()
        .filter_map(|format| duplicate(*format).ok())
        .collect()
}

/// 还原时同样不中途放弃：尽量把每一种格式都放回去，再报第一条失败原因。
/// 半途 `?` 返回会把剩下的格式丢掉，用户的剪贴板反而缺得更多。
fn transfer_all<T>(
    items: &mut [T],
    mut transfer: impl FnMut(&mut T) -> Result<(), String>,
) -> Result<(), String> {
    let mut first_error = None;
    for item in items {
        if let Err(error) = transfer(item) {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

impl ClipboardSnapshot {
    fn capture(_clipboard: &ClipboardGuard) -> Result<Self, String> {
        let mut available = Vec::new();
        let mut format = 0;
        loop {
            unsafe { SetLastError(WIN32_ERROR(0)) };
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                if unsafe { GetLastError() }.is_err() {
                    return Err("无法枚举 Windows 剪贴板格式".into());
                }
                break;
            }
            available.push(format);
        }
        let excluded = non_restorable_registered_formats();
        let capturable = exclude_formats(&available, &excluded);
        let formats = duplicate_available(&capturable, |format| {
            let source = unsafe { GetClipboardData(format) }
                .map_err(|error| format!("读取 Windows 剪贴板格式 {format} 失败：{error}"))?;
            OwnedClipboardFormat::duplicate(format, source)
        });
        if !capturable.is_empty() && formats.is_empty() {
            return Err("无法备份当前剪贴板，请使用逐字输入".into());
        }
        Ok(Self { formats })
    }

    fn restore(mut self, _clipboard: &ClipboardGuard) -> Result<(), String> {
        unsafe { EmptyClipboard() }
            .map_err(|error| format!("清空临时 Windows 剪贴板失败：{error}"))?;
        // 临时内容已清空。即便只还原了部分格式，也不能再交出听写文字覆盖它们。
        OFFERED.set(None);
        let mut restored_any = false;
        let transfer_result = transfer_all(&mut self.formats, |format| {
            format.transfer_to_clipboard().inspect(|()| restored_any = true)
        });
        // 还原的是用户先前已在剪贴板中的旧内容，并非新复制动作；附上标准瞬态标记，
        // 避免 Windows 剪贴板历史和剪贴板管理器将其当作新复制重复入库或弹出提示。
        if restored_any {
            if let Err(error) = write_transient_markers() {
                crate::application::diagnostics::event(
                    "warn",
                    "clipboard.restoreMarkerFailed",
                    serde_json::json!({ "error": error }),
                );
            }
        }
        transfer_result
    }
}

/// 粘贴与选区剪贴板事务共享这把锁；从备份到还原全程持有，其他要读写剪贴板的地方先等待或持锁，
/// 防止读到瞬态内容或被迟到还原覆盖。
static CLIPBOARD_RESTORE: std::sync::Mutex<()> = std::sync::Mutex::new(());
static CLIPBOARD_OP_EPOCH: AtomicU64 = AtomicU64::new(0);

pub(crate) fn wait_clipboard_restored() {
    drop(CLIPBOARD_RESTORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
}

#[allow(dead_code)]
pub(crate) fn clipboard_op_epoch() -> u64 {
    CLIPBOARD_OP_EPOCH.load(Ordering::Acquire)
}

// 供 native crate 通过 #[path] 复用剪贴板全格式备份/恢复；待 src-tauri 移除或统一 crate 后删除 allow。
#[allow(dead_code)]
pub(crate) struct ClipboardBackup(ClipboardSnapshot);

// Windows 剪贴板内存/GDI 句柄属于进程级对象；ClipboardBackup 独占所有权且仅在单线程内读写或释放。
unsafe impl Send for ClipboardBackup {}

/// 持有 `CLIPBOARD_RESTORE` 互斥锁的剪贴板事务：内部方法直接操作剪贴板，绝不重入加锁，避免死锁。
#[allow(dead_code)]
pub(crate) struct ClipboardTransaction {
    _guard: MutexGuard<'static, ()>,
    epoch: u64,
}

#[allow(dead_code)]
impl ClipboardTransaction {
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    pub(crate) fn capture_snapshot(&self) -> Result<ClipboardBackup, String> {
        let clipboard = ClipboardGuard::open(HWND::default())?;
        ClipboardSnapshot::capture(&clipboard).map(ClipboardBackup)
    }

    pub(crate) fn restore_snapshot(&self, backup: ClipboardBackup) -> Result<(), String> {
        let clipboard = ClipboardGuard::open(HWND::default())?;
        backup.0.restore(&clipboard)
    }
}

#[allow(dead_code)]
pub(crate) fn begin_clipboard_transaction() -> ClipboardTransaction {
    let guard = CLIPBOARD_RESTORE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let epoch = CLIPBOARD_OP_EPOCH.fetch_add(1, Ordering::AcqRel) + 1;
    ClipboardTransaction {
        _guard: guard,
        epoch,
    }
}

/// 善后线程在重新获取互斥锁后，仅当本程序期间未发起其他剪贴板操作且 `verify()` 确认可安全恢复时才写回原剪贴板。
#[allow(dead_code)]
pub(crate) fn try_restore_clipboard_if_epoch(
    expected_epoch: u64,
    backup: ClipboardBackup,
    verify: impl FnOnce() -> bool,
) -> Result<bool, String> {
    let _guard = CLIPBOARD_RESTORE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if CLIPBOARD_OP_EPOCH.load(Ordering::Acquire) != expected_epoch || !verify() {
        return Ok(false);
    }
    let clipboard = ClipboardGuard::open(HWND::default())?;
    backup.0.restore(&clipboard)?;
    Ok(true)
}

/// 目标软件读到文字之前不能还原，否则它读到的是用户原来的内容，听写结果丢失。目标软件繁忙或
/// 刚启动时，读取可能远晚于按键，没有可靠的固定等待时长。所以文字用延迟渲染交出：剪贴板上先只
/// 登记格式，谁来读，系统才向粘贴窗口要数据（`WM_RENDERFORMAT`），借此知道目标软件读过了。
/// 一直没人读时最多等这么久再还原。
const PASTE_READ_TIMEOUT: Duration = Duration::from_millis(1500);
/// 读取请求到达后再等一会儿，让目标软件读完并关闭剪贴板，还原时才打得开。
const PASTE_SETTLE: Duration = Duration::from_millis(100);
/// 写好剪贴板后稍等再按粘贴键，部分软件在剪贴板刚变化时还在处理通知。
const PASTE_KEY_DELAY: Duration = Duration::from_millis(60);
/// 模拟 Ctrl+V 前若 Alt/Shift/Win 仍按着（如刚切回窗口），最多短暂等待其松开，避免误发组合键。
const MODIFIER_WAIT_TIMEOUT: Duration = Duration::from_millis(200);
const MODIFIER_WAIT_POLL: Duration = Duration::from_millis(10);

/// 这次粘贴交出的文字。区分按键前被剪贴板监视程序预渲染、按键后目标软件读取，以及全程无人读取。
struct OfferedText {
    utf16: Vec<u16>,
    keys_sent: bool,
    rendered_before_keys: bool,
    rendered_after_keys: bool,
    ownership_lost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PasteRenderOutcome {
    ReadAfterKeys,
    PreRenderedBeforeKeys,
    NeverRendered,
}

fn paste_render_outcome(
    rendered_before_keys: bool,
    rendered_after_keys: bool,
) -> PasteRenderOutcome {
    if rendered_after_keys {
        PasteRenderOutcome::ReadAfterKeys
    } else if rendered_before_keys {
        PasteRenderOutcome::PreRenderedBeforeKeys
    } else {
        PasteRenderOutcome::NeverRendered
    }
}

thread_local! {
    static OFFERED: RefCell<Option<OfferedText>> = const { RefCell::new(None) };
}

/// 告诉剪贴板历史与剪贴板管理器不要记录这段临时或还原内容（Windows 剪贴板历史、云剪贴板与
/// 遵守 `ExcludeClipboardContentFromMonitorProcessing` 约定的第三方工具）。
const TRANSIENT_MARKERS: [(windows::core::PCWSTR, &[u8]); 3] = [
    (w!("ExcludeClipboardContentFromMonitorProcessing"), &[0, 0, 0, 0]),
    (w!("CanIncludeInClipboardHistory"), &[0, 0, 0, 0]),
    (w!("CanUploadToCloudClipboard"), &[0, 0, 0, 0]),
];

/// 绑定到源进程 OLE 窗口句柄或 COM 代理的内部格式，不得跨所有者复制回填。
const OLE_INTERNAL_FORMATS: [windows::core::PCWSTR; 2] = [
    w!("DataObject"),
    w!("Ole Private Data"),
];

fn non_restorable_registered_formats() -> [u32; 5] {
    [
        unsafe { RegisterClipboardFormatW(TRANSIENT_MARKERS[0].0) },
        unsafe { RegisterClipboardFormatW(TRANSIENT_MARKERS[1].0) },
        unsafe { RegisterClipboardFormatW(TRANSIENT_MARKERS[2].0) },
        unsafe { RegisterClipboardFormatW(OLE_INTERNAL_FORMATS[0]) },
        unsafe { RegisterClipboardFormatW(OLE_INTERNAL_FORMATS[1]) },
    ]
}

fn is_owner_bound_format(format: u32) -> bool {
    let fmt = format as u16;
    fmt == CF_OWNERDISPLAY.0 || (CF_PRIVATEFIRST.0..=CF_PRIVATELAST.0).contains(&fmt)
}

fn exclude_formats(formats: &[u32], excluded: &[u32]) -> Vec<u32> {
    formats
        .iter()
        .copied()
        .filter(|format| {
            *format != 0 && !is_owner_bound_format(*format) && !excluded.contains(format)
        })
        .collect()
}

fn write_transient_markers() -> Result<(), String> {
    let mut first_error = None;
    for (name, data) in TRANSIENT_MARKERS {
        let format = unsafe { RegisterClipboardFormatW(name) };
        let result = if format == 0 {
            Err(format!("注册 Windows 剪贴板瞬态格式失败：{}", windows::core::Error::from_win32()))
        } else {
            set_clipboard_bytes(format, data)
        };
        if let Err(error) = result {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

unsafe extern "system" fn paste_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_RENDERFORMAT && wparam.0 == CF_UNICODETEXT.0 as usize {
        render_offered_text();
        return LRESULT(0);
    }
    if message == WM_RENDERALLFORMATS {
        // 粘贴窗口销毁时文字还没交出：放上剪贴板，免得留下读不出的格式。
        hand_over_offered_text(hwnd);
        return LRESULT(0);
    }
    if message == WM_DESTROYCLIPBOARD {
        OFFERED.with_borrow_mut(|offered| {
            if let Some(offered) = offered {
                offered.ownership_lost = true;
            }
        });
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn render_offered_text() {
    let utf16 = OFFERED.with_borrow(|offered| offered.as_ref().map(|item| item.utf16.clone()));
    let Some(utf16) = utf16 else { return };
    let bytes: Vec<u8> = utf16.iter().flat_map(|unit| unit.to_ne_bytes()).collect();
    // 处理 WM_RENDERFORMAT 时剪贴板已由读取方打开，直接放入数据。
    if let Err(error) = set_clipboard_bytes(CF_UNICODETEXT.0.into(), &bytes) {
        crate::application::diagnostics::event(
            "warn",
            "clipboard.renderFailed",
            serde_json::json!({ "error": error }),
        );
        return;
    }
    OFFERED.with_borrow_mut(|offered| {
        if let Some(offered) = offered {
            if offered.keys_sent {
                offered.rendered_after_keys = true;
            } else {
                offered.rendered_before_keys = true;
            }
        }
    });
}

/// 把还没交出的文字真正放上剪贴板。粘贴线程不处理消息时，剪贴板上不能留着要等它交出数据的格式，
/// 否则其他程序一读剪贴板就卡住，读到的还是空的。
fn hand_over_offered_text(window: HWND) {
    let Ok(_clipboard) = ClipboardGuard::open(window) else {
        crate::application::diagnostics::event(
            "warn",
            "clipboard.handOverFailed",
            serde_json::json!({ "reason": "openClipboardFailed" }),
        );
        return;
    };
    if unsafe { GetClipboardOwner() }.ok() == Some(window) {
        render_offered_text();
    }
}

/// 粘贴全程无人读取且本窗口仍是所有者时，把文字实体化保留在当前剪贴板供用户直接 Ctrl+V，
/// 同时保留瞬态排除标记避免被 Windows 剪贴板历史（Win+V）和第三方剪贴板管理器收录；
/// 若已被其他程序接管则直接返回 `Ok(false)`。
fn materialize_unread_text(window: HWND) -> Result<bool, String> {
    if unsafe { GetClipboardOwner() }.ok() != Some(window) {
        return Ok(false);
    }
    let Some(utf16) = OFFERED.with_borrow(|offered| offered.as_ref().map(|item| item.utf16.clone()))
    else {
        return Ok(false);
    };
    // 用空所有者打开并清空剪贴板，实体化文字后立即释放 SayItClipboardPaste 的剪贴板所有权。
    let _clipboard = ClipboardGuard::open(HWND::default())?;
    if unsafe { GetClipboardOwner() }.ok() != Some(window) {
        return Ok(false);
    }
    unsafe {
        EmptyClipboard().map_err(|error| format!("清空临时 Windows 剪贴板失败：{error}"))?;
    }
    let bytes: Vec<u8> = utf16.iter().flat_map(|unit| unit.to_ne_bytes()).collect();
    set_clipboard_bytes(CF_UNICODETEXT.0.into(), &bytes)?;
    if let Err(error) = write_transient_markers() {
        crate::application::diagnostics::event(
            "warn",
            "clipboard.materializeMarkerFailed",
            serde_json::json!({ "error": error }),
        );
    }
    Ok(true)
}

fn offered_text_read() -> bool {
    OFFERED.with_borrow(|offered| {
        offered
            .as_ref()
            .is_some_and(|offered| offered.rendered_after_keys)
    })
}

fn offered_ownership_lost() -> bool {
    OFFERED.with_borrow(|offered| {
        offered
            .as_ref()
            .is_some_and(|offered| offered.ownership_lost)
    })
}

fn offered_render_outcome() -> PasteRenderOutcome {
    OFFERED.with_borrow(|offered| match offered.as_ref() {
        Some(offered) => {
            paste_render_outcome(offered.rendered_before_keys, offered.rendered_after_keys)
        }
        None => PasteRenderOutcome::NeverRendered,
    })
}

fn set_clipboard_bytes(format: u32, bytes: &[u8]) -> Result<(), String> {
    unsafe {
        let global = GlobalAlloc(GMEM_MOVEABLE, bytes.len())
            .map_err(|error| format!("分配剪贴板内存失败：{error}"))?;
        let target = GlobalLock(global).cast::<u8>();
        if target.is_null() {
            let _ = GlobalFree(global);
            return Err("锁定剪贴板内存失败".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
        // 解锁到计数为零时也返回「失败」，错误码为成功，不必处理。
        let _ = GlobalUnlock(global);
        if let Err(error) = SetClipboardData(format, HANDLE(global.0)) {
            let _ = GlobalFree(global);
            return Err(format!("写入 Windows 剪贴板格式 {format} 失败：{error}"));
        }
    }
    Ok(())
}

/// 只接收剪贴板消息的隐藏窗口，属于粘贴线程。
fn create_paste_window() -> Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|error| format!("创建粘贴窗口失败：{error}"))?;
        let class = w!("SayItClipboardPaste");
        let window_class = WNDCLASSW {
            lpfnWndProc: Some(paste_window_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassW(&window_class) == 0 {
            let err = windows::core::Error::from_win32();
            if err.code() != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
                return Err(format!("创建粘贴窗口失败：{err}"));
            }
        }
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            HMENU::default(),
            instance,
            None,
        )
        .map_err(|error| format!("创建粘贴窗口失败：{error}"))
    }
}

/// 立即分发当前线程已到达的所有待处理消息（含跨进程同步 SendMessage）。
fn pump_pending_messages() {
    let mut message = MSG::default();
    while unsafe { PeekMessageW(&mut message, HWND::default(), 0, 0, PM_REMOVE) }.as_bool() {
        unsafe { DispatchMessageW(&message) };
    }
}

/// 处理本线程的消息（包括其他进程同步发来的读取请求），直到 `done` 成立或到期。
fn pump_messages_until(deadline: Instant, done: impl Fn() -> bool) {
    loop {
        pump_pending_messages();
        let now = Instant::now();
        if done() || now >= deadline {
            return;
        }
        let wait = (deadline - now).as_millis().try_into().unwrap_or(u32::MAX);
        unsafe { MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    }
}

type Check = Result<(), String>;

enum PasteStep {
    Verify(Sender<Check>),
    Done(Check),
}

struct PasteJob {
    text: String,
    checked: bool,
    reply: Sender<PasteStep>,
}

impl PasteJob {
    // UIA 选区不能跨 COM 套间传递。由持有它的调用线程复核，等待时继续处理延迟渲染消息。
    fn verify(&self) -> Check {
        if !self.checked {
            return Ok(());
        }
        let (tx, rx) = channel();
        self.reply.send(PasteStep::Verify(tx)).map_err(|_| "粘贴已取消")?;
        loop {
            match rx.recv_timeout(Duration::from_millis(4)) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Disconnected) => return Err("粘贴已取消".into()),
                Err(RecvTimeoutError::Timeout) => pump_messages_until(Instant::now(), || false),
            }
        }
    }
}

pub(crate) fn paste_text(text: &str) -> Check {
    paste_text_checked(text, None)
}

pub(crate) fn write_clipboard_text(text: &str) -> Check {
    if text.contains('\0') {
        return Err("待写入剪贴板的文本包含空字符".into());
    }
    let _guard = CLIPBOARD_RESTORE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    CLIPBOARD_OP_EPOCH.fetch_add(1, Ordering::AcqRel);
    let _clipboard = ClipboardGuard::open(HWND::default())?;
    unsafe {
        EmptyClipboard().map_err(|error| format!("清空 Windows 剪贴板失败：{error}"))?;
    }
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = utf16.iter().flat_map(|unit| unit.to_ne_bytes()).collect();
    set_clipboard_bytes(CF_UNICODETEXT.0.into(), &bytes)
}

struct WakeEvent(HANDLE);

unsafe impl Send for WakeEvent {}
unsafe impl Sync for WakeEvent {}

impl WakeEvent {
    fn new() -> Result<Self, String> {
        let handle = unsafe { CreateEventW(None, false, false, None) }
            .map_err(|error| format!("创建粘贴唤醒事件失败：{error}"))?;
        Ok(Self(handle))
    }

    fn signal(&self) -> Result<(), String> {
        unsafe { SetEvent(self.0) }.map_err(|error| format!("唤醒粘贴线程失败：{error}"))
    }
}

impl Drop for WakeEvent {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
            self.0 = HANDLE::default();
        }
    }
}

struct PasteQueue {
    alive: bool,
    jobs: VecDeque<PasteJob>,
}

struct WorkerExitGuard {
    queue: Arc<Mutex<PasteQueue>>,
}

impl Drop for WorkerExitGuard {
    fn drop(&mut self) {
        let mut q = self
            .queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        q.alive = false;
        q.jobs.clear();
    }
}

#[derive(Clone)]
struct PasteWorkerHandle {
    queue: Arc<Mutex<PasteQueue>>,
    wake: Arc<WakeEvent>,
    #[cfg(test)]
    window: usize,
}

impl PasteWorkerHandle {
    fn is_alive(&self) -> bool {
        self.queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .alive
    }
}

fn start_paste_worker() -> Result<PasteWorkerHandle, String> {
    let queue = Arc::new(Mutex::new(PasteQueue {
        alive: true,
        jobs: VecDeque::new(),
    }));
    let wake = Arc::new(WakeEvent::new()?);
    let (ready_tx, ready_rx) = sync_channel(1);
    let worker_queue = Arc::clone(&queue);
    let worker_wake = Arc::clone(&wake);
    std::thread::Builder::new()
        .name("clipboard-paste".into())
        .spawn(move || run_paste_worker(worker_queue, worker_wake, ready_tx))
        .map_err(|error| format!("创建粘贴线程失败：{error}"))?;
    let window = ready_rx
        .recv()
        .map_err(|_| "粘贴线程初始化中断".to_string())??;
    #[cfg(not(test))]
    let _ = window;
    Ok(PasteWorkerHandle {
        queue,
        wake,
        #[cfg(test)]
        window,
    })
}

fn get_or_start_paste_worker() -> Result<PasteWorkerHandle, String> {
    static WORKER: Mutex<Option<PasteWorkerHandle>> = Mutex::new(None);
    let mut guard = WORKER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(worker) = guard.as_ref().filter(|worker| worker.is_alive()) {
        return Ok(worker.clone());
    }
    let worker = start_paste_worker()?;
    *guard = Some(worker.clone());
    Ok(worker)
}

/// 传入校验时，调用方持有任务和目标，直到还原剪贴板。未读时调用方自己保留结果。
pub(crate) fn paste_text_checked(text: &str, verify: Option<&dyn Fn() -> Check>) -> Check {
    if text.contains('\0') {
        return Err("待粘贴文本包含空字符".into());
    }
    let worker = get_or_start_paste_worker()?;
    let (reply, steps) = channel();
    {
        let mut q = worker
            .queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !q.alive {
            return Err("粘贴线程已退出".into());
        }
        q.jobs.push_back(PasteJob {
            text: text.to_string(),
            checked: verify.is_some(),
            reply,
        });
    }
    worker.wake.signal()?;
    loop {
        match steps.recv().map_err(|_| "粘贴线程已退出")? {
            PasteStep::Verify(reply) => {
                reply.send(verify.ok_or("缺少粘贴校验")?()).map_err(|_| "粘贴线程已退出")?;
            }
            PasteStep::Done(result) => return result,
        }
    }
}

fn run_paste_worker(
    queue: Arc<Mutex<PasteQueue>>,
    wake: Arc<WakeEvent>,
    ready: SyncSender<Result<usize, String>>,
) {
    let _exit_guard = WorkerExitGuard {
        queue: Arc::clone(&queue),
    };
    let window = match create_paste_window() {
        Ok(window) => {
            let _ = ready.send(Ok(window.0 as usize));
            window
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let handles = [wake.0];
    loop {
        pump_pending_messages();
        let job = queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .jobs
            .pop_front();
        if let Some(job) = job {
            process_paste_job(window, job);
            continue;
        }
        // 闲置等待新任务时必须同步泵消息，确保跨进程同步发往 SayItClipboardPaste 的
        // WM_DESTROYCLIPBOARD / WM_RENDERFORMAT / 系统广播消息能即时返回，不造成其他软件 Ctrl+C 未响应。
        unsafe {
            MsgWaitForMultipleObjectsEx(Some(&handles), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}

fn process_paste_job(window: HWND, job: PasteJob) {
    let _restoring = CLIPBOARD_RESTORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    CLIPBOARD_OP_EPOCH.fetch_add(1, Ordering::AcqRel);
    // 每次粘贴各自初始化、还原后释放 OLE，不常驻单线程套间。
    let ole = unsafe { OleInitialize(None) }
        .map(|()| OleGuard)
        .map_err(|error| format!("初始化 Windows OLE 剪贴板失败：{error}"));
    let pasted = match &ole {
        Ok(_) => paste_once(window, &job).map(|backup| (window, backup)),
        Err(error) => Err(error.clone()),
    };
    let result = pasted.and_then(|(window, backup)| {
        if !job.checked {
            let _ = job.reply.send(PasteStep::Done(Ok(())));
        }
        finish_paste(window, backup, job.checked)
    });
    OFFERED.set(None);
    if job.checked || result.is_err() {
        let _ = job.reply.send(PasteStep::Done(result));
    }
}

fn finish_paste(window: HWND, backup: ClipboardSnapshot, checked: bool) -> Check {
    pump_messages_until(Instant::now() + PASTE_READ_TIMEOUT, || {
        offered_text_read() || offered_ownership_lost()
    });
    let outcome = offered_render_outcome();
    match outcome {
        PasteRenderOutcome::ReadAfterKeys => {
            if !offered_ownership_lost() {
                pump_messages_until(Instant::now() + PASTE_SETTLE, offered_ownership_lost);
            }
        }
        PasteRenderOutcome::PreRenderedBeforeKeys => {
            if !offered_ownership_lost() {
                crate::application::diagnostics::event(
                    "info",
                    "clipboard.pasteReadTimeout",
                    serde_json::json!({ "renderedBeforeKeys": true }),
                );
            }
        }
        PasteRenderOutcome::NeverRendered if !checked => {
            // 全程没有任何进程读取过文字，说明粘贴确定未生效：若本窗口仍是剪贴板所有者，
            // 把文字作为普通剪贴板内容实体化留存，不再用旧剪贴板覆盖。
            match materialize_unread_text(window) {
                Ok(true) => {
                    crate::application::diagnostics::event(
                        "warn",
                        "clipboard.pasteUnread",
                        serde_json::json!({ "renderedBeforeKeys": false }),
                    );
                }
                Ok(false) => {}
                Err(error) => {
                    crate::application::diagnostics::event(
                        "warn",
                        "clipboard.handOverFailed",
                        serde_json::json!({ "error": error }),
                    );
                }
            }
            return Ok(());
        }
        PasteRenderOutcome::NeverRendered => {}
    }
    if let Err(error) = restore_if_owned(backup, window) {
        hand_over_offered_text(window);
        crate::application::diagnostics::event(
            "warn",
            "clipboard.restoreFailed",
            serde_json::json!({ "error": error }),
        );
        if checked {
            return Err(error);
        }
    }
    if matches!(outcome, PasteRenderOutcome::NeverRendered) {
        return Err("目标软件未读取粘贴内容".into());
    }
    Ok(())
}

/// 写入文本并按下粘贴键。成功时返回还原所需的备份，由调用方等目标软件读完后还原；
/// 写入或按键失败时当场还原并返回错误。
fn paste_once(window: HWND, job: &PasteJob) -> Result<ClipboardSnapshot, String> {
    job.verify()?;
    // 同一次打开中完成备份与交付，其他应用无法在两者之间写入新内容。
    let clipboard = ClipboardGuard::open(window)?;
    let backup = ClipboardSnapshot::capture(&clipboard)?;
    let offered = offer_text(&clipboard, &job.text);
    drop(clipboard);
    let pasted = offered.and_then(|()| {
        // 等待期间照常处理消息：剪贴板监视程序这时来读，不能让它卡住。
        pump_messages_until(Instant::now() + PASTE_KEY_DELAY, || false);
        wait_interfering_modifiers_released()?;
        job.verify()?;
        if unsafe { GetClipboardOwner() }.ok() != Some(window) {
            return Err("剪贴板已改变，取消粘贴".into());
        }
        OFFERED.with_borrow_mut(|offered| {
            if let Some(offered) = offered {
                offered.keys_sent = true;
            }
        });
        press_paste_keys()
    });
    match pasted {
        Ok(()) => Ok(backup),
        Err(error) => Err(match restore_if_owned(backup, window) {
            Ok(()) => error,
            Err(restore) => {
                hand_over_offered_text(window);
                format!("{error}；{restore}")
            }
        }),
    }
}

fn interfering_modifier_down() -> bool {
    const INTERFERING: [VIRTUAL_KEY; 4] = [VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN];
    INTERFERING
        .iter()
        .any(|vk| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0)
}

fn wait_interfering_modifiers_released() -> Result<(), String> {
    if !interfering_modifier_down() {
        return Ok(());
    }
    let deadline = Instant::now() + MODIFIER_WAIT_TIMEOUT;
    while interfering_modifier_down() {
        let now = Instant::now();
        if now >= deadline {
            return Err("当前仍有 Alt/Shift/Win 键未松开，已取消模拟粘贴".into());
        }
        let step_end = (now + MODIFIER_WAIT_POLL).min(deadline);
        pump_messages_until(step_end, || false);
    }
    Ok(())
}

fn key_input(vk: VIRTUAL_KEY, scan: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: INTERNAL_EXTRA_INFO,
            },
        },
    }
}

/// 构造显式虚拟键 Ctrl+V 序列（不设 `KEYEVENTF_SCANCODE`，避免键盘布局/IME 导致扫描码失效或退化为 Unicode 字符输入）。
fn build_paste_inputs(ctrl_scan: u16, v_scan: u16) -> [INPUT; 4] {
    [
        key_input(VK_CONTROL, ctrl_scan, false),
        key_input(VK_V, v_scan, false),
        key_input(VK_V, v_scan, true),
        key_input(VK_CONTROL, ctrl_scan, true),
    ]
}

fn press_paste_keys() -> Result<(), String> {
    let ctrl_scan = unsafe { MapVirtualKeyW(u32::from(VK_CONTROL.0), MAPVK_VK_TO_VSC) } as u16;
    let v_scan = unsafe { MapVirtualKeyW(u32::from(VK_V.0), MAPVK_VK_TO_VSC) } as u16;
    let inputs = build_paste_inputs(ctrl_scan, v_scan);
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err("模拟粘贴按键被系统拦截（目标窗口可能处于更高权限）".into());
    }
    Ok(())
}

/// 剪贴板上只登记文字格式，数据等读取时再交出；临时标记直接写入。
fn offer_text(_clipboard: &ClipboardGuard, text: &str) -> Result<(), String> {
    let utf16 = text.encode_utf16().chain(std::iter::once(0)).collect();
    // 先清空旧 OFFERED 再调 EmptyClipboard：若上次异常后 SayItClipboardPaste 仍为剪贴板所有者，
    // EmptyClipboard 会同线程同步触发 WM_DESTROYCLIPBOARD，先置 None 可防止误伤本次新任务的 ownership_lost。
    OFFERED.set(None);
    unsafe {
        EmptyClipboard().map_err(|error| format!("清空 Windows 剪贴板失败：{error}"))?;
        OFFERED.set(Some(OfferedText {
            utf16,
            keys_sent: false,
            rendered_before_keys: false,
            rendered_after_keys: false,
            ownership_lost: false,
        }));
        // 延迟渲染成功时返回空句柄，windows 库会把它当作失败，所以按错误码判断。
        SetLastError(WIN32_ERROR(0));
        if let Err(error) = SetClipboardData(CF_UNICODETEXT.0.into(), HANDLE::default()) {
            if error.code().is_err() {
                OFFERED.set(None);
                return Err(format!("写入 Windows 剪贴板失败：{error}"));
            }
        }
        if let Err(error) = write_transient_markers() {
            OFFERED.set(None);
            return Err(error);
        }
    }
    Ok(())
}

/// 粘贴窗口不再是剪贴板所有者，说明之后有程序写过剪贴板，不还原，以免覆盖用户新复制的内容。
fn restore_if_owned(backup: ClipboardSnapshot, window: HWND) -> Result<(), String> {
    if unsafe { GetClipboardOwner() }.ok() != Some(window) {
        return Ok(());
    }
    // 还原的全部是实体副本（无延迟渲染），用空所有者打开再清空，顺便让 SayItClipboardPaste 退出剪贴板所有权。
    let clipboard = ClipboardGuard::open(HWND::default())?;
    if unsafe { GetClipboardOwner() }.ok() != Some(window) {
        return Ok(());
    }
    backup.restore(&clipboard)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 单个格式复制不了时，备份不得整份放弃。
    ///
    /// 以前 `capture()` 对 GetClipboardData 与 duplicate 都用 `?`，而 `paste_text` 一开头就是
    /// `ClipboardSnapshot::capture()?`：剪贴板里只要有一种拿不到的格式（延迟渲染、源进程
    /// 已退出的 GDI 对象等），听写结果就完全无法注入。
    #[test]
    fn a_single_unreadable_format_does_not_abandon_the_whole_backup() {
        let kept = duplicate_available(&[1, 13, 49161, 2], |format| {
            if format == 49161 {
                return Err("延迟渲染的格式拿不到".to_string());
            }
            Ok(format)
        });
        assert_eq!(kept, vec![1, 13, 2]);
    }

    /// 还原也不得中途放弃：半途返回会把剩下的格式丢掉，用户剪贴板缺得更多。
    #[test]
    fn restore_puts_back_every_format_it_can_and_still_reports_the_failure() {
        let mut formats = vec![1u32, 13, 2];
        let mut restored = Vec::new();
        let result = transfer_all(&mut formats, |format| {
            if *format == 13 {
                return Err("还原格式 13 失败".to_string());
            }
            restored.push(*format);
            Ok(())
        });
        assert_eq!(restored, vec![1, 2]);
        assert!(result.is_err(), "失败仍然要报出来");
    }

    #[test]
    fn paste_verification_refusal_reaches_worker_without_dispatching_keys() {
        let (reply, steps) = channel();
        let job = PasteJob { text: "测试".into(), checked: true, reply };
        let task = std::thread::spawn(move || job.verify());
        let PasteStep::Verify(response) = steps.recv().unwrap() else { panic!() };
        response.send(Err("选区已改变".into())).unwrap();
        assert_eq!(task.join().unwrap(), Err("选区已改变".into()));
    }

    #[test]
    fn clipboard_formats_use_matching_storage_medium() {
        assert_eq!(
            ClipboardMedium::for_format(CF_METAFILEPICT.0.into()),
            ClipboardMedium::MetafilePicture
        );
        assert_eq!(
            ClipboardMedium::for_format(CF_ENHMETAFILE.0.into()),
            ClipboardMedium::EnhancedMetafile
        );
        assert_eq!(
            ClipboardMedium::for_format(CF_BITMAP.0.into()),
            ClipboardMedium::Gdi
        );
        assert_eq!(
            ClipboardMedium::for_format(CF_GDIOBJFIRST.0.into()),
            ClipboardMedium::Gdi
        );
        assert_eq!(ClipboardMedium::for_format(13), ClipboardMedium::Global);
    }

    #[test]
    fn paste_render_outcome_distinguishes_after_before_and_unread() {
        assert_eq!(paste_render_outcome(false, true), PasteRenderOutcome::ReadAfterKeys);
        assert_eq!(paste_render_outcome(true, true), PasteRenderOutcome::ReadAfterKeys);
        assert_eq!(
            paste_render_outcome(true, false),
            PasteRenderOutcome::PreRenderedBeforeKeys
        );
        assert_eq!(paste_render_outcome(false, false), PasteRenderOutcome::NeverRendered);
    }

    #[test]
    fn build_paste_inputs_uses_explicit_vk_control_and_v_without_scancode_flag() {
        let inputs = build_paste_inputs(0x1D, 0x2F);
        let events: Vec<(VIRTUAL_KEY, u16, u32)> = inputs
            .iter()
            .map(|input| unsafe { (input.Anonymous.ki.wVk, input.Anonymous.ki.wScan, input.Anonymous.ki.dwFlags.0) })
            .collect();
        assert_eq!(
            events,
            vec![
                (VK_CONTROL, 0x1D, 0),
                (VK_V, 0x2F, 0),
                (VK_V, 0x2F, KEYEVENTF_KEYUP.0),
                (VK_CONTROL, 0x1D, KEYEVENTF_KEYUP.0),
            ]
        );
    }

    #[test]
    fn exclude_formats_strips_transient_markers_and_owner_bound_formats() {
        let kept = exclude_formats(
            &[
                13,
                49200,
                15,
                49201,
                49202,
                u32::from(CF_OWNERDISPLAY.0),
                u32::from(CF_PRIVATEFIRST.0),
                u32::from(CF_PRIVATELAST.0),
            ],
            &[49200, 49201, 49202],
        );
        assert_eq!(kept, vec![13, 15]);
    }

    #[test]
    fn idle_paste_worker_pumps_synchronous_window_messages() {
        use windows::Win32::UI::WindowsAndMessaging::{
            IsHungAppWindow, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_DESTROYCLIPBOARD, WM_NULL,
        };

        let worker = get_or_start_paste_worker().expect("start clipboard paste worker");
        let hwnd = HWND(worker.window as *mut _);
        for message in [WM_NULL, WM_DESTROYCLIPBOARD] {
            let mut result = 0usize;
            let delivered = unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    message,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    500,
                    Some(&mut result),
                )
            };
            assert_ne!(
                delivered.0, 0,
                "空闲粘贴线程必须即时响应同步消息 {message:#x}，否则会卡死外部软件的 EmptyClipboard"
            );
        }
        assert!(!unsafe { IsHungAppWindow(hwnd).as_bool() });
    }
}
