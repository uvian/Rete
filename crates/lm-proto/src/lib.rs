//! Limes wire protocol definitions, version constants, and binary codecs.

/// Current Limes wire protocol version.
pub const PROTO_VERSION: u16 = 1;

/// Magic header prefix for Limes UDP discovery datagrams.
pub const UDP_MAGIC: [u8; 4] = *b"LM01";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_constants_match_spec() {
        assert_eq!(PROTO_VERSION, 1);
        assert_eq!(&UDP_MAGIC, b"LM01");
    }
}
