//! Cleanup levels. `Light` is deterministic (filler removal and punctuation
//! tidy). `Medium` and `High` add a post-processing LLM pass with escalating
//! prompts when a provider is configured, and fall back to `Light` otherwise.

use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use specta::Type;

// `Default` (None) is what stores written before cleanup levels existed get,
// so upgrades keep their old output; fresh installs start on Light through
// `get_default_settings`.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type, Default)]
#[serde(rename_all = "lowercase")]
pub enum CleanupLevel {
    #[default]
    None,
    Light,
    Medium,
    High,
}

/// Built-in prompt for `Medium`: tidy, but keep the speaker's wording.
pub const MEDIUM_PROMPT: &str = "Clean up this dictated text:\n1. Fix spelling, capitalization, grammar and punctuation\n2. Remove filler words, false starts, stutters and accidental repetitions\n3. Replace spoken punctuation with symbols and convert number words to digits where natural\n\nKeep the speaker's wording, meaning and word order. Do not summarise, paraphrase or add content.\n\nReturn only the cleaned text.\n\nTranscript:\n${output}";

/// Built-in prompt for `High`: polish into clear written prose.
pub const HIGH_PROMPT: &str = "Polish this dictated text into clear, well-written prose:\n1. Fix spelling, capitalization, grammar and punctuation\n2. Remove filler words, false starts, repetition and self-corrections, keeping only the final intended wording\n3. Tighten rambling sentences and split run-on sentences\n4. When the speaker lists several items, format them as a list with one item per line\n\nPreserve the meaning, facts, names and the speaker's voice. Do not add information.\n\nReturn only the polished text.\n\nTranscript:\n${output}";

/// The LLM prompt for a level, if that level uses one.
pub fn llm_prompt(level: CleanupLevel) -> Option<&'static str> {
    match level {
        CleanupLevel::Medium => Some(MEDIUM_PROMPT),
        CleanupLevel::High => Some(HIGH_PROMPT),
        CleanupLevel::None | CleanupLevel::Light => None,
    }
}

static EN_FILLERS: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(?:um+|uh+|uhm+|erm+)\b").expect("valid regex"));
// "you know" / "I mean" used as discourse fillers, i.e. set off by commas or
// at a sentence start. Without the comma they are real words ("you know it").
static DISCOURSE_AT_START: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^\s*(?:you know|i mean)\s*,\s*").expect("valid regex"));
static DISCOURSE_AFTER_SENTENCE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)([.!?])\s+(?:you know|i mean)\s*,\s*(\p{Ll})?").expect("valid regex")
});
static DISCOURSE_BETWEEN_COMMAS: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\s*,\s*you know\s*,\s*").expect("valid regex"));
static DISCOURSE_AT_END: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\s*,\s*you know\s*([.!?]|$)").expect("valid regex"));

static SPACE_BEFORE_COMMA: Lazy<Regex> = Lazy::new(|| Regex::new(r"[ \t]+,").expect("valid regex"));
// Only before a mark that ends a word, so ".NET" or ":)" keep their space.
static SPACE_BEFORE_PERIOD: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[ \t]+\.(\s|$)").expect("valid regex"));
static SPACE_BEFORE_OTHER_PUNCT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[ \t]+([!?;:])(\s|$)").expect("valid regex"));
static REPEATED_SOFT_PUNCT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"([,;:])(?:[ \t]*[,;:])+").expect("valid regex"));
static SOFT_BEFORE_HARD_PUNCT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[,;:][ \t]*([.!?])").expect("valid regex"));
static MISSING_SPACE_AFTER_COMMA: Lazy<Regex> =
    Lazy::new(|| Regex::new(r",(\p{L})").expect("valid regex"));
static MULTI_SPACE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[ \t]{2,}").expect("valid regex"));

// Auto-detected speech may be any language, and "um" is a real word in some,
// so English fillers are only removed when English is selected.
fn is_english(language: &str) -> bool {
    language.starts_with("en")
}

/// Remove hesitation fillers (and a comma right after one), but not when
/// hyphenated into a word such as "uh-huh".
fn remove_fillers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for m in EN_FILLERS.find_iter(text) {
        if text[..m.start()].ends_with('-') || text[m.end()..].starts_with('-') {
            continue;
        }
        out.push_str(&text[cursor..m.start()]);
        cursor = m.end();
        if text[cursor..].starts_with(',') {
            cursor += 1;
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// Deterministic `Light` cleanup: remove fillers and tidy punctuation.
///
/// `language` is the transcription language setting ("auto", "en", "fr", ...).
/// English fillers are only removed when English is selected, and French
/// keeps its typographic space before `!?;:`.
pub fn light_cleanup(text: &str, language: &str) -> String {
    let started_uppercase = text
        .chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| c.is_uppercase());

    let mut out = text.to_string();
    if is_english(language) {
        out = remove_fillers(&out);
        out = DISCOURSE_AT_START.replace(&out, "").into_owned();
        // The word after the filler now starts the sentence.
        out = DISCOURSE_AFTER_SENTENCE
            .replace_all(&out, |caps: &regex::Captures| {
                let next = caps.get(2).map(|m| m.as_str().to_uppercase());
                format!("{} {}", &caps[1], next.unwrap_or_default())
            })
            .into_owned();
        out = DISCOURSE_BETWEEN_COMMAS.replace_all(&out, " ").into_owned();
        out = DISCOURSE_AT_END.replace_all(&out, "$1").into_owned();
    }

    out = SPACE_BEFORE_COMMA.replace_all(&out, ",").into_owned();
    out = SPACE_BEFORE_PERIOD.replace_all(&out, ".$1").into_owned();
    if !language.starts_with("fr") {
        out = SPACE_BEFORE_OTHER_PUNCT
            .replace_all(&out, "$1$2")
            .into_owned();
    }
    out = REPEATED_SOFT_PUNCT.replace_all(&out, "$1").into_owned();
    out = SOFT_BEFORE_HARD_PUNCT.replace_all(&out, "$1").into_owned();
    out = MISSING_SPACE_AFTER_COMMA
        .replace_all(&out, ", $1")
        .into_owned();
    out = MULTI_SPACE.replace_all(&out, " ").into_owned();

    let trimmed = out
        .trim()
        .trim_start_matches([',', ';', ':'])
        .trim_start()
        .to_string();
    let starts_lowercase = trimmed
        .chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| c.is_lowercase());
    if started_uppercase && starts_lowercase && trimmed.starts_with(char::is_alphabetic) {
        super::capitalize_first(&trimmed)
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_hesitation_fillers() {
        assert_eq!(
            light_cleanup("So um I was, uh, thinking about it", "en"),
            "So I was, thinking about it"
        );
        assert_eq!(light_cleanup("Ummm, let's go.", "en"), "Let's go.");
    }

    #[test]
    fn removes_you_know_only_as_a_filler() {
        assert_eq!(
            light_cleanup("It was, you know, fine.", "en"),
            "It was fine."
        );
        assert_eq!(
            light_cleanup(
                "You know, it's late. You know, we should go, you know.",
                "en"
            ),
            "It's late. We should go."
        );
        // A real use of the words stays.
        assert_eq!(
            light_cleanup("Do you know what time it is?", "en"),
            "Do you know what time it is?"
        );
        assert_eq!(light_cleanup("I mean, sure.", "en"), "Sure.");
        assert_eq!(light_cleanup("I mean it.", "en"), "I mean it.");
    }

    #[test]
    fn tidies_punctuation() {
        assert_eq!(
            light_cleanup("Hello , world . How are you ?", "en"),
            "Hello, world. How are you?"
        );
        assert_eq!(light_cleanup("Yes,, really,.", "en"), "Yes, really.");
        assert_eq!(
            light_cleanup("one,two and three", "en"),
            "one, two and three"
        );
        assert_eq!(
            light_cleanup("Price is 1,000 dollars", "en"),
            "Price is 1,000 dollars"
        );
        assert_eq!(
            light_cleanup("too    many   spaces", "en"),
            "too many spaces"
        );
    }

    #[test]
    fn keeps_line_breaks() {
        assert_eq!(
            light_cleanup("first line\nsecond line", "en"),
            "first line\nsecond line"
        );
    }

    #[test]
    fn non_english_keeps_english_fillers_and_french_spacing() {
        // "um" is a real word in Portuguese.
        assert_eq!(light_cleanup("um gato bonito", "pt"), "um gato bonito");
        assert_eq!(light_cleanup("Vraiment ?", "fr"), "Vraiment ?");
        assert_eq!(light_cleanup("Wirklich ?", "de"), "Wirklich?");
    }

    #[test]
    fn auto_language_keeps_english_fillers() {
        assert_eq!(light_cleanup("um gato bonito", "auto"), "um gato bonito");
        assert_eq!(light_cleanup("So um yes", "en-GB"), "So yes");
    }

    #[test]
    fn hyphenated_fillers_and_dotted_words_survive() {
        assert_eq!(light_cleanup("uh-huh, sure", "en"), "uh-huh, sure");
        assert_eq!(light_cleanup("huh-uh no", "en"), "huh-uh no");
        assert_eq!(
            light_cleanup("I use .NET daily.", "en"),
            "I use .NET daily."
        );
        assert_eq!(light_cleanup("Smile :) ok", "en"), "Smile :) ok");
        assert_eq!(light_cleanup("Done .", "en"), "Done.");
    }

    #[test]
    fn never_introduces_capitalisation() {
        assert_eq!(
            light_cleanup("um, lowercase stays", "en"),
            "lowercase stays"
        );
    }

    #[test]
    fn only_medium_and_high_use_an_llm_prompt() {
        assert!(llm_prompt(CleanupLevel::None).is_none());
        assert!(llm_prompt(CleanupLevel::Light).is_none());
        assert!(llm_prompt(CleanupLevel::Medium).is_some_and(|p| p.contains("${output}")));
        assert!(llm_prompt(CleanupLevel::High).is_some_and(|p| p.contains("${output}")));
        assert_eq!(CleanupLevel::default(), CleanupLevel::None);
    }
}
