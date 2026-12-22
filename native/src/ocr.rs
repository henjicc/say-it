#[path = "../../src-tauri/src/ocr/types.rs"]
mod types;
#[cfg(test)]
pub(crate) use types::NormalizedRegion;
pub(crate) use types::OcrTextBlock;
#[path = "../../src-tauri/src/ocr/engine.rs"]
mod engine;

pub(crate) const LABEL: &str = "PP-OCRv6 Tiny（内置）";

fn resources() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().map_err(|_| "无法定位内置文字识别模型")?;
    let root = exe
        .parent()
        .ok_or("无法定位内置文字识别模型")?
        .join("resources/ocr");
    #[cfg(debug_assertions)]
    if !root.is_dir() {
        return Ok(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src-tauri/resources/ocr")
        );
    }
    Ok(root)
}

pub(crate) fn verify() -> Result<(), String> {
    engine::verify_models(&resources()?)
        .map_err(|_| "内置文字识别模型缺失或损坏，请重新安装应用。".into())
}

pub(crate) fn recognize(image: &image::DynamicImage) -> Result<Vec<OcrTextBlock>, String> {
    let model = engine::build_engine_at(&resources()?)?;
    engine::recognize_full_window(&model.engine, image)
}
