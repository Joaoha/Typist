//! Deterministic dictation text transforms for Wispr Flow parity: spoken
//! self-corrections (backtrack), light cleanup, snippets, dictionary learning
//! and per-app style. Everything here is pure and local; the LLM-backed steps
//! live in `actions.rs` and only consume the prompts/instructions built here.

pub mod backtrack;
pub mod cleanup;
pub mod dictionary;
pub mod markdown;
pub mod snippets;
pub mod style;

/// A word in a source text: its byte span and its normalised form
/// (lowercase, apostrophes dropped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Word {
    pub start: usize,
    pub end: usize,
    pub norm: String,
}

fn is_apostrophe(c: char) -> bool {
    c == '\'' || c == '\u{2019}'
}

/// Split `text` into words. A word is a run of alphanumeric characters,
/// optionally joined by apostrophes ("don't" is one word). Everything else is
/// a separator, which makes matching case- and punctuation-insensitive.
pub(crate) fn words_with_spans(text: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut norm = String::new();
    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() {
            if start.is_none() {
                start = Some(i);
            }
            for lc in c.to_lowercase() {
                norm.push(lc);
            }
        } else if is_apostrophe(c) && start.is_some() {
            // Part of the word span, but not of its normalised form.
        } else if let Some(s) = start.take() {
            out.push(Word {
                start: s,
                end: i,
                norm: std::mem::take(&mut norm),
            });
        }
    }
    if let Some(s) = start {
        out.push(Word {
            start: s,
            end: text.len(),
            norm,
        });
    }
    out
}

/// Normalised word tokens of a phrase.
pub(crate) fn normalized_tokens(text: &str) -> Vec<String> {
    words_with_spans(text).into_iter().map(|w| w.norm).collect()
}

/// Uppercase the first character of `text`.
pub(crate) fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_split_on_punctuation_and_normalised() {
        let words = words_with_spans("Hello, World! Don't stop.");
        let norms: Vec<&str> = words.iter().map(|w| w.norm.as_str()).collect();
        assert_eq!(norms, vec!["hello", "world", "dont", "stop"]);
        assert_eq!(
            &"Hello, World! Don't stop."[words[2].start..words[2].end],
            "Don't"
        );
    }

    #[test]
    fn capitalize_first_handles_empty_and_unicode() {
        assert_eq!(capitalize_first(""), "");
        assert_eq!(capitalize_first("élan"), "Élan");
        assert_eq!(capitalize_first("ok then"), "Ok then");
    }
}
