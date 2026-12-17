//! Limes local persistence layer: SQLite WAL+FTS5, CAS cache, .part transfers, and migrations.

/// Returns the crate identifier for smoke verification.
pub fn crate_name() -> &'static str {
    "lm-storage"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(crate_name(), "lm-storage");
    }
}
