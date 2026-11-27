//! Backtrack: drop wording the speaker abandoned with a spoken self-correction.
//!
//! Deterministic rules, applied before any cleanup or post-processing:
//!
//! - "scratch that" / "strike that" removes the preceding sentence or clause
//!   (back to the previous `.`, `!`, `?`, `;`, `,` or line break) together
//!   with the cue itself.
//! - "actually X" / "I mean X" replaces the immediately preceding phrase with
//!   X, but only when that is unambiguous: X is short (at most
//!   [`MAX_REPLACEMENT_WORDS`] words, up to the next punctuation mark) and its
//!   first word is the same kind as the first word it replaces (the last `k`
//!   words of the clause): the same word, both numbers, or both capitalised
//!   names. Anything else is left untouched, because "actually" and "I mean"
//!   are also ordinary words.

use super::{capitalize_first, words_with_spans, Word};

const SCRATCH_CUES: &[&[&str]] = &[&["scratch", "that"], &["strike", "that"]];
const REPLACE_CUES: &[&[&str]] = &[&["actually"], &["i", "mean"]];

/// Longest replacement ("X") a replace cue may introduce.
const MAX_REPLACEMENT_WORDS: usize = 4;

/// Upper bound on rewrites per dictation, as a guard against pathological input.
const MAX_PASSES: usize = 32;

const NUMBER_WORDS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "million",
    "noon",
    "midnight",
];

fn is_boundary(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | ';' | ',' | '\n')
}

fn is_sentence_end(c: char) -> bool {
    matches!(c, '.' | '!' | '?')
}

/// Punctuation that may sit between a clause and a cue, or right after a cue.
fn is_joining_punct(c: char) -> bool {
    matches!(
        c,
        ',' | ';' | ':' | '.' | '!' | '?' | '-' | '\u{2013}' | '\u{2014}' | '\u{2026}'
    )
}

fn trim_end_joining(text: &str) -> &str {
    text.trim_end_matches(|c: char| c.is_whitespace() || is_joining_punct(c))
}

/// Byte length of the whitespace/punctuation run at the start of `text`.
fn leading_joining_len(text: &str) -> usize {
    text.len()
        - text
            .trim_start_matches(|c: char| c.is_whitespace() || is_joining_punct(c))
            .len()
}

/// Index range (inclusive) of the first cue occurrence at or after word `from`.
fn find_cue(words: &[Word], cues: &[&[&str]], from: usize) -> Option<(usize, usize)> {
    (from..words.len()).find_map(|i| {
        cues.iter().find_map(|cue| {
            let window = words.get(i..i + cue.len())?;
            if window.iter().zip(cue.iter()).all(|(w, c)| w.norm == *c) {
                Some((i, i + cue.len() - 1))
            } else {
                None
            }
        })
    })
}

/// Join what is kept before a removed span with what follows it.
fn join_kept_and_rest(kept: &str, rest: &str) -> String {
    let kept = kept.trim_end();
    let rest = rest.trim_start();
    if kept.is_empty() {
        return capitalize_first(rest);
    }
    if rest.is_empty() {
        return kept
            .trim_end_matches([',', ';', ':'])
            .trim_end()
            .to_string();
    }
    if kept.ends_with(is_sentence_end) {
        format!("{} {}", kept, capitalize_first(rest))
    } else {
        format!("{} {}", kept, rest)
    }
}

/// Apply one "scratch that". Returns `None` when there is no such cue.
fn scratch_once(text: &str) -> Option<String> {
    let words = words_with_spans(text);
    let (first, last) = find_cue(&words, SCRATCH_CUES, 0)?;
    let cue_start = words[first].start;
    let cue_end = words[last].end;
    let rest_start = cue_end + leading_joining_len(&text[cue_end..]);

    let before = trim_end_joining(&text[..cue_start]);
    // Every boundary character is ASCII, so `+ 1` stays on a char boundary.
    let cut = before.rfind(is_boundary).map(|i| i + 1).unwrap_or(0);
    Some(join_kept_and_rest(&text[..cut], &text[rest_start..]))
}

fn is_numeric(text: &str, word: &Word) -> bool {
    text[word.start..word.end]
        .chars()
        .any(|c| c.is_ascii_digit())
        || NUMBER_WORDS.contains(&word.norm.as_str())
}

fn is_capitalized(text: &str, word: &Word) -> bool {
    word.norm != "i"
        && text[word.start..word.end]
            .chars()
            .next()
            .is_some_and(|c| c.is_uppercase())
}

/// Whether `replacement` plausibly corrects `replaced` (see the module docs).
fn same_kind(text: &str, replaced: &Word, replacement: &Word) -> bool {
    replaced.norm == replacement.norm
        || (is_numeric(text, replaced) && is_numeric(text, replacement))
        || (is_capitalized(text, replaced) && is_capitalized(text, replacement))
}

/// Try to apply the replace cue spanning words `first..=last`.
fn try_replace_at(text: &str, words: &[Word], first: usize, last: usize) -> Option<String> {
    // The clause before the cue: words after the previous boundary.
    let before = trim_end_joining(&text[..words[first].start]);
    let clause_start = before.rfind(is_boundary).map(|i| i + 1).unwrap_or(0);
    let clause: Vec<&Word> = words[..first]
        .iter()
        .filter(|w| w.start >= clause_start)
        .collect();

    // The replacement: words after the cue, up to the next boundary.
    let after_cue = words[last].end;
    let repl_start = after_cue + leading_joining_len(&text[after_cue..]);
    let repl_end = text[repl_start..]
        .find(is_boundary)
        .map(|i| repl_start + i)
        .unwrap_or(text.len());
    let replacement: Vec<&Word> = words[last + 1..]
        .iter()
        .take_while(|w| w.end <= repl_end)
        .collect();

    let n = replacement.len();
    if n == 0 || n > MAX_REPLACEMENT_WORDS {
        return None;
    }
    // X replaces the last `k` words of the clause; prefer the longest `k`
    // whose first word is the same kind as X's first word.
    let k = (1..=n.min(clause.len()))
        .rev()
        .find(|&k| same_kind(text, clause[clause.len() - k], replacement[0]))?;
    let replaced_start = clause[clause.len() - k].start;

    let new_text = &text[replacement[0].start..replacement[n - 1].end];
    Some(format!(
        "{}{}{}",
        &text[..replaced_start],
        new_text,
        &text[replacement[n - 1].end..]
    ))
}

/// Apply the first applicable "actually"/"I mean" correction.
fn replace_once(text: &str) -> Option<String> {
    let words = words_with_spans(text);
    let mut from = 0;
    while let Some((first, last)) = find_cue(&words, REPLACE_CUES, from) {
        if let Some(out) = try_replace_at(text, &words, first, last) {
            return Some(out);
        }
        from = first + 1;
    }
    None
}

/// Remove abandoned wording from spoken self-corrections.
pub fn apply_backtrack(text: &str) -> String {
    let mut current = text.to_string();
    for _ in 0..MAX_PASSES {
        match scratch_once(&current) {
            Some(next) => current = next,
            None => break,
        }
    }
    for _ in 0..MAX_PASSES {
        match replace_once(&current) {
            Some(next) => current = next,
            None => break,
        }
    }
    current
}

#[cfg(test)]
mod tests {
    use super::apply_backtrack;

    #[test]
    fn scratch_that_removes_the_preceding_sentence() {
        assert_eq!(
            apply_backtrack("Let's meet at 5pm. Scratch that. Let's meet at 6pm."),
            "Let's meet at 6pm."
        );
        assert_eq!(
            apply_backtrack("Thanks for the update. I'll call you at noon, scratch that."),
            "Thanks for the update."
        );
    }

    #[test]
    fn scratch_that_removes_only_the_preceding_clause() {
        assert_eq!(
            apply_backtrack("I'll bring chips, salsa, scratch that, drinks."),
            "I'll bring chips, drinks."
        );
        assert_eq!(
            apply_backtrack("I'll bring the chips, scratch that, I'll bring drinks."),
            "I'll bring drinks."
        );
    }

    #[test]
    fn scratch_that_capitalises_a_new_sentence_start() {
        assert_eq!(
            apply_backtrack("The demo is Monday. It runs long, scratch that, it is short."),
            "The demo is Monday. It is short."
        );
        assert_eq!(
            apply_backtrack("hello world scratch that goodbye"),
            "Goodbye"
        );
    }

    #[test]
    fn scratch_that_handles_repeats_and_edges() {
        assert_eq!(
            apply_backtrack("One. Two. Scratch that. Three. Scratch that. Four."),
            "One. Four."
        );
        assert_eq!(apply_backtrack("Scratch that."), "");
        assert_eq!(apply_backtrack("Strike that, all good."), "All good.");
    }

    #[test]
    fn actually_replaces_a_number() {
        assert_eq!(
            apply_backtrack("Let's meet at 5, actually 6."),
            "Let's meet at 6."
        );
        assert_eq!(
            apply_backtrack("We need three, actually, four chairs."),
            "We need four chairs."
        );
    }

    #[test]
    fn i_mean_replaces_a_name() {
        assert_eq!(
            apply_backtrack("Send it to John, I mean Jane."),
            "Send it to Jane."
        );
        assert_eq!(
            apply_backtrack("See you Tuesday, actually Wednesday"),
            "See you Wednesday"
        );
    }

    #[test]
    fn actually_replaces_a_phrase_with_a_shared_first_word() {
        assert_eq!(
            apply_backtrack("I want the red one, actually the blue one."),
            "I want the blue one."
        );
        assert_eq!(
            apply_backtrack("Call me at 5pm, I mean at 6pm."),
            "Call me at 6pm."
        );
    }

    #[test]
    fn ambiguous_actually_is_left_alone() {
        for text in [
            "That works, actually great.",
            "I actually like it.",
            "It's good, I mean really good.",
            "Fine, actually.",
            "Ask Bob about it, actually Tom.",
            "I'll see Dave, actually Dave said he is running late today.",
            "Actually, I think we should go.",
            "I mean it.",
        ] {
            assert_eq!(apply_backtrack(text), text, "changed: {text}");
        }
    }

    #[test]
    fn text_without_cues_is_unchanged() {
        let text = "Nothing to see here, move along.";
        assert_eq!(apply_backtrack(text), text);
        assert_eq!(apply_backtrack(""), "");
    }
}
