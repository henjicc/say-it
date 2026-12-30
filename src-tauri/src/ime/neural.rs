//! 水杉第二代模型按机器实测速度选档。权重由引擎共享，组字缓存按会话隔离。
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use msime_engine::ordering::{
    apply_order, engine_seated_correction, opening_particle_pick, rerank_pick,
    runner_up_order_pinned, CandidateScorer, OrderRow, OrderRowSource, StaticEvidence,
};
use msime_engine::{LocalInputMode, Session, SessionSnapshot};
use msime_onnx_rerank::{OnnxScorer, SharedOnnxScorer};

use super::dictionary;

pub struct Model {
    pub tier: &'static str,
    scorer: Arc<Mutex<OnnxScorer>>,
}

impl Model {
    #[cfg(not(sayit_sdk_host))]
    pub(super) async fn prepare(
        app: &tauri::AppHandle,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Self, String> {
        crate::application::data_root::ensure_writable(app)?;
        let root = crate::application::data_root::data_root(app)?;
        Self::prepare_in(&root, cancel).await
    }

    pub async fn prepare_in(
        root: &Path,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Self, String> {
        let pack = dictionary::load_ime_pack_manifest()?.components.rerank;
        let dir = dictionary::default_ime_dirs(root)?
            .models_dir
            .join(pack.version.ok_or("水杉模型缺少版本")?);
        let mut errors = Vec::new();
        for (tier, budget_ms) in [("8x448", 10.0), ("6x256", 15.0)] {
            let prefix = format!("rerank-{tier}.");
            let files = ["model.json", "vocab.json", "ort"].map(|suffix| {
                let name = format!("{prefix}{suffix}");
                pack.files
                    .iter()
                    .find(|f| f.filename == name)
                    .cloned()
                    .ok_or_else(|| format!("水杉模型清单缺少 {name}"))
            });
            let files = files.into_iter().collect::<Result<Vec<_>, _>>()?;
            let path = dir.clone();
            let result = async {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err("已取消水杉模型下载".to_string()),
                    result = dictionary::ensure_component_files(&path, &files, |_| {}) => result?,
                }
                tokio::task::spawn_blocking(move || Self::load(&path, tier, budget_ms))
                    .await
                    .map_err(|e| format!("水杉模型初始化失败：{e}"))?
            }
            .await;
            match result {
                Ok(model) => return Ok(model),
                Err(error) => errors.push(format!("{tier} {error}")),
            }
        }
        Err(errors.join(" / "))
    }

    pub(super) fn load(dir: &Path, tier: &'static str, budget_ms: f64) -> Result<Self, String> {
        static RUNTIME: OnceLock<Result<(), String>> = OnceLock::new();
        RUNTIME
            .get_or_init(|| {
                let dll = std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .with_file_name("onnxruntime.dll");
                // 这里只锁定 DLL 位置，唯一的 Environment 由水杉创建并持有。
                let _ = ort::init_from(dll).map_err(|e| format!("ONNX Runtime 加载失败：{e}"))?;
                Ok(())
            })
            .clone()?;
        let file = |suffix: &str| dir.join(format!("rerank-{tier}.{suffix}"));
        let json = |suffix: &str| std::fs::read_to_string(file(suffix)).map_err(|e| e.to_string());
        let mut scorer = OnnxScorer::load_file(
            &file("ort"),
            &json("model.json")?,
            &json("vocab.json")?,
            2,
            true,
        )
        .map_err(|e| format!("加载失败：{e}"))?;
        let ms = scorer.calibrate_for_keystroke_budget(budget_ms);
        if !ms.is_finite() || ms > budget_ms {
            return Err(format!("逐键校准超时（{ms:.1} ms）"));
        }
        crate::application::diagnostics::event(
            "info",
            "ime.msime.neuralReady",
            serde_json::json!({"tier":tier,"calibrationMs":ms}),
        );
        Ok(Self {
            tier,
            scorer: Arc::new(Mutex::new(scorer)),
        })
    }

    pub(super) fn attach(&self, engine: &mut Session) -> Ranking {
        let scorer = SharedOnnxScorer::new(self.scorer.clone());
        engine.set_sentence_pool(scorer.sentence_pool());
        engine.set_sentence_scorer(scorer.sentence_scorer());
        Ranking {
            scorer,
            context: String::new(),
        }
    }
}

pub(super) struct Ranking {
    scorer: SharedOnnxScorer,
    context: String,
}

impl Ranking {
    pub(super) fn set_context(&mut self, engine: &mut Session, context: &str) {
        if self.context != context {
            self.context = context.to_owned();
            engine.set_rescoring_context(context);
            self.scorer.context_changed(context);
        }
    }

    pub(super) fn order(&mut self, snapshot: &SessionSnapshot, indices: &mut [usize]) {
        if indices.len() < 2
            || snapshot.local_mode != LocalInputMode::None
            || snapshot.dedicated_english
            || !snapshot.conversion.is_empty()
            || snapshot.grid_helpcode_constrained
        {
            return;
        }
        // 只调整展示顺序，原始座位供选词学习和纠错整句定位使用。
        let scheme = snapshot.scheme as u8;
        if let Some(i) = opening_particle_pick(
            Some(&mut self.scorer),
            &self.context,
            scheme,
            &Rows(snapshot, indices),
        ) {
            indices[..=i].rotate_right(1);
        }
        if let Some(i) = rerank_pick(
            &mut self.scorer,
            &self.context,
            scheme,
            snapshot.answered_by_pinyin_fallback,
            &Rows(snapshot, indices),
        ) {
            indices[..=i].rotate_right(1);
        }
        // 整句池只供模型比较，多余读法移到表尾，留出首屏的分词位置。
        let rows = Rows(snapshot, indices);
        let pinned = engine_seated_correction(scheme, &rows, indices);
        if let Some(order) =
            runner_up_order_pinned(scheme, &rows, &[], self.scorer.sentence_pool(), pinned)
        {
            apply_order(indices, &order);
        }
    }
}

struct Rows<'a>(&'a SessionSnapshot, &'a [usize]);

impl<'a> OrderRowSource<'a> for Rows<'a> {
    fn len(&self) -> usize {
        self.0.candidates.len()
    }

    fn get(&self, index: usize) -> OrderRow<'a> {
        let index = self.1[index];
        let row = &self.0.candidates[index];
        OrderRow {
            text: &row.word,
            source: row.source as u8,
            answers_key: self
                .0
                .candidate_answers_key
                .get(index)
                .copied()
                .unwrap_or(false),
            corrected: !row.corrected_from.is_empty(),
        }
    }

    fn static_evidence(&self, index: usize) -> Option<StaticEvidence> {
        self.0.candidates[self.1[index]].static_evidence()
    }
}
