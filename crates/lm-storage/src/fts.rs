//! Zero-dependency CJK space-insertion tokenizer and FTS5 query builder.
//!
//! SQLite's built-in `unicode61` tokenizer splits only on whitespace and punctuation,
//! so contiguous Chinese text such as `"控规评审会"` becomes a single token and cannot
//! match `"控规"`. Following `docs/03-storage-and-schema.md` Section 3:
//! - On index write: isolate every CJK Unified Ideograph with spaces while keeping
//!   contiguous Latin/numeric tokens intact (`"明天开控规总图_v3.dwg评审会"` ->
//!   `"明 天 开 控 规 总 图 v3 dwg 评 审 会"`).
//! - On search query: apply the same split, wrapping contiguous CJK runs in FTS5
//!   exact phrase quotes (`'"控 规"'`) and appending prefix `*` to alphanumeric terms
//!   (`'"控 规" v3*'`).

/// Returns `true` if `ch` is a CJK Unified / Compatibility Ideograph that must be
/// space-separated for sub-word FTS5 indexing and searching.
#[inline]
pub fn is_cjk_ideograph(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF   // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0x20000..=0x2A6DF // Extension B
        | 0x2A700..=0x2B73F // Extension C
        | 0x2B740..=0x2B81F // Extension D
        | 0x2B820..=0x2CEAF // Extension E
        | 0x2CEB0..=0x2EBEF // Extension F
        | 0x30000..=0x3134F // Extension G
        | 0x31350..=0x323AF // Extension H
    )
}

/// Preprocesses raw message text or file metadata into space-delimited tokens suitable
/// for insertion into `messages_fts.searchable_text`.
pub fn prepare_fts_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + input.len() / 2);
    let mut prev_was_non_cjk_word = false;

    for ch in input.chars() {
        if is_cjk_ideograph(ch) {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            out.push(ch);
            out.push(' ');
            prev_was_non_cjk_word = false;
        } else if ch.is_alphanumeric() {
            if !prev_was_non_cjk_word && !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_was_non_cjk_word = true;
        } else {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            prev_was_non_cjk_word = false;
        }
    }

    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Builds a safe SQLite FTS5 `MATCH` query from raw user input.
///
/// - Contiguous CJK runs become exact space-separated phrases (`"控 规"`), supporting
///   1-char, 2-char, and arbitrary-length Chinese substring matching.
/// - Contiguous non-CJK alphanumeric tokens become prefix terms (`v3*`).
/// - FTS5 boolean keywords (`AND`, `OR`, `NOT`, `NEAR`) are quoted so user input can
///   never trigger FTS5 syntax errors.
/// - Returns `None` when the query contains no searchable characters.
pub fn build_fts_query(raw_query: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut cjk_run: Vec<char> = Vec::new();
    let mut word_run = String::new();

    let flush_cjk = |cjk_run: &mut Vec<char>, terms: &mut Vec<String>| {
        if !cjk_run.is_empty() {
            let mut phrase = String::with_capacity(cjk_run.len() * 4 + 2);
            phrase.push('"');
            for (i, ch) in cjk_run.iter().enumerate() {
                if i > 0 {
                    phrase.push(' ');
                }
                phrase.push(*ch);
            }
            phrase.push('"');
            terms.push(phrase);
            cjk_run.clear();
        }
    };

    let flush_word = |word_run: &mut String, terms: &mut Vec<String>| {
        if !word_run.is_empty() {
            let upper = word_run.to_ascii_uppercase();
            let is_fts_keyword = matches!(upper.as_str(), "AND" | "OR" | "NOT" | "NEAR");
            if is_fts_keyword {
                terms.push(format!("\"{word_run}\"*"));
            } else {
                terms.push(format!("{word_run}*"));
            }
            word_run.clear();
        }
    };

    for ch in raw_query.chars() {
        if is_cjk_ideograph(ch) {
            flush_word(&mut word_run, &mut terms);
            cjk_run.push(ch);
        } else if ch.is_alphanumeric() {
            flush_cjk(&mut cjk_run, &mut terms);
            for lc in ch.to_lowercase() {
                word_run.push(lc);
            }
        } else {
            flush_cjk(&mut cjk_run, &mut terms);
            flush_word(&mut word_run, &mut terms);
        }
    }
    flush_cjk(&mut cjk_run, &mut terms);
    flush_word(&mut word_run, &mut terms);

    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

/// Extracts human-searchable text from a message's `msg_type` and `content`.
///
/// For `text` / `system` messages, indexes `content` directly.
/// For JSON-structured `file` / `folder` / `image` messages, extracts common metadata fields
/// (`file_name`, `folder_name`, `rel_path`, `caption`, `ocr_text`, `text`) so file names and
/// captions are searchable via FTS5.
pub fn extract_searchable_source(msg_type: &str, content: &str) -> String {
    if matches!(msg_type, "file" | "folder" | "image")
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(content)
        && let Some(obj) = val.as_object()
    {
        let mut parts = Vec::new();
        for key in [
            "file_name",
            "folder_name",
            "rel_path",
            "caption",
            "ocr_text",
            "text",
        ] {
            if let Some(s) = obj.get(key).and_then(|v| v.as_str())
                && !s.is_empty()
            {
                parts.push(s);
            }
        }
        if !parts.is_empty() {
            return parts.join(" ");
        }
    }
    content.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_index_preprocessing_example() {
        let out = prepare_fts_text("明天开控规总图_v3.dwg评审会");
        assert_eq!(out, "明 天 开 控 规 总 图 v3 dwg 评 审 会");
    }

    #[test]
    fn spec_query_builder_examples() {
        assert_eq!(build_fts_query("控规").as_deref(), Some("\"控 规\""));
        assert_eq!(build_fts_query("控规 v3").as_deref(), Some("\"控 规\" v3*"));
        assert_eq!(build_fts_query("控").as_deref(), Some("\"控\""));
        assert_eq!(
            build_fts_query("控规总图_v3.dwg").as_deref(),
            Some("\"控 规 总 图\" v3* dwg*")
        );
        assert_eq!(build_fts_query("   --- !!!   "), None);
        assert_eq!(
            build_fts_query("AND OR NOT").as_deref(),
            Some("\"and\"* \"or\"* \"not\"*")
        );
    }
}
