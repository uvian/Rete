//! Zero-overhead Serde helper for fixed 64-byte arrays (Ed25519 signatures).
//!
//! Serializes as a 64-element tuple so `postcard` writes exactly 64 raw bytes
//! with no length prefix, matching `[u8; 32]` wire efficiency.

use std::fmt;

use serde::de::{Error, SeqAccess, Visitor};
use serde::ser::SerializeTuple;
use serde::{Deserializer, Serializer};

pub fn serialize<S>(bytes: &[u8; 64], serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let mut tup = serializer.serialize_tuple(64)?;
    for byte in bytes {
        tup.serialize_element(byte)?;
    }
    tup.end()
}

pub fn deserialize<'de, D>(deserializer: D) -> Result<[u8; 64], D::Error>
where
    D: Deserializer<'de>,
{
    struct Bytes64Visitor;

    impl<'de> Visitor<'de> for Bytes64Visitor {
        type Value = [u8; 64];

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a fixed 64-byte array")
        }

        fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
        where
            A: SeqAccess<'de>,
        {
            let mut buf = [0u8; 64];
            for (idx, slot) in buf.iter_mut().enumerate() {
                *slot = seq
                    .next_element()?
                    .ok_or_else(|| Error::invalid_length(idx, &self))?;
            }
            Ok(buf)
        }
    }

    deserializer.deserialize_tuple(64, Bytes64Visitor)
}
