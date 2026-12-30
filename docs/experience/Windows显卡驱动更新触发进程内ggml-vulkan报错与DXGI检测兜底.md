# Windows 显卡驱动更新触发进程内 ggml-vulkan OOM 报错与 DXGI 兜底

## 症状

Windows 下应用保持打开时更新显卡驱动（如 NVIDIA 驱动在线升级），界面本身（D3D11/D2D1）正常重建存活，但随后触发本地听写或后台模型冷却恢复预热时，系统弹出或日志记录：

`NVIDIA OpenGL Driver: The NVIDIA OpenGL driver has encountered an out of memory error.`

且后续本地语音识别持续报错，直至重启应用。

## 根因

1. **进程内 `ggml-vulkan.dll` 与旧 ICD 强绑定**：`transcribe-cpp` 在主进程内加载 `ggml-vulkan.dll` → `vulkan-1.dll` → NVIDIA 的 `nvoglv64.dll`（Windows 上 NVIDIA 的 Vulkan ICD 打包在该 DLL 中，事件日志源名为 `NVIDIA OpenGL Driver`）。`ggml-vulkan` 使用进程级静态单例 `vk_instance` / `VkDevice`，无重建 API；驱动更新后 D3D11 可切到新驱动 DLL，但进程内 `nvoglv64.dll` 仍停留在旧版驱动目录，其已创建的 `VkDevice` 全部失效。
2. **析构旧 GPU 会话同样危险**：`ggml_vk_cleanup` 在销毁上下文前调用 `ggml_vk_synchronize` / `vkWaitForFences`，在已失效的 `VkDevice` 上调用会抛出 `vk::DeviceLostError` 或触发驱动 OOM 报错。
3. **DXGI 显存监控未检测工厂失效**：原先仅在启动时创建一次 `IDXGIFactory1` 与 `IDXGIAdapter3` 订阅，未轮询 `IDXGIFactory1::IsCurrent()`，显卡驱动更新后既无法感知重置，也会永久丢失后续显存预算事件。

## 正确做法

1. **精准区分驱动更新与普通显示变更**：在 DXGI 监控线程与推理前快路径检查 `IDXGIFactory1::IsCurrent()`；仅当工厂失效时重建工厂并重新枚举主独显的 `(AdapterLuid, CheckInterfaceSupport(IID_IDXGIDevice))`。普通显示器插拔/分辨率变化时 LUID 与驱动版本不变，仅刷新事件订阅而不误熔断；LUID 或驱动版本变化、或独显短暂消失则判定为驱动重置。
2. **熔断旧进程内 Vulkan 并安全降级 CPU**：
   - 仅当本进程确实初始化过 `transcribe-cpp` 后端时才置位失效标志（未使用过本地 GGUF 模型的会话在驱动更新后仍可直接加载新驱动 GPU）。
   - 用 `ManuallyDrop<Session>` 包裹会话，在 `on_gpu && is_gpu_invalidated()` 时跳过对失效 `nvoglv64.dll` 的析构调用（WDDM 重启驱动时已由内核回收全部旧显存）。
   - `create_recognizer` 与 `recognize` 推理前/失败兜底均自动就地切换 `Backend::Cpu`，保证听写不报错、不弹 NVIDIA OOM 窗，并仅提示一次「重启应用可恢复 GPU 加速」。
3. **回收独立子进程**：`llm-engine` 为独立子进程，在 `DriverReset` 及独显重新上线（`Appeared`）时主动回收，重启后直接加载新驱动恢复 GPU 加速。
