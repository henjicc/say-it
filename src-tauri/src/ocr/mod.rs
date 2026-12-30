//! OCR 共享数据结构与内置 OCR 引擎。
//!
//! 上提到顶层模块的原因：`providers`（OCR 能力工厂）与 `active_app_context`
//! （场景感知截图流水线）都需要这些类型，而 `providers` 不应反向依赖上层
//! 业务模块。归一化坐标（0~1）保证输出与截图分辨率解耦。

mod types;
pub(crate) use types::*;
#[cfg(any(windows, target_os = "macos"))]
mod engine;

#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) mod ppocr;
