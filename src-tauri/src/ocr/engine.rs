use image::DynamicImage;
use ocr_rs::{DetOptions, MemoryMode, OcrEngine, OcrEngineConfig};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime};

use super::types::{normalize_text, NormalizedRegion, OcrTextBlock};
type VerifiedStamp = (PathBuf, [(u64, Option<SystemTime>); 3]);
static VERIFIED_MODELS: OnceLock<Mutex<Option<VerifiedStamp>>> = OnceLock::new();
pub(super) const MODEL_FILES: &[(&str, u64, &str)] = &[
    (
        "PP-OCRv6_tiny_det.mnn",
        901_896,
        "7fab7b858f136bc93a760bdca66aaf25f0ff10accabb31e6ef853a897fb9cfec",
    ),
    (
        "PP-OCRv6_tiny_rec.mnn",
        2_251_616,
        "0a43c3c979a98b905f5e84913209998f510189419b5a5d4152bbb01ce8d17a93",
    ),
    (
        "ppocr_keys_v6_tiny.txt",
        27_156,
        "c5cbe34ef40c29c4df07ed012bf96569cb69a2d2a01a07027e9f13cb832bd9cd",
    ),
];

fn current_model_stamp(root: &Path) -> Option<VerifiedStamp> {
    let mut stamps = [(0u64, None); 3];
    for (idx, &(name, size, _)) in MODEL_FILES.iter().enumerate() {
        let meta = std::fs::metadata(root.join(name)).ok()?;
        if meta.len() != size {
            return None;
        }
        stamps[idx] = (meta.len(), meta.modified().ok());
    }
    Some((root.to_path_buf(), stamps))
}

pub(super) fn verify_models(root: &Path) -> Result<(), String> {
    let stamp = current_model_stamp(root);
    if let Some(ref current) = stamp {
        if VERIFIED_MODELS
            .get_or_init(|| Mutex::new(None))
            .lock()
            .ok()
            .is_some_and(|cached| cached.as_ref() == Some(current))
        {
            return Ok(());
        }
    }
    for &(name, size, sha256) in MODEL_FILES {
        let path = root.join(name);
        let bytes = std::fs::read(&path).map_err(|error| {
            format!(
                "内置 PP-OCR 文件缺失或无法读取：{}：{error}；请重新安装应用",
                path.display()
            )
        })?;
        let actual: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if bytes.len() as u64 != size || actual != sha256 {
            return Err(format!(
                "内置 PP-OCR 文件完整性校验失败：{}；请重新安装应用",
                path.display()
            ));
        }
    }
    if let Some(current) = stamp {
        if let Ok(mut cached) = VERIFIED_MODELS.get_or_init(|| Mutex::new(None)).lock() {
            *cached = Some(current);
        }
    }
    Ok(())
}

pub(crate) const DET_MAX_SIDE_LEN: u32 = 960;
const MAX_RECOGNIZED_REGIONS: usize = 96;

pub(crate) struct EngineState {
    pub(crate) engine: OcrEngine,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub(crate) init_ms: u64,
}

pub(crate) fn build_engine_at(root: &Path) -> Result<EngineState, String> {
    let started = Instant::now();
    verify_models(root)?;
    let det = root.join(MODEL_FILES[0].0);
    let rec = root.join(MODEL_FILES[1].0);
    let charset = root.join(MODEL_FILES[2].0);
    let config = OcrEngineConfig::new()
        .with_threads(3)
        .with_memory_mode(MemoryMode::Collect)
        .with_parallel(false)
        .with_min_result_confidence(0.45)
        .with_det_options(
            DetOptions::default()
                .with_max_side_len(DET_MAX_SIDE_LEN)
                .with_box_threshold(0.4)
                .with_score_threshold(0.25),
        );
    let engine = OcrEngine::new(det, rec, charset, Some(config))
        .map_err(|error| format!("初始化 PP-OCRv6 tiny 失败：{error}"))?;
    let init_ms = started.elapsed().as_millis() as u64;
    Ok(EngineState { engine, init_ms })
}

pub(crate) fn recognize_full_window(
    engine: &OcrEngine,
    image: &DynamicImage,
) -> Result<Vec<OcrTextBlock>, String> {
    let width = image.width().max(1) as f32;
    let height = image.height().max(1) as f32;
    let results = engine
        .recognize_limited(image, MAX_RECOGNIZED_REGIONS)
        .map_err(|error| format!("OCR 识别失败：{error}"))?;

    Ok(results
        .into_iter()
        .filter_map(|result| {
            let text = normalize_text(&result.text);
            if text.is_empty() {
                return None;
            }
            let rect = result.bbox.rect;
            Some(OcrTextBlock {
                text,
                confidence: if result.confidence.is_finite() {
                    result.confidence
                } else {
                    0.0
                },
                bounds: NormalizedRegion {
                    left: rect.left().max(0) as f32 / width,
                    top: rect.top().max(0) as f32 / height,
                    right: (rect.left().max(0) as f32 + rect.width() as f32) / width,
                    bottom: (rect.top().max(0) as f32 + rect.height() as f32) / height,
                }
                .clamped(),
            })
        })
        .collect())
}
