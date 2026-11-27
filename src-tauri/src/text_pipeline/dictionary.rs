//! Dictionary helpers: starred priority terms, use counts, and learning new
//! terms from the corrections a user makes to a transcript.

use super::normalized_tokens;
use std::collections::{HashMap, HashSet};

/// Most suggestions offered for a single edit.
const MAX_SUGGESTIONS: usize = 10;
/// Longest multi-word name suggested as one entry ("New York City").
const MAX_PHRASE_WORDS: usize = 3;
/// Above this many token pairs the LCS diff is skipped for a set difference.
const MAX_LCS_CELLS: usize = 250_000;

fn is_starred(word: &str, starred: &[String]) -> bool {
    starred
        .iter()
        .any(|s| s.trim().eq_ignore_ascii_case(word.trim()))
}

/// Dictionary terms in the order they should be given to Whisper's initial
/// prompt. Whisper keeps the END of an over-long prompt and is most
/// influenced by recent context, so the least important terms come first and
/// starred terms come last; within each group, more-used terms come later.
pub fn whisper_prompt_terms(
    custom_words: &[String],
    starred: &[String],
    use_counts: &HashMap<String, u32>,
) -> Vec<String> {
    let mut terms: Vec<(bool, u32, usize, &String)> = custom_words
        .iter()
        .enumerate()
        .filter(|(_, w)| !w.trim().is_empty())
        .map(|(i, w)| {
            let count = use_counts.get(w).copied().unwrap_or(0);
            (is_starred(w, starred), count, i, w)
        })
        .collect();
    terms.sort();
    terms.into_iter().map(|(_, _, _, w)| w.clone()).collect()
}

/// Dictionary terms with starred terms first (for engines that take the
/// vocabulary in priority order, and for display).
pub fn priority_ordered_terms(custom_words: &[String], starred: &[String]) -> Vec<String> {
    let (mut first, rest): (Vec<String>, Vec<String>) = custom_words
        .iter()
        .filter(|w| !w.trim().is_empty())
        .cloned()
        .partition(|w| is_starred(w, starred));
    first.extend(rest);
    first
}

/// Post-processing instruction naming the starred terms, if any are in the
/// dictionary.
pub fn priority_instruction(custom_words: &[String], starred: &[String]) -> Option<String> {
    let terms: Vec<&str> = custom_words
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty() && is_starred(w, starred))
        .collect();
    if terms.is_empty() {
        return None;
    }
    Some(format!(
        "Priority terms: these matter most, so take extra care to spell them exactly as written whenever they are spoken: {}.",
        terms.join(", ")
    ))
}

/// Dictionary entries that occur in `text` (case- and punctuation-
/// insensitive, whole words; multi-word entries must appear in sequence).
pub fn words_used(text: &str, custom_words: &[String]) -> Vec<String> {
    let tokens = normalized_tokens(text);
    let mut seen = HashSet::new();
    custom_words
        .iter()
        .filter(|w| {
            let needle = normalized_tokens(w);
            !needle.is_empty()
                && tokens
                    .windows(needle.len())
                    .any(|win| win == needle.as_slice())
        })
        .filter(|w| seen.insert(w.to_lowercase()))
        .cloned()
        .collect()
}

/// Strip surrounding punctuation from a whitespace token, keeping inner
/// characters ("GPT-4", "O'Neil").
fn clean_token(raw: &str) -> &str {
    raw.trim_matches(|c: char| !c.is_alphanumeric())
}

/// Indexes of `after` tokens that are not part of the longest common
/// subsequence with `before`, i.e. the words the user typed in.
fn inserted_indexes(before: &[&str], after: &[&str]) -> Vec<usize> {
    if before.len().saturating_mul(after.len()) > MAX_LCS_CELLS {
        let known: HashSet<&str> = before.iter().copied().collect();
        return (0..after.len())
            .filter(|&j| !known.contains(after[j]))
            .collect();
    }
    let (n, m) = (before.len(), after.len());
    // lcs[i][j] = LCS length of before[i..] and after[j..].
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if before[i] == after[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut inserted = Vec::new();
    let (mut i, mut j) = (0, 0);
    while j < m {
        if i < n && before[i] == after[j] {
            i += 1;
            j += 1;
        } else if i < n && lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            inserted.push(j);
            j += 1;
        }
    }
    inserted
}

/// Whether a token looks like a name, acronym or product term worth adding.
fn looks_like_term(token: &str, sentence_initial: bool) -> bool {
    let letters = token.chars().filter(|c| c.is_alphabetic()).count();
    if letters == 0 || token.chars().count() < 2 {
        return false;
    }
    if matches!(token, "I" | "I'm" | "I'll" | "I've" | "I'd") {
        return false;
    }
    let mut chars = token.chars();
    let first_upper = chars.next().is_some_and(|c| c.is_uppercase());
    // Capitals or digits after the first letter: "iPhone", "ChargeBee", "GPT4".
    let inner_marks = chars.any(|c| c.is_uppercase() || c.is_ascii_digit());
    if inner_marks {
        return true;
    }
    // A plain capitalised word only counts mid-sentence: "Then" at a sentence
    // start is just capitalisation.
    first_upper && !sentence_initial
}

/// Turn the pending run of term tokens into one suggestion.
fn flush_phrase(phrase: &mut Vec<&str>, suggestions: &mut Vec<String>, known: &HashSet<String>) {
    if phrase.is_empty() {
        return;
    }
    let term = phrase.join(" ");
    let lower = term.to_lowercase();
    if !known.contains(&lower) && !suggestions.iter().any(|s| s.to_lowercase() == lower) {
        suggestions.push(term);
    }
    phrase.clear();
}

/// New proper nouns and terms the user introduced when editing `before` into
/// `after`, excluding anything already transcribed or already in the
/// dictionary. Adjacent terms are grouped ("New York").
pub fn suggest_new_terms(before: &str, after: &str, existing: &[String]) -> Vec<String> {
    let before_tokens: Vec<&str> = before
        .split_whitespace()
        .map(clean_token)
        .filter(|t| !t.is_empty())
        .collect();
    let raw_after: Vec<&str> = after.split_whitespace().collect();
    // (token, sentence-initial) for each non-empty after token.
    let mut after_tokens: Vec<(&str, bool)> = Vec::new();
    let mut next_is_initial = true;
    for raw in raw_after {
        let token = clean_token(raw);
        if !token.is_empty() {
            after_tokens.push((token, next_is_initial));
        }
        next_is_initial =
            raw.ends_with(['.', '!', '?', ':']) || (token.is_empty() && next_is_initial);
    }

    let after_words: Vec<&str> = after_tokens.iter().map(|(t, _)| *t).collect();
    let inserted: HashSet<usize> = inserted_indexes(&before_tokens, &after_words)
        .into_iter()
        .collect();
    // Already in the dictionary (any case), or already transcribed exactly
    // like this (a case change such as "john" -> "John" is a correction).
    let known: HashSet<String> = existing.iter().map(|w| w.trim().to_lowercase()).collect();
    let transcribed: HashSet<&str> = before_tokens.iter().copied().collect();

    let mut suggestions: Vec<String> = Vec::new();
    let mut phrase: Vec<&str> = Vec::new();
    for (j, &(token, initial)) in after_tokens.iter().enumerate() {
        let candidate = inserted.contains(&j)
            && !transcribed.contains(token)
            && !known.contains(&token.to_lowercase())
            && looks_like_term(token, initial && phrase.is_empty());
        if candidate && phrase.len() < MAX_PHRASE_WORDS {
            phrase.push(token);
        } else {
            flush_phrase(&mut phrase, &mut suggestions, &known);
            if candidate {
                phrase.push(token);
            }
        }
    }
    flush_phrase(&mut phrase, &mut suggestions, &known);
    suggestions.truncate(MAX_SUGGESTIONS);
    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn whisper_terms_put_starred_and_frequent_terms_last() {
        let custom = words(&["Alpha", "Beta", "Gamma", "Delta"]);
        let starred = words(&["beta"]);
        let counts = HashMap::from([("Gamma".to_string(), 5), ("Delta".to_string(), 1)]);
        assert_eq!(
            whisper_prompt_terms(&custom, &starred, &counts),
            words(&["Alpha", "Delta", "Gamma", "Beta"])
        );
    }

    #[test]
    fn priority_order_and_instruction_use_starred_terms() {
        let custom = words(&["Alpha", "Beta", " "]);
        let starred = words(&["Beta", "NotInDictionary"]);
        assert_eq!(
            priority_ordered_terms(&custom, &starred),
            words(&["Beta", "Alpha"])
        );
        let instruction = priority_instruction(&custom, &starred).expect("starred term present");
        assert!(instruction.contains("Beta"));
        assert!(!instruction.contains("Alpha"));
        assert!(!instruction.contains("NotInDictionary"));
        assert!(priority_instruction(&custom, &[]).is_none());
    }

    #[test]
    fn counts_whole_word_and_phrase_uses() {
        let custom = words(&["Kubernetes", "MacBook Pro", "Go", "go"]);
        assert_eq!(
            words_used("I run kubernetes on my macbook pro.", &custom),
            words(&["Kubernetes", "MacBook Pro"])
        );
        // "going" is not "go"; duplicates differing by case count once.
        assert!(words_used("going home", &custom).is_empty());
        assert_eq!(words_used("Go go!", &custom), words(&["Go"]));
    }

    #[test]
    fn suggests_corrected_proper_nouns() {
        let before = "I met with john from charge bee yesterday.";
        let after = "I met with John from ChargeBee yesterday.";
        assert_eq!(
            suggest_new_terms(before, after, &[]),
            words(&["John", "ChargeBee"])
        );
    }

    #[test]
    fn groups_adjacent_names_and_skips_known_terms() {
        let before = "we flew to new york with sam";
        let after = "We flew to New York with Sam.";
        assert_eq!(
            suggest_new_terms(before, after, &words(&["sam"])),
            words(&["New York"])
        );
    }

    #[test]
    fn ignores_sentence_starts_common_words_and_unchanged_names() {
        let before = "Alice said hi. then we left";
        let after = "Alice said hi. Then we left quickly.";
        assert!(suggest_new_terms(before, after, &[]).is_empty());
        assert!(suggest_new_terms("same text", "same text", &[]).is_empty());
        // Acronyms and mixed-case terms count even at a sentence start.
        assert_eq!(
            suggest_new_terms("use the api", "AWS. use the iPhone API", &[]),
            words(&["AWS", "iPhone API"])
        );
    }
}
