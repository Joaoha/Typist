//! Usage statistics computed locally from dictation history.
//!
//! Everything here is pure so it can be unit-tested: the caller supplies the
//! per-dictation statistics (kept in their own table so history retention
//! does not erase them), the current time and the user's UTC offset
//! (calendar days and hours are local to the user).

use chrono::{DateTime, Duration, FixedOffset, NaiveDate, Timelike};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How many days of daily activity are returned for the heatmap.
pub const HEATMAP_DAYS: i64 = 371;
/// How many apps are listed in "top apps".
pub const TOP_APPS: usize = 5;
/// Above this many word pairs the cleanup diff falls back to a cheaper count.
const MAX_LCS_CELLS: usize = 4_000_000;

/// One dictation, as far as statistics are concerned. Holds counts only,
/// never the transcript.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatsEntry {
    /// Unix seconds.
    pub timestamp: i64,
    /// Words the recognizer produced; 0 for a failed transcription.
    pub raw_words: u64,
    /// Words in the text that was pasted (cleaned when available).
    pub final_words: u64,
    /// Raw words removed or changed by post-processing.
    pub cleaned_words: u64,
    /// Recording length; `None` or `<= 0` when unknown.
    pub duration_ms: Option<i64>,
    pub app_name: Option<String>,
    /// User-taught phrase corrections applied to this dictation.
    pub correction_hits: u64,
}

/// Word counts for one dictation's raw and (optionally) cleaned text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextStats {
    pub raw_words: u64,
    pub final_words: u64,
    pub cleaned_words: u64,
}

impl TextStats {
    pub fn from_texts(raw: &str, processed: Option<&str>) -> Self {
        let raw_words = count_words(raw);
        match processed.filter(|p| !p.trim().is_empty()) {
            Some(p) => TextStats {
                raw_words,
                final_words: count_words(p),
                cleaned_words: words_cleaned_up(raw, p),
            },
            None => TextStats {
                raw_words,
                final_words: raw_words,
                cleaned_words: 0,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct AppUsage {
    pub name: String,
    pub dictations: u32,
    pub words: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct DayActivity {
    /// Local calendar day, `YYYY-MM-DD`.
    pub date: String,
    pub dictations: u32,
    pub words: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct InsightsSummary {
    /// Words in the text that was pasted (cleaned when available).
    pub total_words: u64,
    pub total_dictations: u64,
    /// Sum of known recording lengths.
    pub total_duration_seconds: u64,
    /// Spoken (raw) words per minute over recordings with a known length.
    pub average_wpm: f64,
    /// Raw words removed or changed by post-processing.
    pub words_cleaned_up: u64,
    /// User-taught phrase corrections applied across all dictations.
    pub replacements: u64,
    pub current_streak_days: u32,
    pub longest_streak_days: u32,
    pub active_days: u32,
    pub top_apps: Vec<AppUsage>,
    /// Days with activity in the last [`HEATMAP_DAYS`], oldest first.
    pub daily_activity: Vec<DayActivity>,
    /// Dictations per local hour of day, index 0 = midnight.
    pub hourly_activity: Vec<u32>,
    /// The user's local date "now", `YYYY-MM-DD`, to anchor the heatmap.
    pub today: String,
}

/// Lowercased word tokens with surrounding punctuation stripped. Tokens with
/// no letters or digits (e.g. a lone dash) are dropped.
pub fn tokenize(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect()
}

pub fn count_words(text: &str) -> u64 {
    tokenize(text).len() as u64
}

/// Raw words that did not survive post-processing unchanged: the raw word
/// count minus the longest common subsequence of words.
pub fn words_cleaned_up(raw: &str, processed: &str) -> u64 {
    let a = tokenize(raw);
    let b = tokenize(processed);
    if a.is_empty() {
        return 0;
    }
    let common = if a.len().saturating_mul(b.len()) <= MAX_LCS_CELLS {
        lcs_len(&a, &b)
    } else {
        multiset_overlap(&a, &b)
    };
    (a.len() - common) as u64
}

fn lcs_len(a: &[String], b: &[String]) -> usize {
    let mut prev = vec![0usize; b.len() + 1];
    let mut cur = vec![0usize; b.len() + 1];
    for x in a {
        for (j, y) in b.iter().enumerate() {
            cur[j + 1] = if x == y {
                prev[j] + 1
            } else {
                prev[j + 1].max(cur[j])
            };
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Order-insensitive overlap, an upper bound on the LCS for huge inputs.
fn multiset_overlap(a: &[String], b: &[String]) -> usize {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for w in b {
        *counts.entry(w.as_str()).or_insert(0) += 1;
    }
    let mut overlap = 0;
    for w in a {
        if let Some(n) = counts.get_mut(w.as_str()) {
            if *n > 0 {
                *n -= 1;
                overlap += 1;
            }
        }
    }
    overlap
}

/// Words per minute, or 0 when no time was recorded.
pub fn words_per_minute(words: u64, duration_ms: u64) -> f64 {
    if duration_ms == 0 {
        return 0.0;
    }
    words as f64 * 60_000.0 / duration_ms as f64
}

/// (current, longest) run of consecutive active days. The current streak
/// still counts if the user has not dictated yet today but did yesterday.
pub fn streaks(days: &BTreeSet<NaiveDate>, today: NaiveDate) -> (u32, u32) {
    let mut longest = 0u32;
    let mut run = 0u32;
    let mut previous: Option<NaiveDate> = None;
    for &day in days {
        run = match previous {
            Some(p) if day - p == Duration::days(1) => run + 1,
            _ => 1,
        };
        longest = longest.max(run);
        previous = Some(day);
    }

    let yesterday = today - Duration::days(1);
    let mut cursor = if days.contains(&today) {
        today
    } else if days.contains(&yesterday) {
        yesterday
    } else {
        return (0, longest);
    };
    let mut current = 0u32;
    while days.contains(&cursor) {
        current += 1;
        cursor -= Duration::days(1);
    }
    (current, longest)
}

fn local_time(timestamp: i64, offset: FixedOffset) -> Option<DateTime<FixedOffset>> {
    DateTime::from_timestamp(timestamp, 0).map(|utc| utc.with_timezone(&offset))
}

/// Offset for a UTC offset in minutes, falling back to UTC when out of range.
pub fn offset_from_minutes(minutes: i32) -> FixedOffset {
    minutes
        .checked_mul(60)
        .and_then(FixedOffset::east_opt)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("zero offset is valid"))
}

pub fn compute_insights(entries: &[StatsEntry], now: i64, offset: FixedOffset) -> InsightsSummary {
    let today = local_time(now, offset)
        .map(|t| t.date_naive())
        .unwrap_or_default();
    let heatmap_start = today - Duration::days(HEATMAP_DAYS - 1);

    let mut total_words = 0u64;
    let mut total_dictations = 0u64;
    let mut timed_words = 0u64;
    let mut timed_ms = 0u64;
    let mut words_cleaned = 0u64;
    let mut replacements = 0u64;
    let mut active: BTreeSet<NaiveDate> = BTreeSet::new();
    let mut daily: BTreeMap<NaiveDate, (u32, u64)> = BTreeMap::new();
    let mut hourly = vec![0u32; 24];
    let mut apps: HashMap<String, (u32, u64)> = HashMap::new();

    for entry in entries {
        // Failed transcriptions produced no words; they are not dictations.
        if entry.raw_words == 0 {
            continue;
        }
        let words = entry.final_words;
        total_words += words;
        total_dictations += 1;
        words_cleaned += entry.cleaned_words;
        replacements += entry.correction_hits;

        if let Some(ms) = entry.duration_ms.filter(|ms| *ms > 0) {
            timed_words += entry.raw_words;
            timed_ms += ms as u64;
        }

        if let Some(name) = entry.app_name.as_deref().map(str::trim) {
            if !name.is_empty() {
                let slot = apps.entry(name.to_string()).or_insert((0, 0));
                slot.0 += 1;
                slot.1 += words;
            }
        }

        if let Some(local) = local_time(entry.timestamp, offset) {
            let day = local.date_naive();
            active.insert(day);
            if day >= heatmap_start && day <= today {
                let slot = daily.entry(day).or_insert((0, 0));
                slot.0 += 1;
                slot.1 += words;
            }
            hourly[local.hour() as usize] += 1;
        }
    }

    let (current_streak_days, longest_streak_days) = streaks(&active, today);

    let mut top_apps: Vec<AppUsage> = apps
        .into_iter()
        .map(|(name, (dictations, words))| AppUsage {
            name,
            dictations,
            words,
        })
        .collect();
    top_apps.sort_by(|a, b| {
        b.dictations
            .cmp(&a.dictations)
            .then(b.words.cmp(&a.words))
            .then(a.name.cmp(&b.name))
    });
    top_apps.truncate(TOP_APPS);

    InsightsSummary {
        total_words,
        total_dictations,
        total_duration_seconds: timed_ms / 1000,
        average_wpm: words_per_minute(timed_words, timed_ms),
        words_cleaned_up: words_cleaned,
        replacements,
        current_streak_days,
        longest_streak_days,
        active_days: active.len() as u32,
        top_apps,
        daily_activity: daily
            .into_iter()
            .map(|(date, (dictations, words))| DayActivity {
                date: date.format("%Y-%m-%d").to_string(),
                dictations,
                words,
            })
            .collect(),
        hourly_activity: hourly,
        today: today.format("%Y-%m-%d").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    /// 2027-01-15 12:00:00 UTC.
    const NOW: i64 = 1_800_014_400;

    fn utc() -> FixedOffset {
        offset_from_minutes(0)
    }

    fn date(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").expect("valid date")
    }

    /// A stats row as the history manager would record it for this text.
    fn dictation(
        timestamp: i64,
        raw: &str,
        processed: Option<&str>,
        duration_ms: Option<i64>,
        app_name: Option<&str>,
    ) -> StatsEntry {
        let text = TextStats::from_texts(raw, processed);
        StatsEntry {
            timestamp,
            raw_words: text.raw_words,
            final_words: text.final_words,
            cleaned_words: text.cleaned_words,
            duration_ms,
            app_name: app_name.map(str::to_string),
            correction_hits: 0,
        }
    }

    fn entry(timestamp: i64, raw: &str) -> StatsEntry {
        dictation(timestamp, raw, None, None, None)
    }

    #[test]
    fn now_constant_is_midday_utc() {
        let t = local_time(NOW, utc()).expect("valid time");
        assert_eq!(t.hour(), 12);
    }

    #[test]
    fn tokenize_strips_punctuation_and_case() {
        assert_eq!(
            tokenize("Hello, world!  It's -- fine."),
            vec!["hello", "world", "it's", "fine"]
        );
        assert_eq!(count_words(""), 0);
        assert_eq!(count_words("   \n "), 0);
    }

    #[test]
    fn wpm_handles_zero_duration() {
        assert_eq!(words_per_minute(100, 0), 0.0);
        assert!((words_per_minute(150, 60_000) - 150.0).abs() < 1e-9);
        assert!((words_per_minute(80, 30_000) - 160.0).abs() < 1e-9);
    }

    #[test]
    fn cleanup_counts_removed_and_changed_words() {
        // "um" and "like" removed, nothing else changed.
        assert_eq!(
            words_cleaned_up("um so I like went home", "So I went home."),
            2
        );
        // Identical text (punctuation and case aside) changes nothing.
        assert_eq!(words_cleaned_up("hello world", "Hello, world."), 0);
        // A substituted word counts once.
        assert_eq!(
            words_cleaned_up("their going home", "they're going home"),
            1
        );
        assert_eq!(words_cleaned_up("", "anything"), 0);
    }

    #[test]
    fn lcs_and_multiset_agree_on_simple_input() {
        let a = tokenize("a b c d");
        let b = tokenize("a c d e");
        assert_eq!(lcs_len(&a, &b), 3);
        assert_eq!(multiset_overlap(&a, &b), 3);
    }

    #[test]
    fn streaks_count_consecutive_days() {
        let days: BTreeSet<NaiveDate> = [
            "2027-01-01",
            "2027-01-02",
            "2027-01-03",
            "2027-01-05",
            "2027-01-14",
            "2027-01-15",
        ]
        .iter()
        .map(|d| date(d))
        .collect();
        assert_eq!(streaks(&days, date("2027-01-15")), (2, 3));
        // Not yet active today: yesterday's run still counts.
        assert_eq!(streaks(&days, date("2027-01-16")), (2, 3));
        // A missed day breaks the current streak.
        assert_eq!(streaks(&days, date("2027-01-17")), (0, 3));
        assert_eq!(streaks(&BTreeSet::new(), date("2027-01-17")), (0, 0));
    }

    #[test]
    fn text_stats_count_raw_final_and_cleaned_words() {
        let cleaned = TextStats::from_texts("um hello there world", Some("Hello there, world."));
        assert_eq!(
            cleaned,
            TextStats {
                raw_words: 4,
                final_words: 3,
                cleaned_words: 1,
            }
        );
        let plain = TextStats::from_texts("one two", Some("  "));
        assert_eq!(plain.final_words, 2);
        assert_eq!(plain.cleaned_words, 0);
    }

    #[test]
    fn insights_totals_wpm_and_cleanup() {
        let mut first = dictation(
            NOW - 60,
            "um hello there world",
            Some("Hello there, world."),
            Some(2_000),
            Some("Slack"),
        );
        first.correction_hits = 2;
        let entries = vec![
            first,
            dictation(
                NOW - DAY,
                "one two three four five six",
                None,
                Some(4_000),
                Some("Code"),
            ),
            // Unknown duration: counted in words but not in WPM.
            dictation(NOW - 2 * DAY, "seven eight", None, Some(0), Some("Slack")),
            // Failed transcription: ignored entirely.
            entry(NOW - 3 * DAY, "   "),
        ];
        let s = compute_insights(&entries, NOW, utc());
        assert_eq!(s.total_dictations, 3);
        // 3 pasted (cleaned) + 6 + 2.
        assert_eq!(s.total_words, 11);
        // Raw words 4 + 6 over 6 seconds = 100 wpm.
        assert!((s.average_wpm - 100.0).abs() < 1e-9);
        assert_eq!(s.total_duration_seconds, 6);
        assert_eq!(s.words_cleaned_up, 1);
        assert_eq!(s.replacements, 2);
        assert_eq!(s.current_streak_days, 3);
        assert_eq!(s.longest_streak_days, 3);
        assert_eq!(s.active_days, 3);
        assert_eq!(s.today, "2027-01-15");
        assert_eq!(
            s.top_apps,
            vec![
                AppUsage {
                    name: "Slack".to_string(),
                    dictations: 2,
                    words: 5,
                },
                AppUsage {
                    name: "Code".to_string(),
                    dictations: 1,
                    words: 6,
                },
            ]
        );
    }

    #[test]
    fn insights_daily_and_hourly_use_local_time() {
        // 23:30 UTC on the 14th is 01:30 on the 15th at UTC+2.
        let ts = NOW - DAY + 11 * 3600 + 1800;
        let entries = vec![entry(ts, "late night words")];

        let utc_summary = compute_insights(&entries, NOW, utc());
        assert_eq!(utc_summary.daily_activity[0].date, "2027-01-14");
        assert_eq!(utc_summary.hourly_activity[23], 1);

        let plus_two = compute_insights(&entries, NOW, offset_from_minutes(120));
        assert_eq!(plus_two.daily_activity[0].date, "2027-01-15");
        assert_eq!(plus_two.daily_activity[0].words, 3);
        assert_eq!(plus_two.hourly_activity[1], 1);
        assert_eq!(plus_two.hourly_activity.len(), 24);
    }

    #[test]
    fn heatmap_excludes_days_outside_the_window() {
        let entries = vec![
            entry(NOW - 400 * DAY, "too old"),
            entry(NOW - 10 * DAY, "recent"),
        ];
        let s = compute_insights(&entries, NOW, utc());
        assert_eq!(s.daily_activity.len(), 1);
        assert_eq!(s.active_days, 2);
    }

    #[test]
    fn out_of_range_offset_falls_back_to_utc() {
        assert_eq!(offset_from_minutes(100_000), utc());
        assert_eq!(offset_from_minutes(i32::MAX), utc());
        assert_eq!(offset_from_minutes(-300).local_minus_utc(), -18_000);
    }
}
