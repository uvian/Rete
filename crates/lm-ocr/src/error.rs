//! Typed errors for the Limes offline OCR engine (`lm-ocr`).

use std::path::PathBuf;

use thiserror::Error;

/// Structured errors returned by [`crate::OcrEngine`].
#[derive(Debug, Error)]
pub enum OcrError {
    #[error("offline OCR is disabled in configuration")]
    Disabled,

    #[error("OCR model files missing in `{model_dir}`: {}", missing_files.join(", "))]
    MissingModels {
        model_dir: PathBuf,
        missing_files: Vec<String>,
    },

    #[error("invalid OCR character dictionary at `{path}`: {reason}")]
    InvalidDictionary { path: PathBuf, reason: String },

    #[error("failed to decode input image: {0}")]
    ImageDecode(String),

    #[error("I/O error while reading OCR assets: {0}")]
    Io(#[from] std::io::Error),

    #[error("ONNX Runtime inference failed: {0}")]
    Inference(String),

    #[error("OCR engine state lock poisoned")]
    LockPoisoned,
}
