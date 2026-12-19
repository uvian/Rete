//! Configuration, model file discovery, thread budgeting, and availability checks for `lm-ocr`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Default ONNX detection model filename (PP-OCRv4 mobile).
pub const DEFAULT_DET_MODEL: &str = "ch_PP-OCRv4_det_infer.onnx";
/// Default optional ONNX text direction classifier filename (0° / 180°).
pub const DEFAULT_CLS_MODEL: &str = "ch_ppocr_mobile_v2.0_cls_infer.onnx";
/// Default ONNX text recognition model filename (PP-OCRv4 mobile).
pub const DEFAULT_REC_MODEL: &str = "ch_PP-OCRv4_rec_infer.onnx";
/// Default PP-OCRv4 character dictionary filename.
pub const DEFAULT_DICT_FILE: &str = "ppocr_keys_v1.txt";
/// Default idle timeout before releasing loaded ONNX sessions (10 minutes).
pub const DEFAULT_IDLE_UNLOAD_SECS: u64 = 600;

/// Computes the default CPU `intra_op_num_threads` budget per `docs/06-environment-and-models.md`:
/// `min(4, max(1, physical_cores / 2))`.
pub fn compute_default_intra_threads(physical_cores: usize) -> usize {
    (physical_cores / 2).clamp(1, 4)
}

/// Configuration for [`crate::OcrEngine`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OcrConfig {
    /// Master enable switch (when `false`, recognition returns [`crate::OcrError::Disabled`]).
    pub enabled: bool,
    /// Directory containing PP-OCRv4 ONNX models and `ppocr_keys_v1.txt`.
    pub model_dir: PathBuf,
    /// Detection model filename inside `model_dir`.
    pub det_model: String,
    /// Optional direction classifier filename inside `model_dir` (skipped if file does not exist).
    pub cls_model: String,
    /// Recognition model filename inside `model_dir`.
    pub rec_model: String,
    /// Character dictionary filename inside `model_dir`.
    pub dict_file: String,
    /// Maximum intra-op threads (`0` = auto `min(4, max(1, physical_cores / 2))`).
    pub max_threads: usize,
    /// Automatically unload ONNX sessions after being idle for this many seconds (default 600s).
    pub idle_unload_secs: u64,
    /// Maximum side length during detection resize (default 960).
    pub det_limit_side_len: u32,
    /// DBNet pixel binarization threshold (default 0.3).
    pub det_thresh: f32,
    /// DBNet minimum mean score to retain a detected text box (default 0.6).
    pub det_box_thresh: f32,
    /// DBNet polygon unclip expansion ratio (default 1.5).
    pub det_unclip_ratio: f32,
    /// Whether to run direction classification when `cls_model` is present.
    pub use_cls: bool,
    /// Confidence threshold for rotating a text crop by 180° (default 0.9).
    pub cls_thresh: f32,
    /// Recognition input height (48 for PP-OCRv4).
    pub rec_img_h: u32,
    /// Recognition base input width (320 for PP-OCRv4, dynamically extended for wide lines).
    pub rec_img_w: u32,
    /// Minimum average CTC confidence to keep a recognized line (default 0.5).
    pub rec_score_thresh: f32,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            model_dir: PathBuf::from("assets/models/ocr"),
            det_model: DEFAULT_DET_MODEL.to_string(),
            cls_model: DEFAULT_CLS_MODEL.to_string(),
            rec_model: DEFAULT_REC_MODEL.to_string(),
            dict_file: DEFAULT_DICT_FILE.to_string(),
            max_threads: 0,
            idle_unload_secs: DEFAULT_IDLE_UNLOAD_SECS,
            det_limit_side_len: 960,
            det_thresh: 0.3,
            det_box_thresh: 0.6,
            det_unclip_ratio: 1.5,
            use_cls: true,
            cls_thresh: 0.9,
            rec_img_h: 48,
            rec_img_w: 320,
            rec_score_thresh: 0.5,
        }
    }
}

impl OcrConfig {
    /// Resolves the effective `intra_op_num_threads` to configure on ONNX Runtime CPU sessions.
    pub fn resolved_intra_threads(&self) -> usize {
        if self.max_threads > 0 {
            self.max_threads
        } else {
            compute_default_intra_threads(num_cpus::get_physical())
        }
    }

    /// Returns the idle unload timeout as a [`Duration`].
    pub fn idle_unload_duration(&self) -> Duration {
        Duration::from_secs(self.idle_unload_secs.max(1))
    }

    /// Resolves concrete model file paths under `self.model_dir`.
    pub fn model_paths(&self) -> ModelPaths {
        let cls_candidate = if self.cls_model.trim().is_empty() {
            None
        } else {
            let p = self.model_dir.join(&self.cls_model);
            if p.is_file() { Some(p) } else { None }
        };

        ModelPaths {
            model_dir: self.model_dir.clone(),
            det_path: self.model_dir.join(&self.det_model),
            cls_path: cls_candidate,
            rec_path: self.model_dir.join(&self.rec_model),
            dict_path: self.model_dir.join(&self.dict_file),
        }
    }

    /// Checks whether required model files (`det`, `rec`, `dict`) exist on disk without loading ONNX.
    pub fn missing_required_files(&self) -> Vec<String> {
        let mut missing = Vec::new();
        for name in [&self.det_model, &self.rec_model, &self.dict_file] {
            if name.trim().is_empty() || !self.model_dir.join(name).is_file() {
                missing.push(name.clone());
            }
        }
        missing
    }
}

/// Resolved paths for PP-OCRv4 model files.
#[derive(Debug, Clone)]
pub struct ModelPaths {
    pub model_dir: PathBuf,
    pub det_path: PathBuf,
    pub cls_path: Option<PathBuf>,
    pub rec_path: PathBuf,
    pub dict_path: PathBuf,
}

/// Lightweight status snapshot for UI/diagnostics (never triggers model loading).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrStatus {
    pub enabled: bool,
    pub available: bool,
    pub loaded: bool,
    pub model_dir: String,
    pub missing_files: Vec<String>,
    pub has_cls_model: bool,
    pub intra_threads: usize,
    pub idle_unload_secs: u64,
}

/// Resolves the most suitable OCR model directory from `configured_dir` and fallback search roots.
///
/// If `configured_dir` is relative and does not exist under the current working directory, checks
/// candidate roots (e.g. executable directory, `<DataDir>/models/ocr`, `ORT_CACHE_DIR/models/ocr`).
/// Returns the first directory containing the required model files, or the preferred target path
/// so callers can display an actionable location to the user.
pub fn resolve_model_dir(configured_dir: &Path, extra_roots: &[PathBuf]) -> PathBuf {
    let required = [DEFAULT_DET_MODEL, DEFAULT_REC_MODEL, DEFAULT_DICT_FILE];
    let has_required = |dir: &Path| required.iter().all(|f| dir.join(f).is_file());

    if configured_dir.is_absolute() && has_required(configured_dir) {
        return configured_dir.to_path_buf();
    }

    let mut candidates = Vec::new();
    candidates.push(configured_dir.to_path_buf());

    if configured_dir.is_relative() {
        if let Ok(exe) = std::env::current_exe()
            && let Some(exe_dir) = exe.parent()
        {
            candidates.push(exe_dir.join(configured_dir));
            // Also check parent directories when running from `target/debug` or `apps/desktop/src-tauri`.
            for ancestor in exe_dir.ancestors().take(5) {
                candidates.push(ancestor.join(configured_dir));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            for ancestor in cwd.ancestors().take(4) {
                candidates.push(ancestor.join(configured_dir));
            }
        }
    }

    for root in extra_roots {
        candidates.push(root.join("models").join("ocr"));
        candidates.push(root.join("ocr"));
    }

    if let Ok(ort_cache) = std::env::var("ORT_CACHE_DIR")
        && !ort_cache.trim().is_empty()
    {
        let cache = PathBuf::from(ort_cache);
        candidates.push(cache.join("models").join("ocr"));
        candidates.push(cache.join("ocr"));
    }

    for cand in &candidates {
        if has_required(cand) {
            return cand.clone();
        }
    }

    // Prefer an existing directory if present, otherwise return the configured path.
    for cand in &candidates {
        if cand.is_dir() {
            return cand.clone();
        }
    }
    configured_dir.to_path_buf()
}
