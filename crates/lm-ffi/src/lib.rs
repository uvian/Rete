//! Limes UniFFI bindings layer for native Android Kotlin integration (implemented in Session 8).

/// Returns the protocol version exposed across the FFI boundary.
pub fn ffi_protocol_version() -> u16 {
    lm_core::protocol_version()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(ffi_protocol_version(), 1);
    }
}
