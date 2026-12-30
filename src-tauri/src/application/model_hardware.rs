/// 这台电脑跑本地模型的条件。界面据此提示某个本地模型合不合适，只是参考，不拦着用户用。
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HardwareSummary {
    /// 独立显存最大的那块显卡；没有读到时为空。
    pub(crate) gpu_name: Option<String>,
    /// 显卡可用的内存。统一内存的 Mac 上是系统建议给显卡常驻的上限，不是独立显存。
    pub(crate) gpu_memory_mb: u64,
    /// 显卡现在还能用的内存（此刻的读数，随其他程序的占用变化）；读不到为 0。
    pub(crate) gpu_available_mb: u64,
    pub(crate) memory_mb: u64,
    /// 系统现在还能给新程序的内存（此刻的读数）；读不到为 0。
    pub(crate) memory_available_mb: u64,
    /// 显卡与处理器共用内存（Apple 芯片）。
    pub(crate) unified_memory: bool,
}

/// 包含「读不到（None）」与「真实剩余 0 MB（Some(0)）」区分的硬件探针结果，供弹性驻留托管做准确压力判定。
#[derive(Clone, Debug, Default)]
pub(crate) struct HardwareProbe {
    pub(crate) summary: HardwareSummary,
    pub(crate) gpu_available_mb: Option<u64>,
    pub(crate) memory_available_mb: Option<u64>,
}

/// 显卡的本地显存现在还剩多少：系统给本进程的预算减去所有程序已占用的部分。
#[cfg(windows)]
fn free_video_memory_mb(adapter: &windows::Win32::Graphics::Dxgi::IDXGIAdapter1) -> Option<u64> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::{
        IDXGIAdapter3, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
    };

    let adapter = adapter.cast::<IDXGIAdapter3>().ok()?;
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
    Some(info.Budget.saturating_sub(info.CurrentUsage) / (1024 * 1024))
}

#[cfg(windows)]
fn hardware_probe() -> HardwareProbe {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut summary = HardwareSummary::default();
    let mut gpu_available_mb = None;
    let mut memory_available_mb = None;
    let mut memory = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() {
        summary.memory_mb = memory.ullTotalPhys / (1024 * 1024);
        let avail = memory.ullAvailPhys / (1024 * 1024);
        summary.memory_available_mb = avail;
        memory_available_mb = Some(avail);
    }
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return HardwareProbe {
            summary,
            gpu_available_mb,
            memory_available_mb,
        };
    };
    let adapters = (0..).map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok());
    for (adapter, description) in adapters
        .filter_map(|adapter| unsafe { adapter.GetDesc1() }.ok().map(|description| (adapter, description)))
    {
        let dedicated_mb = description.DedicatedVideoMemory as u64 / (1024 * 1024);
        let software = description.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
        if software || dedicated_mb <= summary.gpu_memory_mb {
            continue;
        }
        let name = String::from_utf16_lossy(&description.Description);
        summary.gpu_name = Some(name.trim_end_matches(char::from(0)).trim().to_string());
        summary.gpu_memory_mb = dedicated_mb;
        gpu_available_mb = free_video_memory_mb(&adapter);
        summary.gpu_available_mb = gpu_available_mb.unwrap_or(0);
    }
    HardwareProbe {
        summary,
        gpu_available_mb,
        memory_available_mb,
    }
}
