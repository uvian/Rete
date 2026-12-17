//! Limes headless core engine orchestrating identity, storage, networking, and sync state machines.

/// Returns the wire protocol version compiled into `lm-core`.
pub fn protocol_version() -> u16 {
    lm_proto::PROTO_VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(protocol_version(), 1);
    }
}
