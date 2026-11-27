//! Backtrack: drop wording the speaker abandoned with a spoken self-correction.
//!
//! Deterministic rules, applied before any cleanup or post-processing:
//!
//! - "scratch that" / "strike that" removes the preceding sentence or clause
//!   (back to the previous `.`, `!`, `?`, `;`, `,` or line break) together
//!   with the cue itself, but only when the cue stands alone: punctuation (or
//!   the start of the text) before it, and punctuation (or the end) after it.
//!   "I need to scratch that itch" is left alone.
//! - "actually X" / "I mean X" replaces the immediately preceding phrase with
//!   X, but only when that is unambiguous. The cue must sit inside a sentence
//!   (never at its start) and the search never crosses `.`, `!` or `?`. X is
//!   at most [`MAX_REPLACEMENT_WORDS`] words, up to the next punctuation mark,
//!   and replaces exactly as many words before the cue. The first pair of
//!   words must be the same kind: the same word, both numbers, or both
//!   capitalised names (a sentence-initial capital is not a name). Later
//!   pairs may also both be plain words. Anything else is left untouched,
//!   because "actually" and "I mean" are also ordinary words.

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

/// Whether the cue spanning `start..end` is set off by punctuation (or the
/// text edges) on both sides, i.e. spoken as a command rather than as words.
fn stands_alone(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].trim_end();
    let after = text[end..].trim_start();
    let set_off_before = before.is_empty() || before.ends_with(is_joining_punct);
    let set_off_after = after.is_empty() || after.starts_with(is_joining_punct);
    set_off_before && set_off_after
}

/// Apply the first stand-alone "scratch that". `None` when there is none.
fn scratch_once(text: &str) -> Option<String> {
    let words = words_with_spans(text);
    let mut from = 0;
    while let Some((first, last)) = find_cue(&words, SCRATCH_CUES, from) {
        let cue_start = words[first].start;
        let cue_end = words[last].end;
        if stands_alone(text, cue_start, cue_end) {
            let rest_start = cue_end + leading_joining_len(&text[cue_end..]);
            let before = trim_end_joining(&text[..cue_start]);
            // Every boundary character is ASCII, so `+ 1` stays on a char boundary.
            let cut = before.rfind(is_boundary).map(|i| i + 1).unwrap_or(0);
            return Some(join_kept_and_rest(&text[..cut], &text[rest_start..]));
        }
        from = first + 1;
    }
    None
}

fn is_numeric(text: &str, word: &Word) -> bool {
    text[word.start..word.end]
        .chars()
        .any(|c| c.is_ascii_digit())
        || NUMBER_WORDS.contains(&word.norm.as_str())
}

/// True when `word` starts a sentence (or the text).
fn is_sentence_initial(text: &str, word: &Word) -> bool {
    let before = text[..word.start].trim_end();
    before.is_empty() || before.ends_with(is_sentence_end)
}

/// A capitalised word that is not just capitalised for starting a sentence.
fn is_name(text: &str, word: &Word) -> bool {
    word.norm != "i"
        && !is_sentence_initial(text, word)
        && text[word.start..word.end]
            .chars()
            .next()
            .is_some_and(|c| c.is_uppercase())
}

fn is_plain(text: &str, word: &Word) -> bool {
    !is_numeric(text, word) && !is_name(text, word)
}

/// Whether `replacement` plausibly corrects `replaced` as the same kind of
/// word (see the module docs).
fn same_kind(text: &str, replaced: &Word, replacement: &Word) -> bool {
    replaced.norm == replacement.norm
        || (is_numeric(text, replaced) && is_numeric(text, replacement))
        || (is_name(text, replaced) && is_name(text, replacement))
}

/// Try to apply the replace cue spanning words `first..=last`.
fn try_replace_at(text: &str, words: &[Word], first: usize, last: usize) -> Option<String> {
    // The cue must follow words in the same sentence, never start one
    // ("Thanks John. Actually Mary will do it."). Only soft punctuation is
    // trimmed, so `.!?` stays visible.
    let before = text[..words[first].start].trim_end_matches(|c: char| {
        c.is_whitespace() || (is_joining_punct(c) && !is_sentence_end(c))
    });
    if before.is_empty() || before.ends_with(is_sentence_end) {
        return None;
    }
    // The clause before the cue: words after the previous boundary. `.!?`
    // are boundaries, so the search never reaches an earlier sentence.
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

    // X replaces exactly as many words as it has, never more.
    let n = replacement.len();
    if n == 0 || n > MAX_REPLACEMENT_WORDS || clause.len() < n {
        return None;
    }
    let replaced = &clause[clause.len() - n..];
    // The first pair anchors the correction; later pairs may also both be
    // plain words ("the red one" -> "the blue one").
    if !same_kind(text, replaced[0], replacement[0]) {
        return None;
    }
    let aligned = replaced
        .iter()
        .zip(&replacement)
        .all(|(a, b)| same_kind(text, a, b) || (is_plain(text, a) && is_plain(text, b)));
    if !aligned {
        return None;
    }
    let replaced_start = replaced[0].start;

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
            apply_backtrack("hello world, scratch that, goodbye"),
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
            apply_backtrack("Meet in room 4, actually 5, at noon."),
            "Meet in room 5, at noon."
        );
    }

    #[test]
    fn scratch_that_used_literally_is_left_alone() {
        for text in [
            "I need to scratch that itch.",
            "Don't scratch that surface, it's new.",
            "Strike that pose for the camera.",
            "hello world scratch that goodbye",
            "I need to scratch that.",
        ] {
            assert_eq!(apply_backtrack(text), text, "changed: {text}");
        }
    }

    #[test]
    fn replace_cues_never_cross_sentences() {
        for text in [
            "Thanks John. Actually Mary will do it.",
            "There are 10 people. Actually 5 left.",
            "It was Monday. I mean Tuesday was busy too.",
        ] {
            assert_eq!(apply_backtrack(text), text, "changed: {text}");
        }
    }

    #[test]
    fn replacement_never_swallows_more_words_than_it_has() {
        for text in [
            "Hi Mark, actually Steve said no.",
            "Version 2 shipped, actually 3 bugs remain.",
            "We need three, actually, four chairs.",
            "John, I mean Jane, will come.",
        ] {
            assert_eq!(apply_backtrack(text), text, "changed: {text}");
        }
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
