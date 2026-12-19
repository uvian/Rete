//! Lazy-loading, idle-unloading PP-OCRv4 engine backed by ONNX Runtime (`ort`) CPU EP.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::Instant;

use image::{DynamicImage, RgbImage, imageops};
use ndarray::{ArrayView2, Ix2};
use ort::environment::Environment;
use ort::ep;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::TensorRef;
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::cls::{preprocess_cls, should_rotate_180};
use crate::config::{ModelPaths, OcrConfig, OcrStatus};
use crate::det::{crop_text_box, postprocess_det, preprocess_det};
use crate::error::OcrError;
use crate::rec::{CharDict, ctc_decode, preprocess_rec};

/// A single recognized line of text with confidence and image-space bounding quadrilateral.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OcrTextLine {
    pub text: String,
    pub confidence: f32,
    pub box_points: [[f32; 2]; 4],
}

/// Complete offline OCR recognition result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrResult {
    pub full_text: String,
    pub lines: Vec<OcrTextLine>,
    pub elapsed_ms: u64,
    pub image_width: u32,
    pub image_height: u32,
}

/// Internal abstraction allowing deterministic unit tests of the lazy-load / idle-unload
/// lifecycle without requiring binary `.onnx` weights on disk.
pub(crate) trait LoadedOcrPipeline: Send {
    fn recognize(&mut self, img: &RgbImage, cfg: &OcrConfig) -> Result<Vec<OcrTextLine>, OcrError>;
}

pub(crate) trait OcrPipelineLoader: Send + Sync {
    fn load(&self, cfg: &OcrConfig) -> Result<Box<dyn LoadedOcrPipeline>, OcrError>;
}

/// Process-global ONNX Runtime environment (only one environment is allowed per process).
static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

fn global_ort_env() -> Result<&'static Environment, OcrError> {
    let env_res = ORT_ENV.get_or_init(|| {
        ort::init()
            .with_name("limes-ocr")
            .with_execution_providers([ep::CPU::default().build()])
            .build()
            .map_err(|e| e.to_string())
    });
    match env_res {
        Ok(env) => Ok(env),
        Err(msg) => Err(OcrError::Inference(format!(
            "failed to initialize ONNX Runtime environment: {msg}"
        ))),
    }
}

struct OrtPpOcrPipeline {
    det_session: Session,
    cls_session: Option<Session>,
    rec_session: Session,
    dict: CharDict,
}

impl OrtPpOcrPipeline {
    fn build_session(
        env: &Environment,
        model_path: &Path,
        threads: usize,
    ) -> Result<Session, OcrError> {
        let mut builder = Session::builder(env)
            .map_err(|e| OcrError::Inference(format!("create session builder: {e}")))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| OcrError::Inference(format!("set optimization level: {e}")))?
            .with_intra_threads(threads)
            .map_err(|e| OcrError::Inference(format!("set intra_op_num_threads: {e}")))?
            .with_inter_threads(1)
            .map_err(|e| OcrError::Inference(format!("set inter_op_num_threads: {e}")))?
            .with_execution_providers([ep::CPU::default().build()])
            .map_err(|e| OcrError::Inference(format!("set CPU execution provider: {e}")))?;

        builder.commit_from_file(model_path).map_err(|e| {
            OcrError::Inference(format!("load ONNX model `{}`: {e}", model_path.display()))
        })
    }

    fn load_from_paths(paths: &ModelPaths, cfg: &OcrConfig) -> Result<Self, OcrError> {
        let env = global_ort_env()?;
        let threads = cfg.resolved_intra_threads();
        info!(
            model_dir = %paths.model_dir.display(),
            intra_threads = threads,
            has_cls = paths.cls_path.is_some(),
            "Lazy-loading PP-OCRv4 ONNX Runtime CPU sessions"
        );

        let dict = CharDict::from_file(&paths.dict_path)?;
        let det_session = Self::build_session(env, &paths.det_path, threads)?;
        let rec_session = Self::build_session(env, &paths.rec_path, threads)?;
        let cls_session = if cfg.use_cls {
            match &paths.cls_path {
                Some(cls_path) => match Self::build_session(env, cls_path, threads) {
                    Ok(sess) => Some(sess),
                    Err(err) => {
                        warn!(%err, "Optional cls model failed to load; continuing without direction classification");
                        None
                    }
                },
                None => None,
            }
        } else {
            None
        };

        Ok(Self {
            det_session,
            cls_session,
            rec_session,
            dict,
        })
    }

    fn run_det(
        &mut self,
        img: &RgbImage,
        cfg: &OcrConfig,
    ) -> Result<Vec<crate::det::TextBox>, OcrError> {
        let prep = preprocess_det(img, cfg.det_limit_side_len);
        let input = TensorRef::from_array_view(prep.tensor.view())
            .map_err(|e| OcrError::Inference(format!("det tensor view: {e}")))?;
        let outputs = self
            .det_session
            .run(ort::inputs![input])
            .map_err(|e| OcrError::Inference(format!("det session run: {e}")))?;

        let first = outputs
            .iter()
            .next()
            .map(|(_, v)| v)
            .ok_or_else(|| OcrError::Inference("det model produced no output".to_string()))?;

        let arr = first
            .try_extract_array::<f32>()
            .map_err(|e| OcrError::Inference(format!("det extract f32 array: {e}")))?;

        let shape = arr.shape().to_vec();
        let prob_map: ArrayView2<'_, f32> = match shape.as_slice() {
            [_, _, h, w] => arr
                .index_axis_move(ndarray::Axis(0), 0)
                .index_axis_move(ndarray::Axis(0), 0)
                .into_dimensionality::<Ix2>()
                .map_err(|e| OcrError::Inference(format!("det reshape 4D->2D ({h}x{w}): {e}")))?,
            [_, h, w] => arr
                .index_axis_move(ndarray::Axis(0), 0)
                .into_dimensionality::<Ix2>()
                .map_err(|e| OcrError::Inference(format!("det reshape 3D->2D ({h}x{w}): {e}")))?,
            [h, w] => arr
                .into_dimensionality::<Ix2>()
                .map_err(|e| OcrError::Inference(format!("det reshape 2D ({h}x{w}): {e}")))?,
            other => {
                return Err(OcrError::Inference(format!(
                    "unexpected det output shape: {other:?}"
                )));
            }
        };

        Ok(postprocess_det(
            prob_map,
            prep.orig_w,
            prep.orig_h,
            cfg.det_thresh,
            cfg.det_box_thresh,
            cfg.det_unclip_ratio,
        ))
    }

    fn run_cls_if_needed(&mut self, crop: RgbImage, cfg: &OcrConfig) -> RgbImage {
        let Some(cls_session) = self.cls_session.as_mut() else {
            return crop;
        };

        let tensor = preprocess_cls(&crop);
        let Ok(input) = TensorRef::from_array_view(tensor.view()) else {
            return crop;
        };
        let Ok(outputs) = cls_session.run(ort::inputs![input]) else {
            return crop;
        };
        let Some((_, first)) = outputs.iter().next() else {
            return crop;
        };
        let Ok((_, data)) = first.try_extract_tensor::<f32>() else {
            return crop;
        };

        if should_rotate_180(data, cfg.cls_thresh) {
            imageops::rotate180(&crop)
        } else {
            crop
        }
    }

    fn run_rec(
        &mut self,
        crop: &RgbImage,
        cfg: &OcrConfig,
    ) -> Result<crate::rec::DecodedLine, OcrError> {
        let tensor = preprocess_rec(crop, cfg.rec_img_h, cfg.rec_img_w);
        let input = TensorRef::from_array_view(tensor.view())
            .map_err(|e| OcrError::Inference(format!("rec tensor view: {e}")))?;
        let outputs = self
            .rec_session
            .run(ort::inputs![input])
            .map_err(|e| OcrError::Inference(format!("rec session run: {e}")))?;

        let first = outputs
            .iter()
            .next()
            .map(|(_, v)| v)
            .ok_or_else(|| OcrError::Inference("rec model produced no output".to_string()))?;

        let arr = first
            .try_extract_array::<f32>()
            .map_err(|e| OcrError::Inference(format!("rec extract f32 array: {e}")))?;

        let rec_shape = arr.shape().to_vec();
        let seq: ArrayView2<'_, f32> = match rec_shape.as_slice() {
            [_, _, _] => arr
                .index_axis_move(ndarray::Axis(0), 0)
                .into_dimensionality::<Ix2>()
                .map_err(|e| OcrError::Inference(format!("rec reshape 3D->2D: {e}")))?,
            [_, _] => arr
                .into_dimensionality::<Ix2>()
                .map_err(|e| OcrError::Inference(format!("rec reshape 2D: {e}")))?,
            other => {
                return Err(OcrError::Inference(format!(
                    "unexpected rec output shape: {other:?}"
                )));
            }
        };

        Ok(ctc_decode(seq, &self.dict))
    }
}

impl LoadedOcrPipeline for OrtPpOcrPipeline {
    fn recognize(&mut self, img: &RgbImage, cfg: &OcrConfig) -> Result<Vec<OcrTextLine>, OcrError> {
        let boxes = self.run_det(img, cfg)?;
        let mut lines = Vec::with_capacity(boxes.len());

        for tb in boxes {
            let Some(crop) = crop_text_box(img, &tb.points) else {
                continue;
            };
            let oriented = self.run_cls_if_needed(crop, cfg);
            let decoded = self.run_rec(&oriented, cfg)?;
            if !decoded.text.is_empty() && decoded.confidence >= cfg.rec_score_thresh {
                lines.push(OcrTextLine {
                    text: decoded.text,
                    confidence: decoded.confidence,
                    box_points: tb.points,
                });
            }
        }

        Ok(lines)
    }
}

struct OrtPipelineLoader;

impl OcrPipelineLoader for OrtPipelineLoader {
    fn load(&self, cfg: &OcrConfig) -> Result<Box<dyn LoadedOcrPipeline>, OcrError> {
        let missing = cfg.missing_required_files();
        if !missing.is_empty() {
            return Err(OcrError::MissingModels {
                model_dir: cfg.model_dir.clone(),
                missing_files: missing,
            });
        }
        let paths = cfg.model_paths();
        let pipeline = OrtPpOcrPipeline::load_from_paths(&paths, cfg)?;
        Ok(Box::new(pipeline))
    }
}

struct EngineInner {
    pipeline: Option<Box<dyn LoadedOcrPipeline>>,
    last_used_at: Option<Instant>,
}

/// Thread-safe offline PP-OCRv4 engine with strict lazy loading and automatic idle unloading.
///
/// - **Zero startup footprint**: [`OcrEngine::new`] never loads ONNX models.
/// - **On-demand lazy loading**: models are loaded on the first recognition call.
/// - **10-minute idle release**: calling [`OcrEngine::unload_if_idle`] drops the loaded ONNX
///   sessions once `idle_unload_secs` have elapsed since the last recognition.
/// - **Graceful degradation**: missing model files return [`OcrError::MissingModels`] cleanly.
pub struct OcrEngine {
    config: OcrConfig,
    loader: Arc<dyn OcrPipelineLoader>,
    loaded: AtomicBool,
    inner: Mutex<EngineInner>,
}

impl OcrEngine {
    /// Creates a new offline OCR engine. Does NOT load any ONNX models at startup.
    pub fn new(config: OcrConfig) -> Self {
        Self::with_loader(config, Arc::new(OrtPipelineLoader))
    }

    pub(crate) fn with_loader(config: OcrConfig, loader: Arc<dyn OcrPipelineLoader>) -> Self {
        Self {
            config,
            loader,
            loaded: AtomicBool::new(false),
            inner: Mutex::new(EngineInner {
                pipeline: None,
                last_used_at: None,
            }),
        }
    }

    /// Returns a reference to the engine's configuration.
    pub fn config(&self) -> &OcrConfig {
        &self.config
    }

    /// Returns `true` if ONNX sessions are currently resident in memory (lock-free).
    pub fn is_loaded(&self) -> bool {
        self.loaded.load(Ordering::Acquire)
    }

    /// Inspects model availability and runtime status without loading ONNX models.
    pub fn status(&self) -> OcrStatus {
        let missing_files = self.config.missing_required_files();
        let paths = self.config.model_paths();
        let loaded = self.is_loaded();
        OcrStatus {
            enabled: self.config.enabled,
            available: self.config.enabled && missing_files.is_empty(),
            loaded,
            model_dir: self.config.model_dir.to_string_lossy().into_owned(),
            missing_files,
            has_cls_model: paths.cls_path.is_some(),
            intra_threads: self.config.resolved_intra_threads(),
            idle_unload_secs: self.config.idle_unload_secs,
        }
    }

    /// Recognizes text from an image file on disk.
    pub fn recognize_file(&self, path: &Path) -> Result<OcrResult, OcrError> {
        let bytes = std::fs::read(path)?;
        self.recognize_bytes(&bytes)
    }

    /// Recognizes text from encoded image bytes (PNG, JPEG, WebP, BMP, GIF).
    pub fn recognize_bytes(&self, bytes: &[u8]) -> Result<OcrResult, OcrError> {
        let dyn_img =
            image::load_from_memory(bytes).map_err(|e| OcrError::ImageDecode(e.to_string()))?;
        self.recognize_dynamic_image(&dyn_img)
    }

    /// Recognizes text from an already-decoded [`DynamicImage`].
    pub fn recognize_dynamic_image(&self, img: &DynamicImage) -> Result<OcrResult, OcrError> {
        let rgb = img.to_rgb8();
        self.recognize_rgb_at(&rgb, Instant::now())
    }

    /// Recognizes text from an [`RgbImage`] using an explicit timestamp (aids deterministic testing).
    pub fn recognize_rgb_at(&self, img: &RgbImage, now: Instant) -> Result<OcrResult, OcrError> {
        if !self.config.enabled {
            return Err(OcrError::Disabled);
        }

        let start = Instant::now();
        let mut guard = self.inner.lock().map_err(|_| OcrError::LockPoisoned)?;

        if guard.pipeline.is_none() {
            let loaded = self.loader.load(&self.config)?;
            guard.pipeline = Some(loaded);
            self.loaded.store(true, Ordering::Release);
            // Record load timestamp immediately so even if the first inference returns Err,
            // the 10-minute idle reaper still releases the loaded ONNX sessions.
            guard.last_used_at = Some(now);
        }

        let lines = match guard.pipeline.as_mut() {
            Some(pipeline) => {
                let res = pipeline.recognize(img, &self.config);
                // Refresh idle timer regardless of inference success/failure so sessions are
                // always eligible for idle eviction without getting stuck resident forever.
                guard.last_used_at = Some(guard.last_used_at.map_or(now, |prev| prev.max(now)));
                res?
            }
            None => {
                self.loaded.store(false, Ordering::Release);
                return Err(OcrError::Inference("OCR pipeline unavailable".to_string()));
            }
        };

        let full_text = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        let elapsed_ms = start.elapsed().as_millis() as u64;
        debug!(
            line_count = lines.len(),
            elapsed_ms, "Offline OCR recognition completed"
        );

        Ok(OcrResult {
            full_text,
            lines,
            elapsed_ms,
            image_width: img.width(),
            image_height: img.height(),
        })
    }

    /// Releases loaded ONNX sessions if idle for at least `idle_unload_secs`.
    /// Returns `true` if sessions were unloaded.
    pub fn unload_if_idle(&self) -> bool {
        self.unload_if_idle_at(Instant::now())
    }

    /// Releases loaded ONNX sessions if `now - last_used_at >= idle_unload_duration`.
    /// Uses `try_lock` so an async idle reaper never blocks while OCR inference is active.
    pub fn unload_if_idle_at(&self, now: Instant) -> bool {
        let mut guard = match self.inner.try_lock() {
            Ok(g) => g,
            Err(TryLockError::WouldBlock) => return false,
            Err(TryLockError::Poisoned(_)) => return false,
        };
        let Some(_) = &guard.pipeline else {
            self.loaded.store(false, Ordering::Release);
            return false;
        };
        let should_unload = match guard.last_used_at {
            Some(last_used) => {
                now.saturating_duration_since(last_used) >= self.config.idle_unload_duration()
            }
            None => true,
        };
        if should_unload {
            guard.pipeline = None;
            guard.last_used_at = None;
            self.loaded.store(false, Ordering::Release);
            info!(
                idle_unload_secs = self.config.idle_unload_secs,
                "Released idle PP-OCRv4 ONNX sessions to reclaim memory"
            );
            return true;
        }
        false
    }

    /// Unconditionally drops any loaded ONNX sessions immediately.
    /// Returns `true` if sessions were loaded and are now released.
    pub fn unload_now(&self) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        let was_loaded = guard.pipeline.take().is_some();
        guard.last_used_at = None;
        self.loaded.store(false, Ordering::Release);
        if was_loaded {
            info!("Manually unloaded PP-OCRv4 ONNX sessions");
        }
        was_loaded
    }
}
