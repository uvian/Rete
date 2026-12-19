//! Limes offline PP-OCRv4 ONNX Runtime engine (`lm-ocr`).
//!
//! Features:
//! - Pure offline PP-OCRv4 inference via `ort` (CPU Execution Provider) + `ndarray` + `imageproc`.
//! - DBNet text detection pre/post-processing, optional 0°/180° orientation classification,
//!   and CTC greedy decoding with `ppocr_keys_v1.txt`.
//! - `intra_op_num_threads = min(4, max(1, physical_cores / 2))` to avoid saturating office CPUs.
//! - Zero startup memory footprint: lazy-loaded on first OCR call and automatically unloaded after
//!   10 minutes of inactivity.
//! - Graceful degradation when local model files are missing.

pub mod cls;
pub mod config;
pub mod det;
pub mod engine;
pub mod error;
pub mod rec;

pub use config::{
    DEFAULT_CLS_MODEL, DEFAULT_DET_MODEL, DEFAULT_DICT_FILE, DEFAULT_IDLE_UNLOAD_SECS,
    DEFAULT_REC_MODEL, ModelPaths, OcrConfig, OcrStatus, compute_default_intra_threads,
    resolve_model_dir,
};
pub use det::{DetPreprocess, TextBox, crop_text_box, postprocess_det, preprocess_det};
pub use engine::{OcrEngine, OcrResult, OcrTextLine};
pub use error::OcrError;
pub use rec::{CharDict, DecodedLine, ctc_decode, preprocess_rec};

/// Returns the crate identifier for smoke verification.
pub fn crate_name() -> &'static str {
    "lm-ocr"
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use image::{Rgb, RgbImage};
    use ndarray::Array2;

    use super::*;
    use crate::cls::{CLS_IMG_H, CLS_IMG_W, preprocess_cls, should_rotate_180};
    use crate::engine::{LoadedOcrPipeline, OcrPipelineLoader};

    #[test]
    fn smoke() {
        assert_eq!(crate_name(), "lm-ocr");
    }

    #[test]
    fn intra_op_threads_follows_min_4_half_physical_cores() {
        assert_eq!(compute_default_intra_threads(1), 1);
        assert_eq!(compute_default_intra_threads(2), 1);
        assert_eq!(compute_default_intra_threads(4), 2);
        assert_eq!(compute_default_intra_threads(6), 3);
        assert_eq!(compute_default_intra_threads(8), 4);
        assert_eq!(compute_default_intra_threads(16), 4);
        assert_eq!(compute_default_intra_threads(32), 4);

        let cfg = OcrConfig {
            max_threads: 3,
            ..Default::default()
        };
        assert_eq!(cfg.resolved_intra_threads(), 3);
    }

    #[test]
    fn det_preprocess_rounds_to_32_and_clamps_longest_side() {
        let img = RgbImage::from_pixel(1920, 1080, Rgb([255, 128, 0]));
        let prep = preprocess_det(&img, 960);

        assert_eq!(prep.orig_w, 1920);
        assert_eq!(prep.orig_h, 1080);
        assert_eq!(prep.resized_w, 960);
        assert_eq!(prep.resized_h % 32, 0);
        assert!(prep.resized_h >= 32);
        assert_eq!(
            prep.tensor.shape(),
            &[1, 3, prep.resized_h as usize, prep.resized_w as usize]
        );

        // Channel 0 is B (=0), normalized: (0/255 - 0.485) / 0.229 ≈ -2.1179
        let b_norm = prep.tensor[[0, 0, 0, 0]];
        assert!((b_norm - (-0.485 / 0.229)).abs() < 1e-3);
        // Channel 2 is R (=255), normalized: (1.0 - 0.406) / 0.225 ≈ 2.64
        let r_norm = prep.tensor[[0, 2, 0, 0]];
        assert!((r_norm - ((1.0 - 0.406) / 0.225)).abs() < 1e-3);
    }

    #[test]
    fn det_postprocess_extracts_unclips_filters_and_sorts_boxes() {
        // Synthetic 128x256 probability map with two high-confidence text lines and one low-score noise blob.
        let mut prob = Array2::<f32>::zeros((128, 256));

        // Line 2 (lower y=70..90, x=20..120), high confidence 0.92
        for y in 70..90 {
            for x in 20..120 {
                prob[[y, x]] = 0.92;
            }
        }
        // Line 1 right segment (upper y=16..34, x=130..220), high confidence 0.88
        for y in 16..34 {
            for x in 130..220 {
                prob[[y, x]] = 0.88;
            }
        }
        // Line 1 left segment (upper y=18..36, x=16..96), high confidence 0.90
        for y in 18..36 {
            for x in 16..96 {
                prob[[y, x]] = 0.90;
            }
        }
        // Low-score noise blob (prob=0.40 > det_thresh 0.3, but < box_thresh 0.6)
        for y in 100..118 {
            for x in 160..230 {
                prob[[y, x]] = 0.40;
            }
        }

        let boxes = postprocess_det(prob.view(), 512, 256, 0.3, 0.6, 1.5);
        assert_eq!(
            boxes.len(),
            3,
            "should keep 3 valid boxes and drop low-score blob"
        );

        // Reading order: Line 1 left, Line 1 right, Line 2.
        assert!(boxes[0].points[0][1] < boxes[2].points[0][1]);
        assert!(boxes[0].points[0][0] < boxes[1].points[0][0]);

        // Unclipping should expand beyond original scaled box width (80 * 2 = 160).
        let w0 = boxes[0].points[1][0] - boxes[0].points[0][0];
        assert!(w0 > 160.0, "expected unclipped width > 160, got {w0}");
    }

    #[test]
    fn crop_text_box_rectifies_horizontal_and_rotates_vertical() {
        let img = RgbImage::from_pixel(200, 200, Rgb([240, 240, 240]));

        let horiz_pts = [[10.0, 20.0], [110.0, 20.0], [110.0, 44.0], [10.0, 44.0]];
        let horiz = crop_text_box(&img, &horiz_pts).expect("horizontal crop");
        assert_eq!(horiz.dimensions(), (100, 24));

        // Vertical strip (20w x 80h -> aspect ratio 4.0 >= 1.5) must be rotated to horizontal (80w x 20h).
        let vert_pts = [[30.0, 10.0], [50.0, 10.0], [50.0, 90.0], [30.0, 90.0]];
        let vert = crop_text_box(&img, &vert_pts).expect("vertical crop");
        assert_eq!(vert.dimensions(), (80, 20));
    }

    #[test]
    fn cls_preprocess_and_rotation_threshold() {
        let crop = RgbImage::from_pixel(96, 48, Rgb([255, 255, 255]));
        let tensor = preprocess_cls(&crop);
        assert_eq!(
            tensor.shape(),
            &[1, 3, CLS_IMG_H as usize, CLS_IMG_W as usize]
        );
        // Left half filled with +1.0, right half zero-padded.
        assert!((tensor[[0, 0, 0, 0]] - 1.0).abs() < 1e-4);
        assert_eq!(tensor[[0, 0, 0, 191]], 0.0);

        assert!(!should_rotate_180(&[0.95, 0.05], 0.9));
        assert!(!should_rotate_180(&[0.20, 0.80], 0.9));
        assert!(should_rotate_180(&[0.04, 0.96], 0.9));
    }

    #[test]
    fn rec_preprocess_and_ctc_decode_handles_blanks_duplicates_and_cjk() {
        let dict_raw = "中\n文\nA\n1\n";
        let dict = CharDict::from_str_content(dict_raw, Path::new("ppocr_keys_v1.txt"))
            .expect("parse dict");
        // 0: blank, 1: 中, 2: 文, 3: A, 4: 1, 5: " "
        assert_eq!(dict.vocab_size(), 6);
        assert_eq!(dict.get(0), None);
        assert_eq!(dict.get(1), Some("中"));
        assert_eq!(dict.get(5), Some(" "));

        // Sequence: [blank, 中, 中, 文, blank, A, A, blank, A, 5(" "), 1] -> "中文AA 1"
        let class_seq = [0usize, 1, 1, 2, 0, 3, 3, 0, 3, 5, 4];
        let mut probs = Array2::<f32>::from_elem((class_seq.len(), dict.vocab_size()), 0.01);
        for (t, &c) in class_seq.iter().enumerate() {
            probs[[t, c]] = 0.95;
        }

        let decoded = ctc_decode(probs.view(), &dict);
        assert_eq!(decoded.text, "中文AA 1");
        assert!((decoded.confidence - 0.95).abs() < 1e-4);

        // Verify rec preprocess dynamic width and padding.
        let narrow = RgbImage::from_pixel(60, 30, Rgb([0, 0, 0]));
        let rec_t = preprocess_rec(&narrow, 48, 320);
        assert_eq!(rec_t.shape(), &[1, 3, 48, 320]);
        assert!((rec_t[[0, 0, 0, 0]] - (-1.0)).abs() < 1e-4);
        assert_eq!(rec_t[[0, 0, 0, 319]], 0.0);
    }

    #[test]
    fn missing_models_degrade_gracefully_without_blocking() {
        let missing_dir =
            std::env::temp_dir().join(format!("limes-ocr-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&missing_dir);

        let engine = OcrEngine::new(OcrConfig {
            model_dir: missing_dir.clone(),
            ..Default::default()
        });

        // Startup must NOT load sessions.
        assert!(!engine.is_loaded());

        let status = engine.status();
        assert!(!status.available);
        assert!(!status.loaded);
        assert_eq!(status.missing_files.len(), 3);
        assert!(
            status
                .missing_files
                .contains(&DEFAULT_DET_MODEL.to_string())
        );
        assert!(
            status
                .missing_files
                .contains(&DEFAULT_REC_MODEL.to_string())
        );
        assert!(
            status
                .missing_files
                .contains(&DEFAULT_DICT_FILE.to_string())
        );

        let img = RgbImage::from_pixel(64, 32, Rgb([255, 255, 255]));
        let err = engine
            .recognize_rgb_at(&img, Instant::now())
            .expect_err("missing models should return OcrError::MissingModels");
        match err {
            OcrError::MissingModels { missing_files, .. } => {
                assert_eq!(missing_files.len(), 3);
            }
            other => panic!("unexpected error: {other:?}"),
        }
        assert!(!engine.is_loaded());
    }

    #[test]
    fn optional_cls_model_is_not_required_for_availability() {
        let dir = std::env::temp_dir().join(format!("limes-ocr-nocls-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join(DEFAULT_DET_MODEL), b"stub").expect("det");
        std::fs::write(dir.join(DEFAULT_REC_MODEL), b"stub").expect("rec");
        std::fs::write(dir.join(DEFAULT_DICT_FILE), b"a\nb\n").expect("dict");

        let engine = OcrEngine::new(OcrConfig {
            model_dir: dir.clone(),
            ..Default::default()
        });
        let status = engine.status();
        assert!(status.available);
        assert!(!status.has_cls_model);
        assert!(status.missing_files.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct MockPipeline {
        drop_count: Arc<AtomicUsize>,
    }

    impl Drop for MockPipeline {
        fn drop(&mut self) {
            self.drop_count.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl LoadedOcrPipeline for MockPipeline {
        fn recognize(
            &mut self,
            _img: &RgbImage,
            _cfg: &OcrConfig,
        ) -> Result<Vec<OcrTextLine>, OcrError> {
            Ok(vec![OcrTextLine {
                text: "测试识别结果 Hello 123".to_string(),
                confidence: 0.98,
                box_points: [[0.0, 0.0], [100.0, 0.0], [100.0, 20.0], [0.0, 20.0]],
            }])
        }
    }

    struct MockLoader {
        load_count: Arc<AtomicUsize>,
        drop_count: Arc<AtomicUsize>,
    }

    impl OcrPipelineLoader for MockLoader {
        fn load(&self, _cfg: &OcrConfig) -> Result<Box<dyn LoadedOcrPipeline>, OcrError> {
            self.load_count.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(MockPipeline {
                drop_count: Arc::clone(&self.drop_count),
            }))
        }
    }

    #[test]
    fn lazy_load_and_10min_idle_unload_state_machine() {
        let load_count = Arc::new(AtomicUsize::new(0));
        let drop_count = Arc::new(AtomicUsize::new(0));
        let loader = Arc::new(MockLoader {
            load_count: Arc::clone(&load_count),
            drop_count: Arc::clone(&drop_count),
        });

        let cfg = OcrConfig {
            model_dir: PathBuf::from("mock"),
            idle_unload_secs: 600,
            ..Default::default()
        };
        let engine = OcrEngine::with_loader(cfg, loader);

        // 1) Startup: never loaded.
        assert!(!engine.is_loaded());
        assert_eq!(load_count.load(Ordering::SeqCst), 0);

        let img = RgbImage::from_pixel(120, 40, Rgb([255, 255, 255]));
        let t0 = Instant::now();

        // 2) First call lazily loads once.
        let r1 = engine.recognize_rgb_at(&img, t0).expect("first ocr");
        assert_eq!(r1.full_text, "测试识别结果 Hello 123");
        assert!(engine.is_loaded());
        assert_eq!(load_count.load(Ordering::SeqCst), 1);

        // 3) Second call 5 minutes later reuses warm session (no reload).
        let t5m = t0 + Duration::from_secs(300);
        assert!(!engine.unload_if_idle_at(t5m));
        let r2 = engine.recognize_rgb_at(&img, t5m).expect("second ocr");
        assert_eq!(r2.lines.len(), 1);
        assert_eq!(load_count.load(Ordering::SeqCst), 1);

        // 4) 9m59s after last use -> still kept warm.
        assert!(!engine.unload_if_idle_at(t5m + Duration::from_secs(599)));
        assert!(engine.is_loaded());
        assert_eq!(drop_count.load(Ordering::SeqCst), 0);

        // 5) 10m00s after last use -> automatically unloads and drops sessions.
        assert!(engine.unload_if_idle_at(t5m + Duration::from_secs(600)));
        assert!(!engine.is_loaded());
        assert_eq!(drop_count.load(Ordering::SeqCst), 1);

        // 6) Next call transparently reloads.
        let _ = engine
            .recognize_rgb_at(&img, t5m + Duration::from_secs(605))
            .expect("reloaded ocr");
        assert!(engine.is_loaded());
        assert_eq!(load_count.load(Ordering::SeqCst), 2);

        // 7) Manual unload releases immediately.
        assert!(engine.unload_now());
        assert!(!engine.is_loaded());
        assert_eq!(drop_count.load(Ordering::SeqCst), 2);
        assert!(!engine.unload_now());
    }

    #[test]
    fn failed_first_inference_still_unloads_after_idle_timeout_and_concurrent_load_runs_once() {
        struct FailingPipeline {
            drop_count: Arc<AtomicUsize>,
        }
        impl Drop for FailingPipeline {
            fn drop(&mut self) {
                self.drop_count.fetch_add(1, Ordering::SeqCst);
            }
        }
        impl LoadedOcrPipeline for FailingPipeline {
            fn recognize(
                &mut self,
                _img: &RgbImage,
                _cfg: &OcrConfig,
            ) -> Result<Vec<OcrTextLine>, OcrError> {
                Err(OcrError::Inference("simulated inference error".to_string()))
            }
        }
        struct FailingLoader {
            drop_count: Arc<AtomicUsize>,
        }
        impl OcrPipelineLoader for FailingLoader {
            fn load(&self, _cfg: &OcrConfig) -> Result<Box<dyn LoadedOcrPipeline>, OcrError> {
                Ok(Box::new(FailingPipeline {
                    drop_count: Arc::clone(&self.drop_count),
                }))
            }
        }

        let drop_count = Arc::new(AtomicUsize::new(0));
        let engine = OcrEngine::with_loader(
            OcrConfig {
                model_dir: PathBuf::from("mock"),
                idle_unload_secs: 600,
                ..Default::default()
            },
            Arc::new(FailingLoader {
                drop_count: Arc::clone(&drop_count),
            }),
        );
        let img = RgbImage::from_pixel(32, 32, Rgb([255, 255, 255]));
        let t0 = Instant::now();
        assert!(engine.recognize_rgb_at(&img, t0).is_err());
        assert!(engine.is_loaded());
        assert!(!engine.unload_if_idle_at(t0 + Duration::from_secs(599)));
        assert!(engine.unload_if_idle_at(t0 + Duration::from_secs(600)));
        assert!(!engine.is_loaded());
        assert_eq!(drop_count.load(Ordering::SeqCst), 1);

        // Concurrent cold-start calls serialize cleanly and load the pipeline exactly once.
        let load_count = Arc::new(AtomicUsize::new(0));
        let conc_drops = Arc::new(AtomicUsize::new(0));
        struct SlowLoader {
            load_count: Arc<AtomicUsize>,
            drop_count: Arc<AtomicUsize>,
        }
        impl OcrPipelineLoader for SlowLoader {
            fn load(&self, _cfg: &OcrConfig) -> Result<Box<dyn LoadedOcrPipeline>, OcrError> {
                self.load_count.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(60));
                Ok(Box::new(MockPipeline {
                    drop_count: Arc::clone(&self.drop_count),
                }))
            }
        }

        let conc_engine = Arc::new(OcrEngine::with_loader(
            OcrConfig {
                model_dir: PathBuf::from("mock"),
                idle_unload_secs: 600,
                ..Default::default()
            },
            Arc::new(SlowLoader {
                load_count: Arc::clone(&load_count),
                drop_count: Arc::clone(&conc_drops),
            }),
        ));

        let mut handles = Vec::new();
        for _ in 0..4 {
            let eng = Arc::clone(&conc_engine);
            let i = img.clone();
            handles.push(std::thread::spawn(move || {
                eng.recognize_rgb_at(&i, Instant::now())
            }));
        }
        // While loading is in progress, `is_loaded` and `unload_if_idle_at` must not block/panic.
        std::thread::sleep(Duration::from_millis(15));
        let _ = conc_engine.status();
        assert!(!conc_engine.unload_if_idle_at(Instant::now() + Duration::from_secs(3600)));

        for h in handles {
            assert!(h.join().unwrap().is_ok());
        }
        assert_eq!(load_count.load(Ordering::SeqCst), 1);
        assert!(conc_engine.is_loaded());
    }
}
