use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::OcrTextBlock;
use super::engine::build_engine_at;
pub(crate) use super::engine::{recognize_full_window, EngineState, DET_MAX_SIDE_LEN};

static MODEL_ROOT: OnceLock<PathBuf> = OnceLock::new();
const MAX_BLOCKS: usize = 120;

pub(crate) fn configure_resources(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    let root = app
        .path()
        .resource_dir()
        .map_err(|error| format!("定位内置 PP-OCR 资源失败：{error}"))?
        .join("resources/ocr");
    MODEL_ROOT
        .set(root)
        .map_err(|_| "内置 PP-OCR 资源目录已配置".to_string())
}

fn model_root() -> Result<PathBuf, String> {
    select_model_root(MODEL_ROOT.get().map(PathBuf::as_path), cfg!(test))
}

fn select_model_root(configured: Option<&Path>, test_fallback: bool) -> Result<PathBuf, String> {
    if let Some(root) = configured {
        return Ok(root.to_path_buf());
    }
    // cargo test 不运行 Tauri setup，只允许测试回落到仓库资源。
    if test_fallback {
        return Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/ocr"));
    }
    Err("内置 PP-OCR 资源目录尚未初始化".into())
}

pub(crate) fn build_engine() -> Result<EngineState, String> {
    let state = build_engine_at(&model_root()?)?;
    let init_ms = state.init_ms;
    crate::development_debug_log(
        "ppocr",
        format_args!("PP-OCR 模型加载完成：{init_ms} ms；引擎将在本次任务结束后释放"),
    );
    Ok(state)
}

fn finalize_blocks(mut blocks: Vec<OcrTextBlock>) -> Vec<OcrTextBlock> {
    blocks.sort_by(|left, right| {
        left.bounds
            .top
            .total_cmp(&right.bounds.top)
            .then_with(|| left.bounds.left.total_cmp(&right.bounds.left))
    });
    let mut seen = HashSet::new();
    blocks.retain(|block| seen.insert(block.text.to_lowercase()));
    blocks.truncate(MAX_BLOCKS);
    blocks
}

pub(crate) fn recognize_png(image_png: &[u8]) -> Result<Vec<OcrTextBlock>, String> {
    let image = image::load_from_memory(image_png)
        .map_err(|error| format!("解码 PP-OCR 图像失败：{error}"))?;
    let engine = build_engine()?;
    recognize_full_window(&engine.engine, &image).map(finalize_blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::engine::{verify_models, MODEL_FILES};

    #[test]
    fn configured_resources_take_priority_even_without_source_or_files() {
        let root = std::env::temp_dir()
            .join(uuid::Uuid::new_v4().to_string())
            .join("resources/ocr");
        assert!(!root.exists());
        for test_fallback in [false, true] {
            assert_eq!(
                select_model_root(Some(&root), test_fallback).unwrap(),
                root
            );
        }
    }

    #[test]
    fn only_tests_can_resolve_resources_without_tauri_setup() {
        assert!(select_model_root(None, false)
            .unwrap_err()
            .contains("尚未初始化"));
        assert_eq!(
            select_model_root(None, true).unwrap(),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/ocr")
        );
    }

    #[test]
    fn builtin_resources_match_compiled_checksums_and_recognize_fixture() {
        let root = model_root().unwrap();
        verify_models(&root).unwrap();
        let blocks = recognize_png(include_bytes!("../../tests/fixtures/ocr-window.png")).unwrap();
        assert!(blocks.iter().any(|block| {
            let text = block.text.to_lowercase();
            text.contains("ocr") || text.contains("tauri") || text.contains("测试")
        }));
    }

    #[test]
    fn builtin_resources_reject_missing_and_tampered_files() {
        let root = std::env::temp_dir().join(format!("sayit-builtin-ocr-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        assert!(build_engine_at(&root).err().unwrap().contains("文件缺失"));
        let source = model_root().unwrap();
        for &(name, _, _) in MODEL_FILES {
            std::fs::copy(source.join(name), root.join(name)).unwrap();
        }
        verify_models(&root).unwrap();
        let path = root.join(MODEL_FILES[0].0);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[0] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(build_engine_at(&root)
            .err()
            .unwrap()
            .contains("完整性校验失败"));
        bytes.pop();
        std::fs::write(&path, &bytes).unwrap();
        assert!(build_engine_at(&root)
            .err()
            .unwrap()
            .contains("完整性校验失败"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
