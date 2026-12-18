#[path = "../../src-tauri/src/ocr/types.rs"]
mod types;
#[cfg(test)]
pub(crate) use types::NormalizedRegion;
pub(crate) use types::OcrTextBlock;
#[path = "../../src-tauri/src/ocr/engine.rs"]
pub mod engine;
