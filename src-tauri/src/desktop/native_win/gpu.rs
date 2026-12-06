//! Direct3D 11 + Direct2D 1.1 + DirectComposition GPU 硬件合成表面。
//!
//! 用于整窗填满卡片、无需外围透明像素点击穿透的原生窗口（如智能助手回答卡片）：
//! 通过 `WS_EX_NOREDIRECTIONBITMAP` + `DXGI_ALPHA_MODE_PREMULTIPLIED` 翻转链直接向 DWM
//! 提交预乘透明纹理，并将整窗淡入淡出交由 `IDCompositionEffectGroup::SetOpacity` 在 GPU
//! 合成阶段完成，避免软件 DIB 光栅化与 CPU 位图拷贝。

use super::d2d::BlurScratch;
use super::{rgba, RECREATE_TARGET};
use windows::core::{IUnknown, Interface, HRESULT};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory, ID2D1Factory1, ID2D1Image,
    ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionEffectGroup, IDCompositionTarget,
    IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIDevice3, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWNOACTIVATE,
};

const DXGI_ERROR_DEVICE_REMOVED: HRESULT = HRESULT(0x887A0005u32 as i32);
const DXGI_ERROR_DEVICE_RESET: HRESULT = HRESULT(0x887A0007u32 as i32);

struct GpuDevice {
    // 声明顺序即析构顺序：先释放 DirectComposition 与 D2D 子对象，最后释放 D3D11 设备。
    effect_group: IDCompositionEffectGroup,
    visual: IDCompositionVisual,
    _dcomp_target: IDCompositionTarget,
    dcomp: IDCompositionDevice,
    tint_brushes: Vec<ID2D1SolidColorBrush>,
    brush: ID2D1SolidColorBrush,
    dc: ID2D1DeviceContext,
    _d2d_device: ID2D1Device,
    dxgi_factory: IDXGIFactory2,
    dxgi_device: IDXGIDevice,
    _d3d: ID3D11Device,
}

impl GpuDevice {
    fn trim(&self) {
        if let Ok(dxgi3) = self.dxgi_device.cast::<IDXGIDevice3>() {
            unsafe {
                dxgi3.Trim();
            }
        }
    }

    fn create(hwnd: HWND, d2d: &ID2D1Factory) -> Result<Self, String> {
        unsafe {
            let mut d3d = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )
            .map_err(|e| format!("创建 D3D11 硬件设备失败：{e}"))?;
            let d3d = d3d.ok_or_else(|| "D3D11CreateDevice 未返回设备".to_string())?;
            let dxgi_device: IDXGIDevice = d3d
                .cast()
                .map_err(|e| format!("查询 IDXGIDevice 失败：{e}"))?;
            let adapter: IDXGIAdapter = dxgi_device
                .GetAdapter()
                .map_err(|e| format!("获取 DXGI 适配器失败：{e}"))?;
            let dxgi_factory: IDXGIFactory2 = adapter
                .GetParent()
                .map_err(|e| format!("获取 IDXGIFactory2 失败：{e}"))?;
            let factory1: ID2D1Factory1 = d2d
                .cast()
                .map_err(|e| format!("查询 ID2D1Factory1 失败：{e}"))?;
            let d2d_device: ID2D1Device = factory1
                .CreateDevice(&dxgi_device)
                .map_err(|e| format!("创建 D2D GPU 设备失败：{e}"))?;
            let dc: ID2D1DeviceContext = d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| format!("创建 D2D DeviceContext 失败：{e}"))?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = dc
                .CreateSolidColorBrush(&rgba(0.0, 0.0, 0.0, 0.0), None)
                .map_err(|e| format!("创建 GPU 画刷失败：{e}"))?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)
                .map_err(|e| format!("创建 DirectComposition 设备失败：{e}"))?;
            let dcomp_target = dcomp
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|e| format!("绑定 DirectComposition 窗口目标失败：{e}"))?;
            let visual = dcomp
                .CreateVisual()
                .map_err(|e| format!("创建 DirectComposition Visual 失败：{e}"))?;
            let effect_group = dcomp
                .CreateEffectGroup()
                .map_err(|e| format!("创建 DirectComposition EffectGroup 失败：{e}"))?;
            visual
                .SetEffect(&effect_group)
                .map_err(|e| format!("绑定 EffectGroup 失败：{e}"))?;
            dcomp_target
                .SetRoot(&visual)
                .map_err(|e| format!("设置 DirectComposition 根节点失败：{e}"))?;
            Ok(Self {
                effect_group,
                visual,
                _dcomp_target: dcomp_target,
                dcomp,
                tint_brushes: Vec::new(),
                brush,
                dc,
                _d2d_device: d2d_device,
                dxgi_factory,
                dxgi_device,
                _d3d: d3d,
            })
        }
    }
}

struct GpuSwapChain {
    swap_chain: IDXGISwapChain1,
    bitmap: ID2D1Bitmap1,
    width: i32,
    height: i32,
}

pub(crate) struct GpuSurface {
    hwnd: HWND,
    gpu: Option<GpuDevice>,
    chain: Option<GpuSwapChain>,
    shown: bool,
    last_bounds: Option<(i32, i32, i32, i32)>,
    last_alpha: Option<u8>,
}

impl GpuSurface {
    pub(crate) fn new(hwnd: HWND, d2d: &ID2D1Factory) -> Result<Self, String> {
        let gpu = GpuDevice::create(hwnd, d2d)?;
        Ok(Self {
            hwnd,
            gpu: Some(gpu),
            chain: None,
            shown: false,
            last_bounds: None,
            last_alpha: None,
        })
    }

    pub(crate) fn mark_hidden(&mut self) {
        self.shown = false;
        self.last_bounds = None;
        self.last_alpha = None;
        // 隐藏后立即解绑并释放双缓冲 DXGI 交换链（释放数 MB 显存/内存），保留 GPU 设备以便毫秒级复现。
        self.discard_dib();
    }

    pub(crate) fn invalidate_bounds(&mut self) {
        self.last_bounds = None;
    }

    pub(crate) fn discard_dib(&mut self) {
        if let Some(gpu) = &self.gpu {
            unsafe {
                gpu.dc.SetTarget(None::<&ID2D1Image>);
                let _ = gpu.visual.SetContent(None::<&IUnknown>);
                let _ = gpu.dcomp.Commit();
            }
        }
        self.chain = None;
    }

    fn reset_device(&mut self) {
        self.discard_dib();
        if let Some(gpu) = &self.gpu {
            gpu.trim();
        }
        self.gpu = None;
    }

    /// 闲置裁剪：窗口隐藏时整套释放 D3D11/D2D/DirectComposition 设备以归还显存与驱动私内存；
    /// 窗口可见且静止时调用 `IDXGIDevice3::Trim` 通知驱动收缩暂存缓冲。
    pub(crate) fn trim_idle(&mut self) -> bool {
        if !self.shown {
            if self.gpu.is_some() || self.chain.is_some() {
                self.reset_device();
                return true;
            }
            return false;
        }
        if let Some(gpu) = &self.gpu {
            gpu.trim();
        }
        false
    }

    fn ensure_chain(
        gpu: &GpuDevice,
        chain: &mut Option<GpuSwapChain>,
        width: i32,
        height: i32,
        dpi: u32,
    ) -> Result<(), String> {
        let w = width.max(1);
        let h = height.max(1);
        if let Some(existing) = chain.as_ref() {
            if existing.width == w && existing.height == h {
                return Ok(());
            }
        }
        unsafe {
            gpu.dc.SetTarget(None::<&ID2D1Image>);
        }
        let resized = if let Some(existing) = chain.take() {
            let swap_chain = existing.swap_chain;
            drop(existing.bitmap);
            unsafe {
                swap_chain
                    .ResizeBuffers(
                        2,
                        w as u32,
                        h as u32,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_SWAP_CHAIN_FLAG(0),
                    )
                    .ok()
                    .map(|()| swap_chain)
            }
        } else {
            None
        };
        let swap_chain = match resized {
            Some(sc) => sc,
            None => {
                let desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: w as u32,
                    Height: h as u32,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    Stereo: false.into(),
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    Flags: 0,
                };
                let sc = unsafe {
                    gpu.dxgi_factory
                        .CreateSwapChainForComposition(&gpu._d3d, &desc, None)
                }
                .map_err(|e| format!("创建合成交换链失败：{e}"))?;
                unsafe {
                    gpu.visual
                        .SetContent(&sc)
                        .map_err(|e| format!("绑定交换链到 Visual 失败：{e}"))?;
                }
                sc
            }
        };
        let surface: IDXGISurface = unsafe { swap_chain.GetBuffer(0) }
            .map_err(|e| format!("获取交换链后台缓冲失败：{e}"))?;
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
        let bitmap = unsafe { gpu.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props)) }
            .map_err(|e| format!("创建 D2D DXGI 渲染位图失败：{e}"))?;
        unsafe {
            gpu.dc.SetTarget(&bitmap);
        }
        *chain = Some(GpuSwapChain {
            swap_chain,
            bitmap,
            width: w,
            height: h,
        });
        Ok(())
    }

    pub(crate) fn draw_frame(
        &mut self,
        d2d: &ID2D1Factory,
        blur_scratch: &mut Option<BlurScratch>,
        dpi: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        constant_alpha: u8,
        log_tag: &str,
        draw: impl FnOnce(
            &ID2D1RenderTarget,
            &ID2D1SolidColorBrush,
            &mut Vec<ID2D1SolidColorBrush>,
            &mut Option<BlurScratch>,
        ),
    ) -> Option<GpuPresentation> {
        if self.gpu.is_none() {
            match GpuDevice::create(self.hwnd, d2d) {
                Ok(gpu) => self.gpu = Some(gpu),
                Err(error) => {
                    eprintln!("[{log_tag}] 重建 GPU 设备失败：{error}");
                    return None;
                }
            }
        }
        let gpu = self.gpu.as_mut()?;
        if let Err(error) = Self::ensure_chain(gpu, &mut self.chain, width, height, dpi) {
            eprintln!("[{log_tag}] {error}");
            self.reset_device();
            return None;
        }
        let chain = self.chain.as_ref()?;
        let render_target: ID2D1RenderTarget = gpu.dc.cast().ok()?;
        unsafe {
            gpu.dc.SetDpi(dpi as f32, dpi as f32);
            gpu.dc.BeginDraw();
            gpu.dc.SetTransform(&Matrix3x2::identity());
            gpu.dc.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
            draw(
                &render_target,
                &gpu.brush,
                &mut gpu.tint_brushes,
                blur_scratch,
            );
            match gpu.dc.EndDraw(None, None) {
                Ok(()) => {}
                Err(error)
                    if error.code() == RECREATE_TARGET
                        || error.code() == DXGI_ERROR_DEVICE_REMOVED
                        || error.code() == DXGI_ERROR_DEVICE_RESET =>
                {
                    self.reset_device();
                    return None;
                }
                Err(error) => {
                    eprintln!("[{log_tag}] GPU EndDraw 失败：{error}");
                    return None;
                }
            }
            let hr = chain.swap_chain.Present(0, DXGI_PRESENT(0));
            if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                self.reset_device();
                return None;
            }
            if hr.is_err() {
                eprintln!("[{log_tag}] GPU Present 失败：{hr:?}");
                return None;
            }
        }
        Some(self.make_presentation(x, y, width, height, constant_alpha, true)?)
    }

    /// 画面内容未变化时直接复用已有交换链，仅更新窗口位置和 GPU 合成不透明度。
    pub(crate) fn present_cached(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        constant_alpha: u8,
    ) -> Option<GpuPresentation> {
        let chain = self.chain.as_ref()?;
        if chain.width != width.max(1) || chain.height != height.max(1) {
            return None;
        }
        self.make_presentation(x, y, width, height, constant_alpha, false)
    }

    fn make_presentation(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        constant_alpha: u8,
        need_commit: bool,
    ) -> Option<GpuPresentation> {
        let gpu = self.gpu.as_ref()?;
        let bounds = (x, y, width, height);
        let bounds_changed = self.last_bounds != Some(bounds);
        self.last_bounds = Some(bounds);
        let alpha_changed = self.last_alpha != Some(constant_alpha);
        self.last_alpha = Some(constant_alpha);
        let show = !self.shown;
        self.shown = true;
        Some(GpuPresentation {
            hwnd: self.hwnd,
            dcomp: gpu.dcomp.clone(),
            effect_group: gpu.effect_group.clone(),
            x,
            y,
            width,
            height,
            alpha: constant_alpha as f32 / 255.0,
            alpha_changed: alpha_changed || show,
            need_commit: need_commit || alpha_changed || show,
            show,
            bounds_changed,
        })
    }
}

pub(crate) struct GpuPresentation {
    hwnd: HWND,
    dcomp: IDCompositionDevice,
    effect_group: IDCompositionEffectGroup,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    alpha: f32,
    alpha_changed: bool,
    need_commit: bool,
    show: bool,
    bounds_changed: bool,
}

impl GpuPresentation {
    pub(crate) fn present(self, log_tag: &str) {
        unsafe {
            if self.bounds_changed || self.show {
                let (insert_after, flags) = if self.show {
                    (HWND_TOPMOST, SWP_NOACTIVATE)
                } else {
                    (HWND::default(), SWP_NOACTIVATE | SWP_NOZORDER)
                };
                let _ = SetWindowPos(
                    self.hwnd,
                    insert_after,
                    self.x,
                    self.y,
                    self.width,
                    self.height,
                    flags,
                );
            }
            if self.show {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            if self.alpha_changed {
                if let Err(error) = self.effect_group.SetOpacity2(self.alpha) {
                    eprintln!("[{log_tag}] 设置 GPU 透明度失败：{error}");
                    return;
                }
            }
            if self.need_commit {
                if let Err(error) = self.dcomp.Commit() {
                    eprintln!("[{log_tag}] 提交 DirectComposition 帧失败：{error}");
                }
            }
        }
    }
}
