//! Style: a tone per app category, fed into post-processing.
//!
//! The frontmost app (process name, bundle id and/or window title) is mapped
//! to a category by an ordered, user-editable rule list; the first rule whose
//! pattern appears in the app identifier as a whole word wins.

use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, Type)]
#[serde(rename_all = "snake_case")]
pub enum AppCategory {
    Personal,
    WorkChat,
    Email,
    Other,
}

impl AppCategory {
    /// Stable storage name (same as the serialized form).
    pub fn as_str(self) -> &'static str {
        match self {
            AppCategory::Personal => "personal",
            AppCategory::WorkChat => "work_chat",
            AppCategory::Email => "email",
            AppCategory::Other => "other",
        }
    }

    pub fn from_name(name: &str) -> Option<AppCategory> {
        match name {
            "personal" => Some(AppCategory::Personal),
            "work_chat" => Some(AppCategory::WorkChat),
            "email" => Some(AppCategory::Email),
            "other" => Some(AppCategory::Other),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type, Default)]
#[serde(rename_all = "snake_case")]
pub enum StyleTone {
    #[default]
    Neutral,
    Formal,
    Casual,
    VeryCasual,
}

// The tone used for each app category.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
pub struct StyleTones {
    pub personal: StyleTone,
    pub work_chat: StyleTone,
    pub email: StyleTone,
    pub other: StyleTone,
}

impl Default for StyleTones {
    fn default() -> Self {
        StyleTones {
            personal: StyleTone::Casual,
            work_chat: StyleTone::Casual,
            email: StyleTone::Formal,
            other: StyleTone::Neutral,
        }
    }
}

impl StyleTones {
    pub fn for_category(&self, category: AppCategory) -> StyleTone {
        match category {
            AppCategory::Personal => self.personal,
            AppCategory::WorkChat => self.work_chat,
            AppCategory::Email => self.email,
            AppCategory::Other => self.other,
        }
    }
}

// Maps apps whose identifier contains `pattern` (case-insensitive, whole
// words) to `category`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Type)]
pub struct AppCategoryRule {
    pub pattern: String,
    pub category: AppCategory,
}

fn rule(pattern: &str, category: AppCategory) -> AppCategoryRule {
    AppCategoryRule {
        pattern: pattern.to_string(),
        category,
    }
}

/// Editable defaults. Order matters: the first match wins, so specific
/// patterns come before generic ones.
pub fn default_app_category_rules() -> Vec<AppCategoryRule> {
    use AppCategory::*;
    vec![
        rule("slack", WorkChat),
        rule("teams", WorkChat),
        rule("ms-teams", WorkChat),
        rule("mattermost", WorkChat),
        rule("zulip", WorkChat),
        rule("google chat", WorkChat),
        rule("webex", WorkChat),
        rule("outlook", Email),
        rule("gmail", Email),
        rule("thunderbird", Email),
        rule("com.apple.mail", Email),
        rule("mail", Email),
        rule("superhuman", Email),
        rule("spark", Email),
        rule("proton mail", Email),
        rule("whatsapp", Personal),
        rule("telegram", Personal),
        rule("signal", Personal),
        rule("discord", Personal),
        rule("messenger", Personal),
        rule("imessage", Personal),
        rule("com.apple.mobilesms", Personal),
        rule("messages", Personal),
        rule("wechat", Personal),
    ]
}

/// Lowercased words of `text`, keeping `.` and `-` inside words so bundle ids
/// ("com.apple.mail") and process names ("ms-teams") stay matchable.
fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '.' || c == '-'))
        .map(|t| t.trim_matches(|c| c == '.' || c == '-').to_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

/// True when the token sequence of `pattern` occurs in `haystack`, or a
/// haystack token is a dotted/dashed compound with the pattern as one part
/// ("com.apple.mail" contains "mail"; "slack.exe" contains "slack").
fn pattern_matches(haystack: &[String], pattern: &str) -> bool {
    let needle = tokens(pattern);
    if needle.is_empty() {
        return false;
    }
    if haystack
        .windows(needle.len())
        .any(|w| w == needle.as_slice())
    {
        return true;
    }
    needle.len() == 1
        && haystack
            .iter()
            .any(|t| t.split(['.', '-']).any(|part| part == needle[0]))
}

/// The text an app is categorised by: the executable's file name (not its
/// full path, whose folders could match unrelated rules) plus the window
/// title, which is what identifies web apps such as Gmail in a browser.
pub fn app_identifier(process: &str, title: Option<&str>) -> String {
    let name = process.rsplit(['/', '\\']).next().unwrap_or(process);
    match title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(title) => format!("{} {}", name, title),
        None => name.to_string(),
    }
}

/// Map an app identifier (see [`app_identifier`]) to a category. Unknown or
/// empty identifiers are `Other`.
pub fn categorize_app(app: &str, rules: &[AppCategoryRule]) -> AppCategory {
    let haystack = tokens(app);
    if haystack.is_empty() {
        return AppCategory::Other;
    }
    rules
        .iter()
        .find(|r| pattern_matches(&haystack, &r.pattern))
        .map(|r| r.category)
        .unwrap_or(AppCategory::Other)
}

/// The post-processing instruction for a tone, if it asks for a change.
pub fn tone_instruction(tone: StyleTone) -> Option<&'static str> {
    match tone {
        StyleTone::Neutral => None,
        StyleTone::Formal => Some(
            "Tone: formal and professional. Use complete sentences, proper capitalization and punctuation, and no slang. Adjust only tone and punctuation, never the meaning.",
        ),
        StyleTone::Casual => Some(
            "Tone: casual and conversational. Keep it natural and friendly; light punctuation is fine. Adjust only tone and punctuation, never the meaning.",
        ),
        StyleTone::VeryCasual => Some(
            "Tone: very casual, like a quick text message. Lowercase is fine, keep punctuation minimal and drop the final period. Adjust only tone and punctuation, never the meaning.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn categorize(app: &str) -> AppCategory {
        categorize_app(app, &default_app_category_rules())
    }

    #[test]
    fn maps_process_names_and_paths() {
        assert_eq!(categorize("slack.exe"), AppCategory::WorkChat);
        assert_eq!(categorize("ms-teams.exe"), AppCategory::WorkChat);
        assert_eq!(categorize("thunderbird"), AppCategory::Email);
        assert_eq!(categorize("WhatsApp"), AppCategory::Personal);
        assert_eq!(categorize("Discord"), AppCategory::Personal);
    }

    #[test]
    fn maps_bundle_ids_and_app_names() {
        assert_eq!(categorize("com.apple.mail"), AppCategory::Email);
        assert_eq!(categorize("Mail"), AppCategory::Email);
        assert_eq!(
            categorize("com.tinyspeck.slackmacgap Slack"),
            AppCategory::WorkChat
        );
        assert_eq!(
            categorize("com.apple.MobileSMS Messages"),
            AppCategory::Personal
        );
    }

    #[test]
    fn maps_browser_window_titles() {
        assert_eq!(
            categorize("chrome.exe Inbox (3) - me@example.com - Gmail - Google Chrome"),
            AppCategory::Email
        );
        assert_eq!(
            categorize("firefox Wikipedia - Mozilla Firefox"),
            AppCategory::Other
        );
    }

    #[test]
    fn identifier_uses_the_file_name_and_title() {
        assert_eq!(
            app_identifier(r"C:\Program Files\Slack Tech\slack.exe", None),
            "slack.exe"
        );
        assert_eq!(
            app_identifier("/usr/bin/firefox", Some(" a/b - Gmail ")),
            "firefox a/b - Gmail"
        );
        assert_eq!(app_identifier("Mail", Some("  ")), "Mail");
        // Folder names in the path never leak into the match.
        let id = app_identifier(r"C:\Mail Tools\chrome.exe", Some("News"));
        assert_eq!(categorize(&id), AppCategory::Other);
        assert_eq!(
            categorize(&app_identifier("/usr/bin/thunderbird", None)),
            AppCategory::Email
        );
    }

    #[test]
    fn matches_whole_words_only() {
        // "email" and "gmail" are not the "mail" rule; "steams" is not "teams".
        let rules = vec![
            rule("mail", AppCategory::Email),
            rule("teams", AppCategory::WorkChat),
        ];
        assert_eq!(categorize_app("email-client-x", &rules), AppCategory::Other);
        assert_eq!(categorize_app("steams", &rules), AppCategory::Other);
        assert_eq!(categorize_app("Teams", &rules), AppCategory::WorkChat);
    }

    #[test]
    fn first_rule_wins_and_rules_are_editable() {
        let rules = vec![
            rule("slack", AppCategory::Personal),
            rule("slack", AppCategory::WorkChat),
        ];
        assert_eq!(categorize_app("Slack", &rules), AppCategory::Personal);
        assert_eq!(categorize_app("Slack", &[]), AppCategory::Other);
        assert_eq!(
            categorize_app("", &default_app_category_rules()),
            AppCategory::Other
        );
        assert_eq!(
            categorize_app("Slack", &[rule("  ", AppCategory::Email)]),
            AppCategory::Other
        );
    }

    #[test]
    fn category_names_round_trip() {
        for category in [
            AppCategory::Personal,
            AppCategory::WorkChat,
            AppCategory::Email,
            AppCategory::Other,
        ] {
            assert_eq!(AppCategory::from_name(category.as_str()), Some(category));
        }
        assert_eq!(AppCategory::from_name("nope"), None);
    }

    #[test]
    fn tones_resolve_per_category() {
        let tones = StyleTones::default();
        assert_eq!(tones.for_category(AppCategory::Email), StyleTone::Formal);
        assert_eq!(tones.for_category(AppCategory::Other), StyleTone::Neutral);
        assert!(tone_instruction(StyleTone::Neutral).is_none());
        assert!(tone_instruction(StyleTone::VeryCasual).is_some());
    }
}
