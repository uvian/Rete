//! Limes cryptographic primitives: dual-tier identity, DeviceCert, E2EE, and BLAKE3.

/// Returns the crate identifier for smoke verification.
pub fn crate_name() -> &'static str {
    "lm-crypto"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(crate_name(), "lm-crypto");
    }
}
