//! Snippets: a saved spoken cue expands into saved rich text (markdown).
//!
//! Matching is case- and punctuation-insensitive. A cue matches the whole
//! utterance. A snippet can also opt in to matching inside a longer
//! dictation (off by default, since a phrase such as "my address" is often
//! just words); embedded matches also need a cue of at least two words.

use super::{normalized_tokens, words_with_spans, Word};
use serde::{Deserialize, Serialize};
use specta::Type;

// A saved snippet. `expansion` is markdown (bold, links and lists).
// `embedded` opts in to expanding the cue inside a longer dictation.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Type)]
pub struct Snippet {
    pub id: String,
    pub cue: String,
    pub expansion: String,
    #[serde(default)]
    pub embedded: bool,
}

/// Minimum cue length (in words) for a cue to match inside a longer dictation.
const MIN_EMBEDDED_CUE_WORDS: usize = 2;

/// Snippets with usable cues, as (cue tokens, expansion), longest cue first so
/// a longer cue wins over a shorter one it contains.
fn prepared<'a>(snippets: impl Iterator<Item = &'a Snippet>) -> Vec<(Vec<String>, &'a str)> {
    let mut out: Vec<(Vec<String>, &str)> = snippets
        .filter(|s| !s.expansion.trim().is_empty())
        .map(|s| (normalized_tokens(&s.cue), s.expansion.as_str()))
        .filter(|(tokens, _)| !tokens.is_empty())
        .collect();
    out.sort_by_key(|(tokens, _)| std::cmp::Reverse(tokens.len()));
    out
}

/// The expansion of the snippet whose cue is the entire utterance, if any.
pub fn match_whole_utterance<'a>(text: &str, snippets: &'a [Snippet]) -> Option<&'a str> {
    let tokens = normalized_tokens(text);
    if tokens.is_empty() {
        return None;
    }
    prepared(snippets.iter())
        .into_iter()
        .find(|(cue, _)| *cue == tokens)
        .map(|(_, expansion)| expansion.trim())
}

/// True when the words starting at `at` spell out `cue`.
fn matches_at(words: &[Word], at: usize, cue: &[String]) -> bool {
    match words.get(at..at + cue.len()) {
        Some(window) => window.iter().zip(cue).all(|(w, c)| w.norm == *c),
        None => false,
    }
}

/// Replace every embedded cue phrase (of snippets that opted in) with its
/// expansion. Returns `None` when no cue was found, so callers can tell
/// "expanded" from "unchanged".
pub fn expand_embedded(text: &str, snippets: &[Snippet]) -> Option<String> {
    let cues: Vec<(Vec<String>, &str)> = prepared(snippets.iter().filter(|s| s.embedded))
        .into_iter()
        .filter(|(cue, _)| cue.len() >= MIN_EMBEDDED_CUE_WORDS)
        .collect();
    if cues.is_empty() {
        return None;
    }

    let words = words_with_spans(text);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut matched = false;
    let mut i = 0;
    while i < words.len() {
        let hit = cues.iter().find(|(cue, _)| matches_at(&words, i, cue));
        match hit {
            Some((cue, expansion)) => {
                out.push_str(&text[cursor..words[i].start]);
                out.push_str(expansion.trim());
                cursor = words[i + cue.len() - 1].end;
                i += cue.len();
                matched = true;
            }
            None => i += 1,
        }
    }
    if !matched {
        return None;
    }
    out.push_str(&text[cursor..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(cue: &str, expansion: &str) -> Snippet {
        Snippet {
            id: cue.to_string(),
            cue: cue.to_string(),
            expansion: expansion.to_string(),
            embedded: false,
        }
    }

    fn embedded(cue: &str, expansion: &str) -> Snippet {
        Snippet {
            embedded: true,
            ..snippet(cue, expansion)
        }
    }

    #[test]
    fn embedded_matching_is_opt_in() {
        let off = vec![snippet("my address", "1 Main St")];
        assert_eq!(expand_embedded("Ship it to my address today", &off), None);
        // Opted-out snippets still match on their own.
        assert_eq!(
            match_whole_utterance("My address.", &off),
            Some("1 Main St")
        );
        let on = vec![embedded("my address", "1 Main St")];
        let out = expand_embedded("Ship it to my address today", &on);
        assert_eq!(out.as_deref(), Some("Ship it to 1 Main St today"));
    }

    #[test]
    fn whole_utterance_matches_ignoring_case_and_punctuation() {
        let snippets = vec![snippet("my calendar link", "https://cal.example/me")];
        assert_eq!(
            match_whole_utterance("My calendar link.", &snippets),
            Some("https://cal.example/me")
        );
        assert_eq!(
            match_whole_utterance("  my, CALENDAR link!? ", &snippets),
            Some("https://cal.example/me")
        );
        assert_eq!(match_whole_utterance("my calendar", &snippets), None);
        assert_eq!(match_whole_utterance("", &snippets), None);
    }

    #[test]
    fn single_word_cue_only_matches_whole_utterance() {
        let snippets = vec![embedded("signature", "**Luke**\nCEO")];
        assert_eq!(
            match_whole_utterance("Signature.", &snippets),
            Some("**Luke**\nCEO")
        );
        assert_eq!(
            expand_embedded("Please add my signature here", &snippets),
            None
        );
    }

    #[test]
    fn embedded_cue_is_replaced_in_place() {
        let snippets = vec![embedded("my address", "1 Main St, Springfield")];
        assert_eq!(
            expand_embedded("Send it to my address, thanks.", &snippets).as_deref(),
            Some("Send it to 1 Main St, Springfield, thanks.")
        );
    }

    #[test]
    fn embedded_cue_needs_whole_words() {
        let snippets = vec![embedded("my address", "X")];
        // "addresses" is a different word.
        assert_eq!(expand_embedded("send my addresses", &snippets), None);
    }

    #[test]
    fn longest_cue_wins_and_all_occurrences_expand() {
        let snippets = vec![
            embedded("my link", "SHORT"),
            embedded("my link for zoom", "LONG"),
        ];
        assert_eq!(
            expand_embedded("Join my link for zoom or my link.", &snippets).as_deref(),
            Some("Join LONG or SHORT.")
        );
    }

    #[test]
    fn empty_cues_and_expansions_are_ignored() {
        let snippets = vec![embedded("  ", "X"), embedded("hello there", "   ")];
        assert_eq!(match_whole_utterance("hello there", &snippets), None);
        assert_eq!(expand_embedded("well hello there", &snippets), None);
    }
}
