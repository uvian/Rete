//! Limes networking layer: multi-NIC discovery, QUIC mTLS transport, and dual-homed relay.

/// Returns the crate identifier for smoke verification.
pub fn crate_name() -> &'static str {
    "lm-net"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(crate_name(), "lm-net");
    }
}
