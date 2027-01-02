//! Windows Spout2 实时字幕离屏发送端（纯 Rust，零 C++ 依赖）。
//!
//! 复用 `sayit_overlay_core::subtitle::Subtitle` 状态机/动画/布局与 `native_win::d2d::D2dCanvas`，
//! 在独立线程上用 Direct3D 11 + Direct2D 1.1 将字幕直接绘入 `D3D11_RESOURCE_MISC_SHARED` 的
//! `BGRA8_UNORM` 预乘透明共享纹理，并按官方 Spout2 2.007 共享内存协议注册固定发送端，
//! 供 OBS `obs-spout2-plugin` 零拷贝采集（单屏游戏直播时桌面可始终隐藏）。

#![cfg(windows)]

use super::d2d::{BlurScratch, D2dCanvas, D2dResources, DWriteText, SharedGraphics};
use super::{rgba, system_dpi, RECREATE_TARGET};
use sayit_overlay_core::geom::PxRect;
use sayit_overlay_core::look::Look;
use sayit_overlay_core::subtitle::{Command as SubtitleCommand, Subtitle, SubtitleConfig};
use sayit_overlay_core::window::{Cx, OverlayModel};
use serde::Serialize;
use std::collections::BTreeSet;
use std::ffi::{c_void, CString};
use std::mem::{offset_of, size_of};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{Interface, HRESULT, PCSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, HANDLE, HMODULE,
    INVALID_HANDLE_VALUE, NO_ERROR, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_RESOURCE_MISC_SHARED, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIResource, IDXGISurface};
use windows::Win32::System::Memory::{
    CreateFileMappingA, MapViewOfFile, OpenFileMappingA, UnmapViewOfFile, VirtualQuery,
    FILE_MAP_ALL_ACCESS, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::Threading::{
    CreateMutexA, CreateSemaphoreA, ReleaseMutex, ReleaseSemaphore, WaitForSingleObject,
};

use super::{preserve_active_sender, spout_sender_name};

const SPOUT_SENDER_NAMES_MAP: &str = "SpoutSenderNames";
const SPOUT_ACTIVE_SENDER_MAP: &str = "ActiveSenderName";
const SPOUT_MAX_NAME_LEN: usize = 256;
const SPOUT_DEFAULT_MAX_SENDERS: usize = 64;
const SPOUT_MUTEX_TIMEOUT_MS: u32 = 67;
/// `SetSenderID(name, bCPU=false, bGLDX=true)`：标记为 GPU 纹理共享且兼容 GL/DX 互操作。
const SPOUT_PARTNER_ID_GPU_GLDX: u32 = 0x4000_0000;

const DXGI_ERROR_DEVICE_REMOVED: HRESULT = HRESULT(0x887A0005u32 as i32);
const DXGI_ERROR_DEVICE_RESET: HRESULT = HRESULT(0x887A0007u32 as i32);

const MIN_TEXTURE_DIM: u32 = 16;
const MAX_TEXTURE_DIM: u32 = 4096;
const ANIMATION_FRAME_INTERVAL: Duration = Duration::from_millis(16);

/// Spout2 官方共享纹理元数据布局（`SpoutSenderNames.h::SharedTextureInfo`，严格 280 字节）。
#[repr(C)]
#[derive(Clone, Copy)]
struct SharedTextureInfo {
    share_handle: u32,
    width: u32,
    height: u32,
    format: u32,
    usage: u32,
    description: [u8; SPOUT_MAX_NAME_LEN],
    partner_id: u32,
}

const _: () = {
    assert!(size_of::<SharedTextureInfo>() == 280);
    assert!(offset_of!(SharedTextureInfo, share_handle) == 0);
    assert!(offset_of!(SharedTextureInfo, width) == 4);
    assert!(offset_of!(SharedTextureInfo, height) == 8);
    assert!(offset_of!(SharedTextureInfo, format) == 12);
    assert!(offset_of!(SharedTextureInfo, usage) == 16);
    assert!(offset_of!(SharedTextureInfo, description) == 20);
    assert!(offset_of!(SharedTextureInfo, partner_id) == 276);
};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SpoutSubtitleStatus {
    pub(crate) supported: bool,
    pub(crate) active: bool,
    pub(crate) sender_name: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

impl Default for SpoutSubtitleStatus {
    fn default() -> Self {
        Self {
            supported: true,
            active: false,
            sender_name: spout_sender_name().to_string(),
            width: 0,
            height: 0,
            error: None,
        }
    }
}

/// 读取 Spout2 注册表 `MaxSenders`，未安装 SpoutSettings 时回落默认 64。
fn read_max_senders() -> usize {
    let reg_value = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey("Software\\Leading Edge\\Spout")
        .ok()
        .and_then(|key| key.get_value::<u32, _>("MaxSenders").ok());
    reg_value
        .map(|v| (v as usize).clamp(10, 256))
        .unwrap_or(SPOUT_DEFAULT_MAX_SENDERS)
}

fn cstring_ascii(text: &str) -> Result<CString, String> {
    CString::new(text).map_err(|_| format!("共享对象名称包含非法 NUL 字节：{text}"))
}

fn close_handle_if_valid(handle: &mut HANDLE) {
    if !handle.is_invalid() && !handle.0.is_null() {
        unsafe {
            let _ = CloseHandle(*handle);
        }
        *handle = HANDLE::default();
    }
}

fn mapped_region_size(ptr: *const c_void) -> usize {
    let mut info = MEMORY_BASIC_INFORMATION::default();
    let queried = unsafe { VirtualQuery(Some(ptr), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
    if queried == 0 {
        0
    } else {
        info.RegionSize
    }
}

/// Win32 命名共享内存 + 伴随 `<name>_mutex`，与 `SpoutSharedMemory` 完全一致。
struct SpoutSharedMem {
    map: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    mutex: HANDLE,
    size: usize,
}

impl SpoutSharedMem {
    fn create(name: &str, size: usize) -> Result<Self, String> {
        let c_name = cstring_ascii(name)?;
        let c_mutex = cstring_ascii(&format!("{name}_mutex"))?;
        unsafe {
            let map = CreateFileMappingA(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                size as u32,
                PCSTR(c_name.as_ptr() as *const u8),
            )
            .map_err(|e| format!("创建 Spout 共享内存 {name} 失败：{e}"))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                SetLastError(NO_ERROR);
            }
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, 0);
            if view.Value.is_null() {
                let _ = CloseHandle(map);
                return Err(format!("映射 Spout 共享内存 {name} 失败"));
            }
            // 若其他进程已用更小的 MaxSenders 创建了同名映射，必须按实际映射区大小夹取，防止越界读写。
            let region = mapped_region_size(view.Value);
            let actual_size = if region == 0 { size } else { size.min(region) };
            let mutex = match CreateMutexA(None, false, PCSTR(c_mutex.as_ptr() as *const u8)) {
                Ok(m) => {
                    if GetLastError() == ERROR_ALREADY_EXISTS {
                        SetLastError(NO_ERROR);
                    }
                    m
                }
                Err(e) => {
                    let _ = UnmapViewOfFile(view);
                    let _ = CloseHandle(map);
                    return Err(format!("创建 Spout 互斥锁 {name}_mutex 失败：{e}"));
                }
            };
            Ok(Self {
                map,
                view,
                mutex,
                size: actual_size,
            })
        }
    }

    fn open(name: &str, expected_size: usize) -> Option<Self> {
        let c_name = cstring_ascii(name).ok()?;
        let c_mutex = cstring_ascii(&format!("{name}_mutex")).ok()?;
        unsafe {
            let map = OpenFileMappingA(
                FILE_MAP_ALL_ACCESS.0,
                false,
                PCSTR(c_name.as_ptr() as *const u8),
            )
            .ok()?;
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, 0);
            if view.Value.is_null() {
                let _ = CloseHandle(map);
                return None;
            }
            let region = mapped_region_size(view.Value);
            if region == 0 {
                let _ = UnmapViewOfFile(view);
                let _ = CloseHandle(map);
                return None;
            }
            let actual_size = expected_size.min(region);
            let mutex = match CreateMutexA(None, false, PCSTR(c_mutex.as_ptr() as *const u8)) {
                Ok(m) => {
                    if GetLastError() == ERROR_ALREADY_EXISTS {
                        SetLastError(NO_ERROR);
                    }
                    m
                }
                Err(_) => {
                    let _ = UnmapViewOfFile(view);
                    let _ = CloseHandle(map);
                    return None;
                }
            };
            Some(Self {
                map,
                view,
                mutex,
                size: actual_size,
            })
        }
    }

    fn lock(&self) -> Option<SharedMemGuard<'_>> {
        let wait = unsafe { WaitForSingleObject(self.mutex, SPOUT_MUTEX_TIMEOUT_MS) };
        if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
            Some(SharedMemGuard { mem: self })
        } else {
            None
        }
    }
}

impl Drop for SpoutSharedMem {
    fn drop(&mut self) {
        unsafe {
            if !self.view.Value.is_null() {
                let _ = UnmapViewOfFile(self.view);
                self.view.Value = std::ptr::null_mut();
            }
        }
        close_handle_if_valid(&mut self.map);
        close_handle_if_valid(&mut self.mutex);
    }
}

struct SharedMemGuard<'a> {
    mem: &'a SpoutSharedMem,
}

impl SharedMemGuard<'_> {
    fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.mem.view.Value as *const u8, self.mem.size) }
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.mem.view.Value as *mut u8, self.mem.size) }
    }
}

impl Drop for SharedMemGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.mem.mutex);
        }
    }
}

/// 从 `SpoutSenderNames` 共享内存读取以 256 字节定长槽位存储的发送端名集合。
fn read_sender_set(buffer: &[u8], max_senders: usize) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let slots = max_senders.min(buffer.len() / SPOUT_MAX_NAME_LEN);
    for i in 0..slots {
        let slot = &buffer[i * SPOUT_MAX_NAME_LEN..(i + 1) * SPOUT_MAX_NAME_LEN];
        if slot[0] == 0 {
            break;
        }
        let end = slot.iter().position(|&b| b == 0).unwrap_or(SPOUT_MAX_NAME_LEN);
        if let Ok(name) = std::str::from_utf8(&slot[..end]) {
            if !name.is_empty() {
                set.insert(name.to_string());
            }
        }
    }
    set
}

/// 将发送端名集合按 256 字节槽位写回共享内存，并在末尾写入空终止槽位。
fn write_sender_set(set: &BTreeSet<String>, buffer: &mut [u8], max_senders: usize) {
    let slots = max_senders.min(buffer.len() / SPOUT_MAX_NAME_LEN);
    let mut idx = 0usize;
    for name in set {
        if idx >= slots {
            break;
        }
        let slot = &mut buffer[idx * SPOUT_MAX_NAME_LEN..(idx + 1) * SPOUT_MAX_NAME_LEN];
        slot.fill(0);
        let bytes = name.as_bytes();
        let copy_len = bytes.len().min(SPOUT_MAX_NAME_LEN - 1);
        slot[..copy_len].copy_from_slice(&bytes[..copy_len]);
        idx += 1;
    }
    if idx < slots {
        buffer[idx * SPOUT_MAX_NAME_LEN] = 0;
    }
}

fn current_exe_description() -> [u8; SPOUT_MAX_NAME_LEN] {
    let mut desc = [0u8; SPOUT_MAX_NAME_LEN];
    if let Ok(path) = std::env::current_exe() {
        let s = path.to_string_lossy();
        let bytes = s.as_bytes();
        let len = bytes.len().min(SPOUT_MAX_NAME_LEN - 1);
        desc[..len].copy_from_slice(&bytes[..len]);
    }
    desc
}

/// Spout2 发送端共享内存与帧同步管理器。
struct SpoutIpc {
    sender_name: String,
    max_senders: usize,
    sender_names_map: SpoutSharedMem,
    active_sender_map: Option<SpoutSharedMem>,
    sender_info_map: SpoutSharedMem,
    access_mutex: HANDLE,
    count_semaphore: HANDLE,
    registered: bool,
}

impl SpoutIpc {
    fn new(sender_name: &str) -> Result<Self, String> {
        let max_senders = read_max_senders();
        let sender_names_map =
            SpoutSharedMem::create(SPOUT_SENDER_NAMES_MAP, max_senders * SPOUT_MAX_NAME_LEN)?;
        let effective_max_senders = (sender_names_map.size / SPOUT_MAX_NAME_LEN).max(1);
        let sender_info_map =
            SpoutSharedMem::create(sender_name, size_of::<SharedTextureInfo>())?;
        if sender_info_map.size < size_of::<SharedTextureInfo>() {
            return Err(format!(
                "Spout 发送端共享内存 {sender_name} 大小不足（{} < {}）",
                sender_info_map.size,
                size_of::<SharedTextureInfo>()
            ));
        }

        let access_name = cstring_ascii(&format!("{sender_name}_SpoutAccessMutex"))?;
        let access_mutex = unsafe {
            let m = CreateMutexA(None, false, PCSTR(access_name.as_ptr() as *const u8))
                .map_err(|e| format!("创建 Spout 访问互斥锁失败：{e}"))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                SetLastError(NO_ERROR);
            }
            m
        };

        let sem_name = cstring_ascii(&format!("{sender_name}_Count_Semaphore"))?;
        let count_semaphore = unsafe {
            let s = CreateSemaphoreA(
                None,
                1,
                i32::MAX,
                PCSTR(sem_name.as_ptr() as *const u8),
            )
            .map_err(|e| {
                let _ = CloseHandle(access_mutex);
                format!("创建 Spout 帧计数信号量失败：{e}")
            })?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                SetLastError(NO_ERROR);
            }
            s
        };

        Ok(Self {
            sender_name: sender_name.to_string(),
            max_senders: effective_max_senders,
            sender_names_map,
            active_sender_map: None,
            sender_info_map,
            access_mutex,
            count_semaphore,
            registered: false,
        })
    }

    fn set_active_sender_name(&mut self, name: &str) {
        if self.active_sender_map.is_none() {
            self.active_sender_map =
                SpoutSharedMem::create(SPOUT_ACTIVE_SENDER_MAP, SPOUT_MAX_NAME_LEN).ok();
        }
        let Some(map) = self.active_sender_map.as_ref() else {
            return;
        };
        if let Some(mut guard) = map.lock() {
            let buf = guard.as_mut_slice();
            if preserve_active_sender() {
                // 在同一把锁下检查和写入，避免覆盖另一个进程刚选中的发送端。
                let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
                if end != 0 && &buf[..end] != self.sender_name.as_bytes() {
                    return;
                }
            }
            buf.fill(0);
            let bytes = name.as_bytes();
            let len = bytes.len().min(SPOUT_MAX_NAME_LEN - 1);
            buf[..len].copy_from_slice(&bytes[..len]);
        }
    }

    fn get_active_sender_name(&self) -> Option<String> {
        let map = SpoutSharedMem::open(SPOUT_ACTIVE_SENDER_MAP, SPOUT_MAX_NAME_LEN)?;
        let guard = map.lock()?;
        let buf = guard.as_slice();
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        std::str::from_utf8(&buf[..end])
            .ok()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    fn register_or_update(
        &mut self,
        width: u32,
        height: u32,
        share_handle: HANDLE,
        format: u32,
    ) -> Result<(), String> {
        // 先写入发送端共享纹理元数据，再把发送端名放入全局列表，避免接收端刚发现名字却读到全零信息。
        let info = SharedTextureInfo {
            share_handle: (share_handle.0 as usize) as u32,
            width,
            height,
            format,
            usage: 0,
            description: current_exe_description(),
            partner_id: SPOUT_PARTNER_ID_GPU_GLDX,
        };
        {
            let mut guard = self
                .sender_info_map
                .lock()
                .ok_or_else(|| "锁定 Spout 纹理元数据共享内存超时".to_string())?;
            let dst = guard.as_mut_slice();
            let src = unsafe {
                std::slice::from_raw_parts(
                    (&info as *const SharedTextureInfo) as *const u8,
                    size_of::<SharedTextureInfo>(),
                )
            };
            dst[..src.len()].copy_from_slice(src);
        }

        let mut should_set_active = false;
        {
            let mut guard = self
                .sender_names_map
                .lock()
                .ok_or_else(|| "锁定 SpoutSenderNames 共享内存超时".to_string())?;
            let mut set = read_sender_set(guard.as_slice(), self.max_senders);
            let inserted = if set.contains(&self.sender_name) {
                false
            } else if set.len() < self.max_senders {
                set.insert(self.sender_name.clone())
            } else {
                return Err(format!(
                    "Spout 发送端数量已达上限（{}），无法注册 {}",
                    self.max_senders, self.sender_name
                ));
            };
            if inserted {
                write_sender_set(&set, guard.as_mut_slice(), self.max_senders);
                should_set_active = true;
            } else if !self.registered {
                should_set_active = true;
            }
        }
        if should_set_active {
            let name = self.sender_name.clone();
            self.set_active_sender_name(&name);
        }
        self.registered = true;
        Ok(())
    }

    fn with_texture_lock<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        let wait = unsafe { WaitForSingleObject(self.access_mutex, SPOUT_MUTEX_TIMEOUT_MS) };
        if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
            return None;
        }
        let result = f();
        self.set_new_frame();
        unsafe {
            let _ = ReleaseMutex(self.access_mutex);
        }
        Some(result)
    }

    /// 原子递增帧计数信号量（不依赖先 Wait 再 Release(2)，避免与接收端查帧竞态或 0 计数卡死）。
    fn set_new_frame(&self) {
        if self.count_semaphore.is_invalid() || self.count_semaphore.0.is_null() {
            return;
        }
        unsafe {
            let _ = ReleaseSemaphore(self.count_semaphore, 1, None);
        }
    }

    fn unregister(&mut self) {
        if !self.registered {
            return;
        }
        self.registered = false;
        let replacement_active = if let Some(mut guard) = self.sender_names_map.lock() {
            let mut set = read_sender_set(guard.as_slice(), self.max_senders);
            if set.remove(&self.sender_name) {
                write_sender_set(&set, guard.as_mut_slice(), self.max_senders);
            }
            let current_active = self.get_active_sender_name();
            if set.is_empty() {
                if current_active.as_deref() == Some(self.sender_name.as_str()) {
                    Some(String::new())
                } else {
                    None
                }
            } else if current_active.as_deref() == Some(self.sender_name.as_str()) || set.len() == 1
            {
                set.iter().next().cloned()
            } else {
                None
            }
        } else {
            None
        };
        if let Some(next_active) = replacement_active {
            self.set_active_sender_name(&next_active);
        }
    }
}

impl Drop for SpoutIpc {
    fn drop(&mut self) {
        self.unregister();
        close_handle_if_valid(&mut self.access_mutex);
        close_handle_if_valid(&mut self.count_semaphore);
    }
}

/// D3D11 + D2D1.1 共享纹理离屏绘制管线。
struct SpoutGpu {
    // 析构顺序（按声明顺序）：先解除并释放 D2D 位图、画刷与 D2D 设备，最后释放 D3D11 纹理、上下文与设备。
    target_bitmap: Option<ID2D1Bitmap1>,
    tint_brushes: Vec<ID2D1SolidColorBrush>,
    brush: ID2D1SolidColorBrush,
    dc: ID2D1DeviceContext,
    _d2d_device: ID2D1Device,
    shared_texture: Option<ID3D11Texture2D>,
    share_handle: HANDLE,
    tex_width: u32,
    tex_height: u32,
    tex_dpi: u32,
    d3d_ctx: ID3D11DeviceContext,
    d3d: ID3D11Device,
}

impl Drop for SpoutGpu {
    fn drop(&mut self) {
        unsafe {
            self.dc.SetTarget(None);
        }
    }
}

struct SharedTextureSlot {
    bitmap: ID2D1Bitmap1,
    texture: ID3D11Texture2D,
    share_handle: HANDLE,
    width: u32,
    height: u32,
    dpi: u32,
}

impl SpoutGpu {
    fn create(d2d: &windows::Win32::Graphics::Direct2D::ID2D1Factory) -> Result<Self, String> {
        unsafe {
            let mut d3d = None;
            let mut d3d_ctx = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                Some(&mut d3d_ctx),
            )
            .map_err(|e| format!("创建 Spout Direct3D 11 硬件设备失败：{e}"))?;
            let d3d = d3d.ok_or_else(|| "创建 Spout Direct3D 11 设备返回空句柄".to_string())?;
            let d3d_ctx =
                d3d_ctx.ok_or_else(|| "创建 Spout Direct3D 11 上下文返回空句柄".to_string())?;
            let dxgi_device: IDXGIDevice = d3d
                .cast()
                .map_err(|e| format!("获取 Spout DXGI 设备失败：{e}"))?;
            let factory1: ID2D1Factory1 = d2d
                .cast()
                .map_err(|e| format!("获取 Direct2D 1.1 工厂失败：{e}"))?;
            let d2d_device: ID2D1Device = factory1
                .CreateDevice(&dxgi_device)
                .map_err(|e| format!("创建 Spout Direct2D 设备失败：{e}"))?;
            let dc = d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| format!("创建 Spout Direct2D 上下文失败：{e}"))?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = dc
                .CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)
                .map_err(|e| format!("创建 Spout 画刷失败：{e}"))?;
            Ok(Self {
                target_bitmap: None,
                tint_brushes: Vec::new(),
                brush,
                dc,
                _d2d_device: d2d_device,
                shared_texture: None,
                share_handle: HANDLE::default(),
                tex_width: 0,
                tex_height: 0,
                tex_dpi: 0,
                d3d_ctx,
                d3d,
            })
        }
    }

    fn matches_texture(&self, width: u32, height: u32, dpi: u32) -> bool {
        let width = width.clamp(MIN_TEXTURE_DIM, MAX_TEXTURE_DIM);
        let height = height.clamp(MIN_TEXTURE_DIM, MAX_TEXTURE_DIM);
        self.shared_texture.is_some()
            && self.tex_width == width
            && self.tex_height == height
            && self.tex_dpi == dpi
    }

    /// 构造一张新的共享纹理与 D2D 目标位图，不破坏现有已发布的共享纹理，
    /// 由调用方在新纹理完成首帧绘制与 Flush 后再原子切换并更新 Spout2 元数据。
    fn create_shared_texture_slot(
        &self,
        width: u32,
        height: u32,
        dpi: u32,
    ) -> Result<SharedTextureSlot, String> {
        let width = width.clamp(MIN_TEXTURE_DIM, MAX_TEXTURE_DIM);
        let height = height.clamp(MIN_TEXTURE_DIM, MAX_TEXTURE_DIM);
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
        };
        let mut texture = None;
        unsafe {
            self.d3d
                .CreateTexture2D(&desc, None, Some(&mut texture))
                .map_err(|e| format!("创建 Spout 共享纹理（{width}x{height}）失败：{e}"))?;
        }
        let texture = texture.ok_or_else(|| "创建 Spout 共享纹理返回空指针".to_string())?;
        let resource: IDXGIResource = texture
            .cast()
            .map_err(|e| format!("获取 Spout IDXGIResource 接口失败：{e}"))?;
        let share_handle = unsafe {
            resource
                .GetSharedHandle()
                .map_err(|e| format!("获取 Spout 共享纹理句柄失败：{e}"))?
        };
        if share_handle.is_invalid() || share_handle.0.is_null() {
            return Err("Spout 共享纹理返回了空句柄".to_string());
        }
        let surface: IDXGISurface = texture
            .cast()
            .map_err(|e| format!("获取 Spout IDXGISurface 失败：{e}"))?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi as f32,
            dpiY: dpi as f32,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let bitmap = unsafe {
            self.dc
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))
                .map_err(|e| format!("绑定 Spout D2D 渲染位图失败：{e}"))?
        };
        Ok(SharedTextureSlot {
            bitmap,
            texture,
            share_handle,
            width,
            height,
            dpi,
        })
    }

    fn install_slot(&mut self, slot: SharedTextureSlot) {
        unsafe {
            self.dc.SetTarget(&slot.bitmap);
        }
        self.target_bitmap = Some(slot.bitmap);
        self.shared_texture = Some(slot.texture);
        self.share_handle = slot.share_handle;
        self.tex_width = slot.width;
        self.tex_height = slot.height;
        self.tex_dpi = slot.dpi;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PublishOutcome {
    Published(u32, u32),
    /// OBS 接收端正在持有访问锁导致本次超时；调用方保留 `dirty` 并在下一拍重试。
    Busy,
}

/// 渲染端完整状态（GPU + IPC），支持设备丢失自动重建。
struct SpoutPublisher {
    ipc: SpoutIpc,
    gpu: Option<SpoutGpu>,
    resources: D2dResources,
    blur_scratch: Option<BlurScratch>,
}

impl SpoutPublisher {
    fn new(sender_name: &str) -> Result<Self, String> {
        Ok(Self {
            ipc: SpoutIpc::new(sender_name)?,
            gpu: None,
            resources: D2dResources::default(),
            blur_scratch: None,
        })
    }

    fn reset_gpu(&mut self) {
        self.resources = D2dResources::default();
        self.blur_scratch = None;
        self.gpu = None;
    }

    /// 渲染一帧到共享纹理并同步 Spout2 元数据与帧计数。
    /// `draw` 为 `None` 时输出全透明空帧（清空文字与底框）。
    fn publish_frame(
        &mut self,
        graphics: &SharedGraphics,
        width: u32,
        height: u32,
        dpi: u32,
        alpha: f32,
        draw: Option<&dyn Fn(&mut D2dCanvas<'_>)>,
    ) -> Result<PublishOutcome, String> {
        for attempt in 0..2 {
            if self.gpu.is_none() {
                match SpoutGpu::create(&graphics.d2d) {
                    Ok(gpu) => self.gpu = Some(gpu),
                    Err(_) if attempt == 0 => {
                        self.reset_gpu();
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            }
            let gpu = self.gpu.as_mut().unwrap();
            let pending_slot = if gpu.matches_texture(width, height, dpi) {
                None
            } else {
                match gpu.create_shared_texture_slot(width, height, dpi) {
                    Ok(slot) => Some(slot),
                    Err(_) if attempt == 0 => {
                        self.reset_gpu();
                        continue;
                    }
                    Err(error) => {
                        self.reset_gpu();
                        return Err(error);
                    }
                }
            };

            let render_onto_target = |gpu: &mut SpoutGpu,
                                      resources: &mut D2dResources,
                                      blur_scratch: &mut Option<BlurScratch>,
                                      target_override: Option<&ID2D1Bitmap1>|
             -> Result<(), HRESULT> {
                let render_target: ID2D1RenderTarget = match gpu.dc.cast() {
                    Ok(rt) => rt,
                    Err(e) => return Err(e.code()),
                };
                unsafe {
                    if let Some(bitmap) = target_override {
                        gpu.dc.SetTarget(bitmap);
                    }
                    gpu.dc.SetDpi(dpi as f32, dpi as f32);
                    gpu.dc.BeginDraw();
                    gpu.dc.SetTransform(&Matrix3x2::identity());
                    gpu.dc.Clear(Some(&D2D1_COLOR_F {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.0,
                    }));
                    if let Some(draw_fn) = draw {
                        let clamped_alpha = alpha.clamp(0.0, 1.0);
                        if clamped_alpha > 0.001 {
                            let use_layer = clamped_alpha < 0.999;
                            if use_layer {
                                let params = D2D1_LAYER_PARAMETERS1 {
                                    contentBounds: windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
                                        left: f32::NEG_INFINITY,
                                        top: f32::NEG_INFINITY,
                                        right: f32::INFINITY,
                                        bottom: f32::INFINITY,
                                    },
                                    geometricMask: std::mem::ManuallyDrop::new(None),
                                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                    maskTransform: Matrix3x2::identity(),
                                    opacity: clamped_alpha,
                                    opacityBrush: std::mem::ManuallyDrop::new(None),
                                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                                };
                                gpu.dc.PushLayer(&params, None);
                            }
                            let mut canvas = D2dCanvas::new(
                                &render_target,
                                &gpu.brush,
                                &mut gpu.tint_brushes,
                                &graphics.text,
                                &graphics.d2d,
                                resources,
                                dpi,
                            )
                            .with_blur_scratch(blur_scratch);
                            draw_fn(&mut canvas);
                            if use_layer {
                                gpu.dc.PopLayer();
                            }
                        }
                    }
                    let end = gpu.dc.EndDraw(None, None);
                    // 必须 Flush 后再释放 Spout 访问锁或发布新句柄，保证接收端读到刚绘完的 GPU 命令结果。
                    gpu.d3d_ctx.Flush();
                    end.map_err(|e| e.code())
                }
            };

            if let Some(slot) = pending_slot {
                // 新纹理尚未暴露给任何接收端，先直接完成首帧绘制与 Flush，再原子注册新 share_handle，
                // 彻底避免尺寸变化瞬间 OBS 采集到未初始化显存。
                let draw_res = render_onto_target(
                    gpu,
                    &mut self.resources,
                    &mut self.blur_scratch,
                    Some(&slot.bitmap),
                );
                match draw_res {
                    Ok(()) => {
                        let tex_w = slot.width;
                        let tex_h = slot.height;
                        let share_handle = slot.share_handle;
                        gpu.install_slot(slot);
                        self.ipc.register_or_update(
                            tex_w,
                            tex_h,
                            share_handle,
                            DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
                        )?;
                        self.ipc.set_new_frame();
                        return Ok(PublishOutcome::Published(tex_w, tex_h));
                    }
                    Err(code)
                        if attempt == 0
                            && (code == RECREATE_TARGET
                                || code == DXGI_ERROR_DEVICE_REMOVED
                                || code == DXGI_ERROR_DEVICE_RESET) =>
                    {
                        self.reset_gpu();
                        continue;
                    }
                    Err(code) => {
                        self.reset_gpu();
                        return Err(format!(
                            "Spout2 初始化新共享纹理首帧失败（HRESULT 0x{:08X}）",
                            code.0 as u32
                        ));
                    }
                }
            }

            let tex_w = gpu.tex_width;
            let tex_h = gpu.tex_height;
            if !self.ipc.registered {
                self.ipc.register_or_update(
                    tex_w,
                    tex_h,
                    gpu.share_handle,
                    DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
                )?;
            }

            let locked = self.ipc.with_texture_lock(|| {
                render_onto_target(gpu, &mut self.resources, &mut self.blur_scratch, None)
            });
            let Some(draw_result) = locked else {
                return Ok(PublishOutcome::Busy);
            };

            match draw_result {
                Ok(()) => return Ok(PublishOutcome::Published(tex_w, tex_h)),
                Err(code)
                    if attempt == 0
                        && (code == RECREATE_TARGET
                            || code == DXGI_ERROR_DEVICE_REMOVED
                            || code == DXGI_ERROR_DEVICE_RESET) =>
                {
                    self.reset_gpu();
                    continue;
                }
                Err(code) => {
                    self.reset_gpu();
                    return Err(format!(
                        "Spout2 提交字幕帧失败（HRESULT 0x{:08X}）",
                        code.0 as u32
                    ));
                }
            }
        }
        Err("Spout2 设备丢失后重建失败".to_string())
    }
}

enum WorkerMsg {
    SetConfig(Box<SubtitleConfig>),
    SetLayout {
        width: f32,
        height: f32,
        anchor: String,
        offset_y: f32,
    },
    SetText {
        text: String,
        fade: bool,
    },
    SetTranslation(String),
    Show,
    Clear,
    Shutdown,
}

struct WorkerHandle {
    tx: Sender<WorkerMsg>,
    join: Option<JoinHandle<()>>,
}

struct SpoutSubtitleManager {
    worker: Mutex<Option<WorkerHandle>>,
    status: Arc<Mutex<SpoutSubtitleStatus>>,
}

static MANAGER: OnceLock<SpoutSubtitleManager> = OnceLock::new();

fn manager() -> &'static SpoutSubtitleManager {
    MANAGER.get_or_init(|| SpoutSubtitleManager {
        worker: Mutex::new(None),
        status: Arc::new(Mutex::new(SpoutSubtitleStatus::default())),
    })
}

fn update_status(status: &Arc<Mutex<SpoutSubtitleStatus>>, f: impl FnOnce(&mut SpoutSubtitleStatus)) {
    if let Ok(mut guard) = status.lock() {
        f(&mut guard);
    }
}

/// 确保 Spout2 后台渲染线程已启动（进入 Spout2 输出模式时调用）；若旧线程因初始化错误已退出则自动回收并重建。
pub(crate) fn ensure_started() {
    let mgr = manager();
    let Ok(mut guard) = mgr.worker.lock() else {
        return;
    };
    if let Some(existing) = guard.as_ref() {
        let finished = existing
            .join
            .as_ref()
            .is_some_and(|handle| handle.is_finished());
        if !finished {
            return;
        }
    }
    if let Some(mut stale) = guard.take() {
        if let Some(join) = stale.join.take() {
            let _ = join.join();
        }
    }
    let (tx, rx) = mpsc::channel();
    let status = mgr.status.clone();
    update_status(&status, |s| {
        s.active = false;
        s.error = None;
    });
    match std::thread::Builder::new()
        .name("sayit-spout-subtitle".into())
        .spawn(move || run_worker(rx, status))
    {
        Ok(join) => {
            *guard = Some(WorkerHandle {
                tx,
                join: Some(join),
            });
        }
        Err(error) => {
            update_status(&mgr.status, |s| {
                s.active = false;
                s.error = Some(format!("启动 Spout2 渲染线程失败：{error}"));
            });
        }
    }
}

/// 关闭 Spout2 发送端并等待线程注销共享内存、释放 GPU 资源（切换出 Spout2 模式或应用退出时调用）。
pub(crate) fn shutdown() {
    let Some(mgr) = MANAGER.get() else {
        return;
    };
    let handle = mgr.worker.lock().ok().and_then(|mut g| g.take());
    if let Some(mut handle) = handle {
        let _ = handle.tx.send(WorkerMsg::Shutdown);
        if let Some(join) = handle.join.take() {
            let _ = join.join();
        }
    }
    update_status(&mgr.status, |s| {
        s.active = false;
        s.width = 0;
        s.height = 0;
        s.error = None;
    });
}

fn post(msg: WorkerMsg) {
    let mgr = manager();
    let Ok(guard) = mgr.worker.lock() else {
        return;
    };
    if let Some(worker) = guard.as_ref() {
        let _ = worker.tx.send(msg);
    }
}

pub(crate) fn set_config(config: serde_json::Value) {
    if let Ok(config) = serde_json::from_value::<SubtitleConfig>(config) {
        post(WorkerMsg::SetConfig(Box::new(config)));
    }
}

pub(crate) fn set_layout(width: f64, height: f64, anchor: &str, offset_y: f64) {
    post(WorkerMsg::SetLayout {
        width: width as f32,
        height: height as f32,
        anchor: anchor.to_string(),
        offset_y: offset_y as f32,
    });
}

pub(crate) fn show() {
    post(WorkerMsg::Show);
}

pub(crate) fn clear() {
    post(WorkerMsg::Clear);
}

pub(crate) fn set_text(text: String, fade: bool) {
    post(WorkerMsg::SetText { text, fade });
}

pub(crate) fn set_translation(text: String) {
    post(WorkerMsg::SetTranslation(text));
}

pub(crate) fn status() -> SpoutSubtitleStatus {
    manager()
        .status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

fn run_worker(rx: Receiver<WorkerMsg>, status: Arc<Mutex<SpoutSubtitleStatus>>) {
    let graphics = match SharedGraphics::for_current_thread() {
        Ok(g) => g,
        Err(error) => {
            update_status(&status, |s| {
                s.active = false;
                s.error = Some(format!("初始化 Direct2D/DirectWrite 失败：{error}"));
            });
            return;
        }
    };
    let mut publisher = match SpoutPublisher::new(spout_sender_name()) {
        Ok(p) => p,
        Err(error) => {
            update_status(&status, |s| {
                s.active = false;
                s.error = Some(error);
            });
            return;
        }
    };

    let dpi = system_dpi().max(96);
    let mut model = Subtitle::new(dpi, &Look::WINDOWS_LEGACY);
    let mut layout_w: f32 = 880.0;
    let mut layout_h: f32 = 120.0;
    let mut has_main_text = false;
    let mut has_translation_text = false;
    let mut last_empty_size: Option<(u32, u32)> = None;
    let mut dirty = true;

    let area = PxRect::new(0, 0, 1920, 1080);

    // 启动即发布一张透明空帧，让 OBS Spout2 Capture 在用户未点击“开始字幕”前就能发现并绑定固定发送端。
    if publish_current(
        &mut publisher,
        &graphics,
        &mut model,
        dpi,
        area,
        layout_w,
        layout_h,
        false,
        &mut last_empty_size,
        &status,
    ) {
        dirty = false;
    }

    loop {
        let now = Instant::now();
        let has_text = has_main_text || has_translation_text;
        let animating = has_text && OverlayModel::<DWriteText>::wants_frames(&model, now);
        let wait_msg = if animating || dirty {
            match rx.recv_timeout(ANIMATION_FRAME_INTERVAL) {
                Ok(msg) => Some(msg),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(msg) => Some(msg),
                Err(_) => break,
            }
        };

        let mut pending = Vec::new();
        if let Some(msg) = wait_msg {
            pending.push(msg);
            while let Ok(more) = rx.try_recv() {
                pending.push(more);
            }
        }

        let mut should_exit = false;
        let now = Instant::now();
        let cx = Cx {
            now,
            dpi,
            area,
            text: &graphics.text,
        };
        for msg in pending {
            match msg {
                WorkerMsg::Shutdown => {
                    should_exit = true;
                    break;
                }
                WorkerMsg::SetConfig(config) => {
                    let _ = model.apply(SubtitleCommand::SetConfig(config), &cx);
                    dirty = true;
                }
                WorkerMsg::SetLayout {
                    width,
                    height,
                    anchor,
                    offset_y,
                } => {
                    if width > 1.0 && height > 1.0 {
                        layout_w = width;
                        layout_h = height;
                    }
                    let _ = model.apply(
                        SubtitleCommand::SetLayout {
                            width: layout_w,
                            height: layout_h,
                            anchor,
                            offset_y,
                        },
                        &cx,
                    );
                    dirty = true;
                }
                WorkerMsg::SetText { text, fade } => {
                    has_main_text = !text.trim().is_empty();
                    let _ = model.apply(SubtitleCommand::SetText { text, fade }, &cx);
                    dirty = true;
                }
                WorkerMsg::SetTranslation(text) => {
                    has_translation_text = !text.trim().is_empty();
                    let _ = model.apply(SubtitleCommand::SetTranslation(text), &cx);
                    dirty = true;
                }
                WorkerMsg::Show => {
                    let _ = model.apply(SubtitleCommand::Show, &cx);
                    dirty = true;
                }
                WorkerMsg::Clear => {
                    has_main_text = false;
                    has_translation_text = false;
                    last_empty_size = None;
                    let _ = model.apply(
                        SubtitleCommand::SetText {
                            text: String::new(),
                            fade: false,
                        },
                        &cx,
                    );
                    let _ = model.apply(SubtitleCommand::SetTranslation(String::new()), &cx);
                    let _ = model.apply(SubtitleCommand::Hide, &cx);
                    dirty = true;
                }
            }
        }
        if should_exit {
            // 退出前尽力发布一帧全透明画面再注销发送端，避免接收端残留最后一帧定格。
            for _ in 0..3 {
                match publisher.publish_frame(
                    &graphics,
                    dip_to_px(layout_w, dpi),
                    dip_to_px(layout_h, dpi),
                    dpi,
                    0.0,
                    None,
                ) {
                    Ok(PublishOutcome::Busy) => std::thread::sleep(ANIMATION_FRAME_INTERVAL),
                    _ => break,
                }
            }
            break;
        }

        let has_text = has_main_text || has_translation_text;
        if OverlayModel::<DWriteText>::wants_frames(&model, now) {
            let _ = model.on_frame(ANIMATION_FRAME_INTERVAL.as_secs_f32(), &cx);
            if has_text {
                dirty = true;
            }
        }

        if dirty {
            if publish_current(
                &mut publisher,
                &graphics,
                &mut model,
                dpi,
                area,
                layout_w,
                layout_h,
                has_text,
                &mut last_empty_size,
                &status,
            ) {
                dirty = false;
            }
        }
    }
    // `publisher` 在此处 drop：注销 SpoutSenderNames、关闭句柄并释放 D3D11/D2D1 资源。
}

fn dip_to_px(dip: f32, dpi: u32) -> u32 {
    let px = (dip * dpi as f32 / 96.0).round();
    (px.max(MIN_TEXTURE_DIM as f32) as u32).clamp(MIN_TEXTURE_DIM, MAX_TEXTURE_DIM)
}

/// 返回 `true` 表示本次提交已定稿（成功或不可重试错误），`false` 表示因锁忙需下一拍重试。
#[allow(clippy::too_many_arguments)]
fn publish_current(
    publisher: &mut SpoutPublisher,
    graphics: &SharedGraphics,
    model: &mut Subtitle<windows::Win32::Graphics::DirectWrite::IDWriteTextLayout>,
    dpi: u32,
    area: PxRect,
    layout_w: f32,
    layout_h: f32,
    has_text: bool,
    last_empty_size: &mut Option<(u32, u32)>,
    status: &Arc<Mutex<SpoutSubtitleStatus>>,
) -> bool {
    let now = Instant::now();
    let cx = Cx {
        now,
        dpi,
        area,
        text: &graphics.text,
    };
    let spec = model.prepare_frame(&cx);
    let (width_px, height_px) = match &spec {
        Some(frame) if frame.bounds.width > 0 && frame.bounds.height > 0 => (
            frame.bounds.width as u32,
            frame.bounds.height as u32,
        ),
        _ => (dip_to_px(layout_w, dpi), dip_to_px(layout_h, dpi)),
    };

    let will_draw_visible = matches!(&spec, Some(frame) if has_text && frame.alpha > 0.001);
    if !will_draw_visible && *last_empty_size == Some((width_px, height_px)) {
        return true;
    }

    let result = match spec {
        Some(frame) if has_text && frame.alpha > 0.001 => {
            let draw = |canvas: &mut D2dCanvas<'_>| {
                model.draw(canvas, now);
            };
            publisher.publish_frame(
                graphics,
                width_px,
                height_px,
                dpi,
                frame.alpha,
                Some(&draw),
            )
        }
        _ => publisher.publish_frame(graphics, width_px, height_px, dpi, 0.0, None),
    };

    match result {
        Ok(PublishOutcome::Published(w, h)) => {
            *last_empty_size = if will_draw_visible { None } else { Some((w, h)) };
            update_status(status, |s| {
                s.active = true;
                s.width = w;
                s.height = h;
                s.error = None;
            });
            true
        }
        Ok(PublishOutcome::Busy) => false,
        Err(error) => {
            *last_empty_size = None;
            eprintln!("[spout-subtitle] {error}");
            update_status(status, |s| {
                s.active = false;
                s.error = Some(error);
            });
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_texture_info_matches_spout2_abi() {
        assert_eq!(size_of::<SharedTextureInfo>(), 280);
        assert_eq!(offset_of!(SharedTextureInfo, share_handle), 0);
        assert_eq!(offset_of!(SharedTextureInfo, width), 4);
        assert_eq!(offset_of!(SharedTextureInfo, height), 8);
        assert_eq!(offset_of!(SharedTextureInfo, format), 12);
        assert_eq!(offset_of!(SharedTextureInfo, usage), 16);
        assert_eq!(offset_of!(SharedTextureInfo, description), 20);
        assert_eq!(offset_of!(SharedTextureInfo, partner_id), 276);
    }

    #[test]
    fn sender_set_round_trips_and_removes_entries_cleanly() {
        let max_senders = 8;
        let mut buf = vec![0u8; max_senders * SPOUT_MAX_NAME_LEN];
        let mut set = BTreeSet::new();
        set.insert("SayIt Live Captions".to_string());
        set.insert("OtherSender".to_string());
        write_sender_set(&set, &mut buf, max_senders);

        let loaded = read_sender_set(&buf, max_senders);
        assert_eq!(loaded, set);

        set.remove("SayIt Live Captions");
        write_sender_set(&set, &mut buf, max_senders);
        let after_remove = read_sender_set(&buf, max_senders);
        assert_eq!(after_remove.len(), 1);
        assert!(after_remove.contains("OtherSender"));
        assert!(!after_remove.contains("SayIt Live Captions"));
    }

    #[test]
    fn spout_ipc_registers_updates_and_unregisters_shared_memory() {
        let sender_name = format!("SayItTestSpout_{}", std::process::id());
        {
            let mut ipc = SpoutIpc::new(&sender_name).expect("create SpoutIpc");
            let fake_handle = HANDLE(0x1234_5678 as *mut c_void);
            ipc.register_or_update(1280, 180, fake_handle, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)
                .expect("register sender");

            // 校验 sender info 共享内存内容与 ABI 字段。
            let opened =
                SpoutSharedMem::open(&sender_name, size_of::<SharedTextureInfo>()).expect("open info");
            let guard = opened.lock().expect("lock info");
            let info = unsafe { *(guard.as_slice().as_ptr() as *const SharedTextureInfo) };
            assert_eq!(info.share_handle, 0x1234_5678);
            assert_eq!(info.width, 1280);
            assert_eq!(info.height, 180);
            assert_eq!(info.format, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32);
            assert_eq!(info.partner_id, SPOUT_PARTNER_ID_GPU_GLDX);
            drop(guard);

            // 校验全局发送端列表包含测试名称。
            let names = SpoutSharedMem::open(
                SPOUT_SENDER_NAMES_MAP,
                ipc.max_senders * SPOUT_MAX_NAME_LEN,
            )
            .expect("open names");
            let guard = names.lock().expect("lock names");
            let set = read_sender_set(guard.as_slice(), ipc.max_senders);
            assert!(set.contains(&sender_name));
            drop(guard);

            // 校验纹理访问锁与帧信号量递增正常工作。
            let locked = ipc.with_texture_lock(|| 42u32);
            assert_eq!(locked, Some(42));
        }

        // Drop 后必须从 SpoutSenderNames 注销干净。
        let max_senders = read_max_senders();
        if let Some(names) =
            SpoutSharedMem::open(SPOUT_SENDER_NAMES_MAP, max_senders * SPOUT_MAX_NAME_LEN)
        {
            if let Some(guard) = names.lock() {
                let set = read_sender_set(guard.as_slice(), max_senders);
                assert!(!set.contains(&sender_name));
            }
        }
    }

    #[test]
    fn spout_publisher_renders_subtitle_and_clears_to_transparent() {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_USAGE_STAGING,
        };

        let graphics = SharedGraphics::for_current_thread().expect("SharedGraphics");
        let sender_name = format!("SayItTestSpoutRender_{}", std::process::id());
        let mut publisher = SpoutPublisher::new(&sender_name).expect("SpoutPublisher");

        // 无硬件 GPU 的无头 CI 机器上优雅跳过硬件渲染断言。
        if SpoutGpu::create(&graphics.d2d).is_err() {
            return;
        }

        let dpi = 96;
        let area = PxRect::new(0, 0, 1920, 1080);
        let mut model = Subtitle::new(dpi, &Look::WINDOWS_LEGACY);
        let now = Instant::now();
        let cx = Cx {
            now,
            dpi,
            area,
            text: &graphics.text,
        };
        let cfg: SubtitleConfig = serde_json::from_value(serde_json::json!({
            "displayMode": "replace",
            "fontFamily": "Microsoft YaHei",
            "fontSize": 28,
            "lineCount": 1,
            "textColor": "#ffffff",
            "backgroundColor": "rgba(5, 7, 10, 0.72)",
            "rounded": 16,
            "width": 600,
            "windowWidth": 600,
            "windowHeight": 140,
            "anchor": "bottom",
            "offsetY": 40,
            "translationEnabled": true,
            "translationLayout": "bilingual",
            "translationOrder": "translationFirst"
        }))
        .unwrap();
        let _ = model.apply(SubtitleCommand::SetConfig(Box::new(cfg)), &cx);
        let _ = model.apply(
            SubtitleCommand::SetLayout {
                width: 600.0,
                height: 140.0,
                anchor: "bottom".into(),
                offset_y: 40.0,
            },
            &cx,
        );
        let _ = model.apply(
            SubtitleCommand::SetText {
                text: "你好，这是 Spout2 实时字幕测试".into(),
                fade: false,
            },
            &cx,
        );
        let _ = model.apply(
            SubtitleCommand::SetTranslation("Hello, this is a Spout2 subtitle test".into()),
            &cx,
        );
        let _ = model.apply(SubtitleCommand::Show, &cx);
        // Transition 方向变化后首帧只建立时钟基准（dt=0），第二帧推进到完全不透明。
        let _ = model.on_frame(0.016, &cx);
        let settled_now = now + Duration::from_secs(1);
        let settled_cx = Cx {
            now: settled_now,
            dpi,
            area,
            text: &graphics.text,
        };
        let _ = model.on_frame(1.0, &settled_cx);
        let frame = model.prepare_frame(&settled_cx).expect("visible frame");
        assert!(frame.alpha > 0.99, "expected settled alpha ~1.0, got {}", frame.alpha);
        let draw = |canvas: &mut D2dCanvas<'_>| model.draw(canvas, settled_now);
        let outcome = publisher
            .publish_frame(&graphics, 600, 140, dpi, frame.alpha, Some(&draw))
            .expect("publish visible frame");
        assert_eq!(outcome, PublishOutcome::Published(600, 140));

        let read_nonzero_alpha = |publisher: &SpoutPublisher| -> usize {
            let gpu = publisher.gpu.as_ref().unwrap();
            let tex = gpu.shared_texture.as_ref().unwrap();
            let desc = D3D11_TEXTURE2D_DESC {
                Width: gpu.tex_width,
                Height: gpu.tex_height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            unsafe {
                let mut staging = None;
                gpu.d3d.CreateTexture2D(&desc, None, Some(&mut staging)).unwrap();
                let staging = staging.unwrap();
                gpu.d3d_ctx.CopyResource(&staging, tex);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                gpu.d3d_ctx
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .unwrap();
                let mut count = 0usize;
                for y in 0..gpu.tex_height as usize {
                    let row = std::slice::from_raw_parts(
                        (mapped.pData as *const u8).add(y * mapped.RowPitch as usize),
                        gpu.tex_width as usize * 4,
                    );
                    for px in row.chunks_exact(4) {
                        if px[3] > 0 {
                            count += 1;
                        }
                    }
                }
                gpu.d3d_ctx.Unmap(&staging, 0);
                count
            }
        };

        let visible_pixels = read_nonzero_alpha(&publisher);
        assert!(visible_pixels > 1000, "visible subtitle should render pixels, got {visible_pixels}");

        // 清空帧必须完全透明（无残留文字和底框）。
        assert_eq!(
            publisher
                .publish_frame(&graphics, 600, 140, dpi, 0.0, None)
                .expect("publish cleared frame"),
            PublishOutcome::Published(600, 140)
        );
        assert_eq!(read_nonzero_alpha(&publisher), 0, "cleared frame must be fully transparent");
    }
}
