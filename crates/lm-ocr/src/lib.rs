//! Limes offline OCR engine (PP-OCRv4 via ONNX Runtime, enabled in Session 7A).

/// Returns the crate identifier for smoke verification.
pub fn crate_name() -> &'static str {
    "lm-ocr"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(crate_name(), "lm-ocr");
    }
}
