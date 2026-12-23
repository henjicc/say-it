#[path = "../../src-tauri/src/ocr/types.rs"]
mod types;
pub(crate) use types::NormalizedRegion;
pub(crate) use types::OcrTextBlock;
#[cfg(target_os = "macos")]
pub(crate) use types::normalize_text;
#[cfg(windows)]
#[path = "../../src-tauri/src/ocr/engine.rs"]
mod engine;
#[cfg(target_os = "macos")]
#[path = "../../src-tauri/src/ocr/macos.rs"]
mod macos_ocr;

#[cfg(windows)]
pub(crate) const LABEL: &str = "PP-OCRv6 Tiny（内置）";
#[cfg(not(windows))]
pub(crate) const LABEL: &str = "Apple Vision（系统内置）";

#[cfg(windows)]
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
    #[cfg(windows)]
    {
        engine::verify_models(&resources()?)
            .map_err(|_| "内置文字识别模型缺失或损坏，请重新安装应用。".into())
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

#[cfg(windows)]
static CACHED_ENGINE: std::sync::OnceLock<
    std::sync::Mutex<Option<(std::path::PathBuf, engine::EngineState)>>,
> = std::sync::OnceLock::new();

#[cfg(windows)]
pub(crate) fn recognize(image: &image::DynamicImage) -> Result<Vec<OcrTextBlock>, String> {
    let (blocks, _, _) = recognize_timed(image)?;
    Ok(blocks)
}

#[cfg(windows)]
pub(crate) fn recognize_timed(
    image: &image::DynamicImage,
) -> Result<(Vec<OcrTextBlock>, u128, u128), String> {
    let root = resources()?;
    let mut guard = CACHED_ENGINE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .map_err(|_| "OCR 引擎锁已损坏".to_owned())?;
    let init_ms = if guard.as_ref().is_some_and(|(p, _)| p == &root) {
        0u128
    } else {
        let model = engine::build_engine_at(&root)?;
        let ms = model.init_ms as u128;
        *guard = Some((root, model));
        ms
    };
    let state = &guard.as_ref().expect("cached ocr engine").1;
    let ocr_start = std::time::Instant::now();
    let blocks = engine::recognize_full_window(&state.engine, image)?;
    let ocr_ms = ocr_start.elapsed().as_millis();
    Ok((blocks, init_ms, ocr_ms))
}

#[cfg(target_os = "macos")]
pub(crate) fn recognize_png(png: &[u8]) -> Result<Vec<OcrTextBlock>, String> {
    macos_ocr::recognize_png(png)
}

#[cfg(target_os = "macos")]
pub(crate) fn recognize_png_timed(
    png: &[u8],
) -> Result<(Vec<OcrTextBlock>, u128, u128), String> {
    let ocr_start = std::time::Instant::now();
    let blocks = macos_ocr::recognize_png(png)?;
    Ok((blocks, 0, ocr_start.elapsed().as_millis()))
}

#[cfg(target_os = "macos")]
pub(crate) fn recognize(image: &image::DynamicImage) -> Result<Vec<OcrTextBlock>, String> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|e| format!("编码 OCR 图像失败：{e}"))?;
    macos_ocr::recognize_png(&bytes.into_inner())
}
