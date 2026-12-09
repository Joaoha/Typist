//! Naming speakers from Microsoft Teams live captions: the pure part.
//!
//! Teams shows who is talking in its live captions pane. The Windows reader
//! ([`super::teams_captions`]) reads that pane about once a second and hands
//! the rows to a [`CaptionTracker`], which turns successive snapshots into
//! entries with the meeting time they were first seen and last changed.
//! [`decide_speaker`] then matches each "others"-channel segment to the
//! entries around it, by shared words first and by time otherwise, and
//! names it only when one caption speaker clearly said most of it.
//!
//! Caption text is only compared with the transcript here. It is never
//! stored, and neither it nor the names are logged.
//!
//! Everything here is free of OS calls so it is tested on every platform.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use super::speakers;
use super::types::{
    MeetingAttendee, SpeakerSource, SPEAKER_KEY_CAPTION_PREFIX, SPEAKER_KEY_VOICE_PREFIX,
    SPEAKER_OTHERS,
};
use anyhow::Result;
use rusqlite::{params, Connection};
use std::collections::HashMap;

/// How far behind the speech a caption can appear.
pub const CAPTION_LAG_MS: u64 = 3_000;
/// How long after a segment ends before it is matched, so the captions of
/// its last words have arrived.
pub const SETTLE_MS: u64 = 4_000;
/// How long an unmatched segment keeps being retried.
pub const RETRY_WINDOW_MS: u64 = 60_000;
/// How long a caption entry is kept after it last changed.
pub const KEEP_ENTRIES_MS: u64 = 180_000;
/// Words shorter than this carry no weight in text matching ("a", "is").
const MIN_WORD_CHARS: usize = 3;

/// One caption line as read from the pane, in screen order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptionRow {
    pub speaker: String,
    pub text: String,
}

impl CaptionRow {
    pub fn new(speaker: &str, text: &str) -> Self {
        Self {
            speaker: speaker.to_string(),
            text: text.to_string(),
        }
    }
}

/// A caption line followed over time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptionEntry {
    pub speaker: String,
    pub text: String,
    /// Meeting time (ms) the line first appeared.
    pub first_seen_ms: u64,
    /// Meeting time (ms) its text last changed (Teams revises the newest
    /// lines while the speaker talks).
    pub last_changed_ms: u64,
}

impl CaptionEntry {
    /// When the words were probably spoken: from a caption lag before the
    /// line appeared until it stopped changing.
    fn spoken_window(&self) -> (u64, u64) {
        (
            self.first_seen_ms.saturating_sub(CAPTION_LAG_MS),
            self.last_changed_ms.max(self.first_seen_ms),
        )
    }
}

/// Lowercase words of a text, punctuation dropped.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|w| w.trim_matches('\'').to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Whether `new` is `old` as Teams revised it: one extends the other, or
/// most of the shorter one's words are in the longer.
fn is_revision(old: &str, new: &str) -> bool {
    let (a, b) = (words(old), words(new));
    if a.is_empty() || b.is_empty() {
        return a.is_empty() && b.is_empty();
    }
    let (short, long) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    if long.starts_with(short) {
        return true;
    }
    let shared = short.iter().filter(|w| long.contains(w)).count();
    shared * 2 >= short.len() && shared > 0
}

/// Turns successive snapshots of the captions pane into [`CaptionEntry`]s.
///
/// The pane shows the latest lines in order: new lines arrive at the
/// bottom, old ones scroll off the top, the newest lines are rewritten while
/// the speaker talks, and occasionally a line is inserted above shown ones.
/// Rows are not trusted to keep an identity, so each snapshot is matched
/// against the recent entries by speaker and text.
#[derive(Default)]
pub struct CaptionTracker {
    entries: Vec<CaptionEntry>,
}

impl CaptionTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[CaptionEntry] {
        &self.entries
    }

    /// Take one snapshot of the pane at meeting time `now_ms`.
    pub fn observe(&mut self, rows: &[CaptionRow], now_ms: u64) {
        // Only the entries the pane could still show are candidates (plus a
        // little slack for lines that were merged or dropped).
        let mut cursor = self.entries.len().saturating_sub(rows.len() + 2);
        for row in rows {
            let speaker = row.speaker.trim();
            let text = row.text.trim();
            if speaker.is_empty() || text.is_empty() {
                continue;
            }
            let same = |e: &CaptionEntry| e.speaker == speaker;
            if let Some(j) = (cursor..self.entries.len())
                .find(|&j| same(&self.entries[j]) && self.entries[j].text == text)
            {
                cursor = j + 1;
                continue;
            }
            if let Some(j) = (cursor..self.entries.len())
                .find(|&j| same(&self.entries[j]) && is_revision(&self.entries[j].text, text))
            {
                let entry = &mut self.entries[j];
                entry.text = text.to_string();
                entry.last_changed_ms = now_ms;
                cursor = j + 1;
                continue;
            }
            self.entries.insert(
                cursor,
                CaptionEntry {
                    speaker: speaker.to_string(),
                    text: text.to_string(),
                    first_seen_ms: now_ms,
                    last_changed_ms: now_ms,
                },
            );
            cursor += 1;
        }
    }

    /// Forget entries that stopped changing before `before_ms`.
    pub fn prune(&mut self, before_ms: u64) {
        self.entries.retain(|e| e.last_changed_ms >= before_ms);
    }
}

/// Whether two words are the same allowing for a recognition slip: equal,
/// or (for longer words) one edit apart.
fn word_matches(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().min(b.len()) < 5 || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    within_one_edit(&a, &b)
}

fn within_one_edit(a: &[char], b: &[char]) -> bool {
    let (mut i, mut j, mut edits) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        edits += 1;
        if edits > 1 {
            return false;
        }
        match a.len().cmp(&b.len()) {
            std::cmp::Ordering::Greater => i += 1,
            std::cmp::Ordering::Less => j += 1,
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
        }
    }
    edits + (a.len() - i) + (b.len() - j) <= 1
}

/// How many of the segment's (meaningful) words appear in `caption`.
fn shared_words(segment_words: &[String], caption: &str) -> usize {
    let caption = words(caption);
    segment_words
        .iter()
        .filter(|w| w.chars().count() >= MIN_WORD_CHARS)
        .filter(|w| caption.iter().any(|c| word_matches(w, c)))
        .count()
}

/// The segment being named: its time window and transcript text.
#[derive(Clone, Copy, Debug)]
pub struct SegmentWindow<'a> {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: &'a str,
}

/// The caption speaker who said most of `segment`, or `None` when nobody
/// clearly did (no captions around it, or a tie).
///
/// Entries whose speaker is in `exclude` (the user's own name: Teams
/// captions the user too, but their voice is on the microphone channel) are
/// ignored. Shared words decide when there are any; otherwise the time the
/// caption overlaps the segment does. The winner needs more than half of
/// the total, so a tie leaves the segment as it is.
pub fn decide_speaker(
    segment: SegmentWindow<'_>,
    entries: &[CaptionEntry],
    exclude: &[String],
) -> Option<String> {
    let lo = segment.start_ms.saturating_sub(CAPTION_LAG_MS);
    let hi = segment.end_ms.saturating_add(CAPTION_LAG_MS);
    let segment_words = words(segment.text);
    let mut by_text: HashMap<&str, u64> = HashMap::new();
    let mut by_time: HashMap<&str, u64> = HashMap::new();
    for entry in entries {
        if exclude.iter().any(|x| same_person(x, &entry.speaker)) {
            continue;
        }
        let (start, end) = entry.spoken_window();
        if end < lo || start > hi {
            continue;
        }
        let shared = shared_words(&segment_words, &entry.text) as u64;
        if shared > 0 {
            *by_text.entry(entry.speaker.as_str()).or_default() += shared;
        }
        let overlap = end
            .min(segment.end_ms)
            .saturating_sub(start.max(segment.start_ms));
        if overlap > 0 {
            *by_time.entry(entry.speaker.as_str()).or_default() += overlap;
        }
    }
    let scores = if by_text.is_empty() { by_time } else { by_text };
    majority(&scores).map(str::to_string)
}

/// The key holding more than half of the total score.
fn majority<'a>(scores: &HashMap<&'a str, u64>) -> Option<&'a str> {
    let total: u64 = scores.values().sum();
    if total == 0 {
        return None;
    }
    scores
        .iter()
        .find(|(_, score)| **score * 2 > total)
        .map(|(speaker, _)| *speaker)
}

/// A caption speaker's name as it should read: whitespace collapsed and a
/// trailing Teams tag such as "(Guest)" or "(External)" dropped.
pub fn display_name(caption_speaker: &str) -> String {
    let mut name = caption_speaker
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    while name.ends_with(')') {
        match name.rfind('(') {
            Some(open) if open > 0 => name = name[..open].trim_end().to_string(),
            _ => break,
        }
    }
    name
}

/// Name tokens for comparing people: lowercase words of the display name,
/// with "Last, First" turned round, sorted.
fn person_tokens(name: &str) -> Vec<String> {
    let name = display_name(name);
    let ordered = if let Some((last, first)) = name.split_once(',') {
        format!("{first} {last}")
    } else {
        name.clone()
    };
    let mut tokens = words(&ordered);
    tokens.sort();
    tokens
}

/// Whether two names are the same person ("Shah, Priya" and "Priya Shah
/// (External)" are).
pub fn same_person(a: &str, b: &str) -> bool {
    let (a, b) = (person_tokens(a), person_tokens(b));
    !a.is_empty() && a == b
}

/// The one attendee whose name matches a caption speaker.
pub fn matching_attendee<'a>(
    caption_speaker: &str,
    attendees: &'a [MeetingAttendee],
) -> Option<&'a MeetingAttendee> {
    let mut matches = attendees
        .iter()
        .filter(|a| !a.is_self && same_person(&a.name, caption_speaker));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

// ---- The captions pane in the UI Automation tree -------------------------

/// A plain copy of one UI Automation element, so the pane can be found and
/// read without OS calls. `handle` lets the reader map a node back to its
/// element.
#[derive(Clone, Debug, Default)]
pub struct UiNode {
    pub name: String,
    pub class_name: String,
    pub automation_id: String,
    pub is_text: bool,
    pub handle: usize,
    pub children: Vec<UiNode>,
}

/// Class of one caption line in new Teams (a Fluent UI compact chat message
/// body; the class string also holds generated classes).
const CAPTION_ROW_CLASS: &str = "fui-ChatMessageCompact__body";

/// What one look at a window (or at the pane itself) found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaneRead {
    /// A captions pane is open (rows, or its own controls, were seen).
    pub pane_found: bool,
    /// Caption lines, in screen order.
    pub rows: Vec<CaptionRow>,
    /// The handle of the element holding every caption line, to read again
    /// next time without searching the whole window.
    pub container: Option<usize>,
}

fn is_caption_row(node: &UiNode) -> bool {
    node.class_name
        .split_whitespace()
        .any(|class| class == CAPTION_ROW_CLASS)
}

/// The pane's own controls: AutomationIds (HTML ids, language-neutral) such
/// as `captions-panel-dismiss-button` or `closed-captions-…`, or the pane's
/// English name.
fn is_pane_marker(node: &UiNode) -> bool {
    let id = node.automation_id.to_ascii_lowercase();
    id.starts_with("captions-")
        || id.starts_with("closed-caption")
        || node.name.trim().eq_ignore_ascii_case("live captions")
}

/// Text leaves under `node` (Text elements with no Text below them; a Text
/// element's name already holds its children's text), in order.
fn text_leaves<'a>(node: &'a UiNode, out: &mut Vec<&'a str>) {
    if node.is_text && !node.children.iter().any(subtree_has_text) {
        let name = node.name.trim();
        if !name.is_empty() {
            out.push(name);
        }
        return;
    }
    for child in &node.children {
        text_leaves(child, out);
    }
}

fn subtree_has_text(node: &UiNode) -> bool {
    node.is_text || node.children.iter().any(subtree_has_text)
}

/// One caption line: the first text leaf is the speaker, the rest the words.
/// A line whose words have not arrived yet is skipped.
fn read_row(node: &UiNode) -> Option<CaptionRow> {
    let mut leaves = Vec::new();
    text_leaves(node, &mut leaves);
    let (speaker, text) = leaves.split_first()?;
    let text = text.join(" ");
    (!text.trim().is_empty()).then(|| CaptionRow::new(speaker, &text))
}

struct Walk<'a> {
    rows: Vec<CaptionRow>,
    /// Ancestor path (root first) of each row.
    paths: Vec<Vec<&'a UiNode>>,
    marker: bool,
}

fn walk<'a>(node: &'a UiNode, path: &mut Vec<&'a UiNode>, out: &mut Walk<'a>, depth: usize) {
    if depth > 256 {
        return;
    }
    if is_pane_marker(node) {
        out.marker = true;
    }
    if is_caption_row(node) {
        if let Some(row) = read_row(node) {
            out.rows.push(row);
            out.paths.push(path.clone());
        }
        return;
    }
    path.push(node);
    for child in &node.children {
        walk(child, path, out, depth + 1);
    }
    path.pop();
}

/// Find and read the captions pane under `root`.
pub fn read_pane(root: &UiNode) -> PaneRead {
    let mut out = Walk {
        rows: Vec::new(),
        paths: Vec::new(),
        marker: false,
    };
    walk(root, &mut Vec::new(), &mut out, 0);
    let container = container_of(&out.paths);
    PaneRead {
        pane_found: out.marker || !out.rows.is_empty(),
        rows: out.rows,
        container,
    }
}

/// The deepest element above every row. With a single row, two levels up
/// (its list item and the list), so lines added later are inside it.
fn container_of(paths: &[Vec<&UiNode>]) -> Option<usize> {
    let first = paths.first()?;
    let mut common = first.len();
    for path in &paths[1..] {
        common = common.min(
            first
                .iter()
                .zip(path.iter())
                .take_while(|(a, b)| std::ptr::eq(**a, **b))
                .count(),
        );
    }
    if paths.len() == 1 {
        common = common.saturating_sub(1);
    }
    let index = common.checked_sub(1)?;
    first.get(index).map(|node| node.handle)
}

// ---- Telling the user to turn captions on --------------------------------

/// Polls in a row without a captions pane before the hint shows, and with
/// one before it goes, so a slow read does not make it flicker.
const HINT_AFTER_MISSES: u32 = 3;
const HINT_CLEAR_AFTER_HITS: u32 = 1;

/// Whether to tell the user to turn on live captions in Teams.
#[derive(Debug, Default)]
pub struct CaptionHint {
    misses: u32,
    hits: u32,
    showing: bool,
}

impl CaptionHint {
    /// One poll's result. `None` when no Teams call is going on. Returns
    /// whether the hint should show.
    pub fn update(&mut self, pane_found: Option<bool>) -> bool {
        match pane_found {
            None => {
                *self = Self::default();
            }
            Some(true) => {
                self.misses = 0;
                self.hits += 1;
                if self.hits >= HINT_CLEAR_AFTER_HITS {
                    self.showing = false;
                }
            }
            Some(false) => {
                self.hits = 0;
                self.misses += 1;
                if self.misses >= HINT_AFTER_MISSES {
                    self.showing = true;
                }
            }
        }
        self.showing
    }
}

// ---- Applying names to the transcript -------------------------------------

/// An "others"-channel segment still waiting for a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingSegment {
    pub id: i64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// System-audio segments of a meeting that end at or after `since_ms` and
/// still belong to the shared "others" speaker or to a voice-clustering
/// speaker (captions name people more reliably than voice). Segments a
/// caption already named, and the microphone channel, are never returned.
pub fn pending_segments(
    conn: &Connection,
    meeting_id: i64,
    since_ms: u64,
) -> Result<Vec<PendingSegment>> {
    let mut stmt = conn.prepare(
        "SELECT seg.id, seg.start_ms, seg.end_ms, seg.text
         FROM meeting_segments seg
         JOIN meeting_speakers sp ON sp.id = seg.speaker_id
         WHERE seg.meeting_id = ?1 AND seg.speaker = ?2 AND seg.end_ms >= ?3
           AND (sp.key = ?2 OR sp.key LIKE ?4)
         ORDER BY seg.start_ms, seg.id",
    )?;
    let voice = format!("{SPEAKER_KEY_VOICE_PREFIX}%");
    let rows = stmt.query_map(
        params![
            meeting_id,
            SPEAKER_OTHERS,
            i64::try_from(since_ms).unwrap_or(i64::MAX),
            voice
        ],
        |row| {
            Ok(PendingSegment {
                id: row.get(0)?,
                start_ms: u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                end_ms: u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
                text: row.get(3)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// A segment moved to another speaker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SegmentSpeakerChange {
    pub segment_id: i64,
    pub speaker_id: i64,
}

/// What one naming pass changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct NamingPass {
    pub changes: Vec<SegmentSpeakerChange>,
    /// A speaker was created or (re)named, so the people list changed.
    pub people_changed: bool,
}

/// Match the meeting's pending segments that have settled by `now_ms` to
/// the caption entries and move each clear match to its `caption:<name>`
/// speaker, named from the captions (with the email of the attendee of the
/// same name). A name the user typed is kept (see
/// [`speakers::name_speaker`]).
pub fn apply_captions(
    conn: &Connection,
    meeting_id: i64,
    now_ms: u64,
    entries: &[CaptionEntry],
    exclude: &[String],
    attendees: &[MeetingAttendee],
) -> Result<NamingPass> {
    let mut pass = NamingPass::default();
    if entries.is_empty() {
        return Ok(pass);
    }
    let since = now_ms.saturating_sub(RETRY_WINDOW_MS);
    let mut named: HashMap<String, i64> = HashMap::new();
    for segment in pending_segments(conn, meeting_id, since)? {
        if segment.end_ms.saturating_add(SETTLE_MS) > now_ms {
            continue;
        }
        let window = SegmentWindow {
            start_ms: segment.start_ms,
            end_ms: segment.end_ms,
            text: &segment.text,
        };
        let Some(speaker) = decide_speaker(window, entries, exclude) else {
            continue;
        };
        let name = display_name(&speaker);
        if name.is_empty() {
            continue;
        }
        let speaker_id = match named.get(&name) {
            Some(&id) => id,
            None => {
                let key = format!("{SPEAKER_KEY_CAPTION_PREFIX}{name}");
                let id = speakers::ensure_speaker(conn, meeting_id, &key)?;
                let email = matching_attendee(&name, attendees).and_then(|a| a.email.as_deref());
                if speakers::name_speaker(
                    conn,
                    id,
                    Some(name.as_str()),
                    email,
                    SpeakerSource::Captions,
                )? {
                    pass.people_changed = true;
                }
                named.insert(name, id);
                id
            }
        };
        speakers::assign_segment_speaker(conn, segment.id, speaker_id)?;
        pass.changes.push(SegmentSpeakerChange {
            segment_id: segment.id,
            speaker_id,
        });
    }
    if !pass.changes.is_empty() {
        // A new caption speaker appears in the people list even when its
        // name did not change (it was created just now).
        pass.people_changed = true;
    }
    Ok(pass)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(speaker: &str, text: &str, first: u64, last: u64) -> CaptionEntry {
        CaptionEntry {
            speaker: speaker.into(),
            text: text.into(),
            first_seen_ms: first,
            last_changed_ms: last,
        }
    }

    fn seg(start_ms: u64, end_ms: u64, text: &str) -> SegmentWindow<'_> {
        SegmentWindow {
            start_ms,
            end_ms,
            text,
        }
    }

    // ---- Diffing snapshots ----

    #[test]
    fn new_rows_become_entries_with_the_time_first_seen() {
        let mut t = CaptionTracker::new();
        t.observe(&[CaptionRow::new("Priya Shah", "Morning all")], 1_000);
        t.observe(
            &[
                CaptionRow::new("Priya Shah", "Morning all"),
                CaptionRow::new("Lee Chan", "Hi Priya"),
            ],
            2_000,
        );
        let e = t.entries();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0], entry("Priya Shah", "Morning all", 1_000, 1_000));
        assert_eq!(e[1], entry("Lee Chan", "Hi Priya", 2_000, 2_000));
    }

    #[test]
    fn a_growing_line_is_one_entry_that_keeps_changing() {
        let mut t = CaptionTracker::new();
        t.observe(&[CaptionRow::new("Lee", "So the")], 1_000);
        t.observe(&[CaptionRow::new("Lee", "So the budget")], 2_000);
        t.observe(&[CaptionRow::new("Lee", "So the budget is fine.")], 3_000);
        // Rewritten with punctuation and a corrected word.
        t.observe(&[CaptionRow::new("Lee", "So, the budget's fine.")], 4_000);
        t.observe(&[CaptionRow::new("Lee", "So, the budget's fine.")], 5_000);
        assert_eq!(
            t.entries(),
            [entry("Lee", "So, the budget's fine.", 1_000, 4_000)]
        );
    }

    #[test]
    fn lines_scrolling_off_the_top_are_kept_and_not_duplicated() {
        let mut t = CaptionTracker::new();
        let rows: Vec<CaptionRow> = (0..5)
            .map(|i| CaptionRow::new("A", &format!("line number {i}")))
            .collect();
        t.observe(&rows, 1_000);
        // The first two scroll away and a new one arrives.
        let mut next = rows[2..].to_vec();
        next.push(CaptionRow::new("B", "a new thought"));
        t.observe(&next, 2_000);
        assert_eq!(t.entries().len(), 6);
        assert_eq!(t.entries()[5].speaker, "B");
        assert_eq!(t.entries()[5].first_seen_ms, 2_000);
        assert!(t.entries()[..5].iter().all(|e| e.first_seen_ms == 1_000));
    }

    #[test]
    fn the_same_words_said_twice_are_two_entries() {
        let mut t = CaptionTracker::new();
        t.observe(&[CaptionRow::new("A", "Yes")], 1_000);
        t.observe(
            &[
                CaptionRow::new("A", "Yes"),
                CaptionRow::new("B", "Ready?"),
                CaptionRow::new("A", "Yes"),
            ],
            2_000,
        );
        let e = t.entries();
        assert_eq!(e.len(), 3);
        assert_eq!(e[2], entry("A", "Yes", 2_000, 2_000));
    }

    #[test]
    fn a_line_inserted_above_keeps_order_and_blank_rows_are_skipped() {
        let mut t = CaptionTracker::new();
        t.observe(
            &[CaptionRow::new("A", "first"), CaptionRow::new("C", "third")],
            1_000,
        );
        t.observe(
            &[
                CaptionRow::new("A", "first"),
                CaptionRow::new("B", "second"),
                CaptionRow::new("C", "third"),
                CaptionRow::new("D", "  "),
            ],
            2_000,
        );
        let speakers: Vec<&str> = t.entries().iter().map(|e| e.speaker.as_str()).collect();
        assert_eq!(speakers, ["A", "B", "C"]);
        assert_eq!(t.entries()[2].first_seen_ms, 1_000);
    }

    #[test]
    fn pruning_drops_old_entries() {
        let mut t = CaptionTracker::new();
        t.observe(&[CaptionRow::new("A", "old")], 1_000);
        t.observe(
            &[CaptionRow::new("A", "old"), CaptionRow::new("B", "new")],
            200_000,
        );
        t.prune(200_000 - KEEP_ENTRIES_MS);
        assert_eq!(t.entries().len(), 1);
        assert_eq!(t.entries()[0].speaker, "B");
    }

    // ---- Matching segments ----

    #[test]
    fn shared_words_name_the_segment() {
        let entries = [
            entry(
                "Priya Shah",
                "Can everyone see my screen now?",
                10_000,
                12_000,
            ),
            entry("Lee Chan", "Yes, looks good.", 12_500, 13_000),
        ];
        let got = decide_speaker(
            seg(8_000, 11_000, "can everyone see my screen"),
            &entries,
            &[],
        );
        assert_eq!(got.as_deref(), Some("Priya Shah"));
    }

    #[test]
    fn recognition_slips_still_match() {
        let entries = [
            entry("Priya", "The quarterly forecast", 5_000, 6_000),
            entry("Lee", "Agreed", 5_000, 6_000),
        ];
        let got = decide_speaker(seg(3_000, 5_000, "the quartely forcast"), &entries, &[]);
        assert_eq!(got.as_deref(), Some("Priya"));
    }

    #[test]
    fn without_shared_words_time_overlap_decides() {
        let entries = [
            entry("Priya", "zzz", 4_000, 9_000), // spoken ~1_000..9_000
            entry("Lee", "qqq", 9_500, 10_000),  // spoken ~6_500..10_000
        ];
        let got = decide_speaker(seg(1_000, 6_000, "different words entirely"), &entries, &[]);
        assert_eq!(got.as_deref(), Some("Priya"));
    }

    #[test]
    fn two_speakers_in_one_segment_pick_the_majority() {
        let entries = [
            entry(
                "Priya",
                "we should ship on Friday after review",
                4_000,
                6_000,
            ),
            entry("Lee", "okay", 6_000, 6_500),
        ];
        let got = decide_speaker(
            seg(2_000, 6_000, "we should ship on friday after review okay"),
            &entries,
            &[],
        );
        assert_eq!(got.as_deref(), Some("Priya"));
    }

    #[test]
    fn a_tie_leaves_the_segment_alone() {
        let entries = [
            entry("Priya", "budget review", 4_000, 5_000),
            entry("Lee", "timeline review", 4_000, 5_000),
        ];
        let got = decide_speaker(seg(2_000, 5_000, "budget timeline"), &entries, &[]);
        assert_eq!(got, None);
    }

    #[test]
    fn captions_far_away_or_absent_name_no_one() {
        let entries = [entry("Priya", "hello there", 60_000, 61_000)];
        assert_eq!(
            decide_speaker(seg(1_000, 3_000, "hello there"), &entries, &[]),
            None
        );
        assert_eq!(
            decide_speaker(seg(1_000, 3_000, "hello there"), &[], &[]),
            None
        );
    }

    #[test]
    fn the_users_own_captions_are_ignored() {
        let entries = [
            entry("Sam Example", "let's start the meeting", 4_000, 5_000),
            entry("Priya", "sounds good", 5_000, 5_500),
        ];
        let exclude = ["Example, Sam".to_string()];
        let got = decide_speaker(
            seg(2_000, 5_000, "let's start the meeting"),
            &entries,
            &exclude,
        );
        assert_eq!(got.as_deref(), Some("Priya"));
    }

    // ---- Names ----

    #[test]
    fn names_drop_teams_tags_and_match_attendees() {
        assert_eq!(display_name("  Priya   Shah (External) "), "Priya Shah");
        assert_eq!(display_name("Lee (Guest) (Unverified)"), "Lee");
        assert_eq!(display_name("(Guest)"), "(Guest)");
        assert!(same_person("Shah, Priya", "priya shah"));
        assert!(!same_person("Priya", "Priya Shah"));

        let attendee = |id: i64, name: &str, email: &str, is_self: bool| MeetingAttendee {
            id,
            meeting_id: 1,
            name: name.into(),
            email: Some(email.into()),
            is_organizer: false,
            response: None,
            is_self,
        };
        let list = [
            attendee(1, "Sam Example", "sam@x", true),
            attendee(2, "Shah, Priya", "priya@x", false),
            attendee(3, "Lee Chan", "lee@x", false),
            attendee(4, "Lee Chan", "lee2@x", false),
        ];
        let email = |n: &str| matching_attendee(n, &list).and_then(|a| a.email.clone());
        assert_eq!(email("Priya Shah (External)").as_deref(), Some("priya@x"));
        assert_eq!(email("Lee Chan"), None, "two attendees of that name");
        assert_eq!(email("Sam Example"), None, "never the user");
    }

    // ---- The UIA tree ----

    fn text(name: &str) -> UiNode {
        UiNode {
            name: name.into(),
            is_text: true,
            ..Default::default()
        }
    }

    fn group(handle: usize, class: &str, children: Vec<UiNode>) -> UiNode {
        UiNode {
            class_name: class.into(),
            handle,
            children,
            ..Default::default()
        }
    }

    fn row(handle: usize, speaker: &str, words: &str) -> UiNode {
        group(
            handle,
            "fui-ChatMessageCompact__body ___1abc f22iagw",
            vec![text(speaker), text(words)],
        )
    }

    #[test]
    fn the_pane_is_read_from_its_rows() {
        let list = group(
            3,
            "list",
            vec![
                group(4, "item", vec![row(5, "Priya Shah", "Good morning")]),
                group(6, "item", vec![row(7, "Lee Chan", "Hi")]),
                // A speaker whose words have not arrived yet.
                group(8, "item", vec![row(9, "Kim", "")]),
            ],
        );
        let root = group(1, "root", vec![group(2, "pane", vec![list])]);
        let read = read_pane(&root);
        assert!(read.pane_found);
        assert_eq!(
            read.rows,
            [
                CaptionRow::new("Priya Shah", "Good morning"),
                CaptionRow::new("Lee Chan", "Hi")
            ]
        );
        assert_eq!(read.container, Some(3));
    }

    #[test]
    fn text_with_nested_spans_is_read_once() {
        let nested = UiNode {
            name: "It works".into(),
            is_text: true,
            children: vec![text("It"), text("works")],
            ..Default::default()
        };
        let r = group(5, CAPTION_ROW_CLASS, vec![text("Lee"), nested]);
        let read = read_pane(&group(
            1,
            "",
            vec![group(2, "", vec![group(3, "", vec![r])])],
        ));
        assert_eq!(read.rows, [CaptionRow::new("Lee", "It works")]);
        // One row: the container is two levels up.
        assert_eq!(read.container, Some(2));
    }

    #[test]
    fn an_empty_pane_is_found_by_its_controls_and_no_pane_is_cheap_to_tell() {
        let button = UiNode {
            automation_id: "captions-panel-dismiss-button".into(),
            ..Default::default()
        };
        let read = read_pane(&group(1, "", vec![button]));
        assert!(read.pane_found);
        assert!(read.rows.is_empty());
        assert_eq!(read.container, None);

        let none = read_pane(&group(
            1,
            "",
            vec![text("Chat"), group(2, "fui-Other", vec![])],
        ));
        assert_eq!(none, PaneRead::default());
    }

    #[test]
    fn the_hint_waits_before_showing_and_clears_with_captions() {
        let mut h = CaptionHint::default();
        assert!(!h.update(Some(false)));
        assert!(!h.update(Some(false)));
        assert!(h.update(Some(false)));
        assert!(!h.update(Some(true)));
        assert!(!h.update(Some(false)));
        h.update(Some(false));
        assert!(h.update(Some(false)));
        assert!(!h.update(None), "no Teams call, no hint");
    }

    // ---- Naming in the database ----

    use crate::managers::meeting::store::{
        create_meeting, get_meeting, insert_segment, MEETINGS_MIGRATION,
        MEETING_SEGMENT_SPEAKER_MIGRATION,
    };
    use crate::managers::meeting::types::MeetingSegment;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(MEETINGS_MIGRATION).expect("migrate");
        conn.execute_batch(MEETING_SEGMENT_SPEAKER_MIGRATION)
            .expect("migrate segment speakers");
        conn.execute_batch(speakers::MEETING_SPEAKERS_MIGRATION)
            .expect("migrate speakers");
        conn
    }

    fn said(
        meeting_id: i64,
        start_ms: u64,
        end_ms: u64,
        text: &str,
        channel: &str,
    ) -> MeetingSegment {
        MeetingSegment {
            id: 0,
            meeting_id,
            start_ms,
            end_ms,
            text: text.to_string(),
            speaker: Some(channel.to_string()),
            speaker_id: None,
        }
    }

    #[test]
    fn captions_name_others_segments_only() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        let mine = insert_segment(
            &mut c,
            &said(id, 1_000, 3_000, "can you see my screen", "you"),
        )
        .unwrap();
        let theirs = insert_segment(
            &mut c,
            &said(id, 4_000, 6_000, "yes I can see it", "others"),
        )
        .unwrap();
        let late = insert_segment(
            &mut c,
            &said(id, 20_000, 22_000, "one more thing", "others"),
        )
        .unwrap();
        let entries = [
            entry("Sam", "Can you see my screen?", 2_500, 3_500),
            entry("Priya Shah (External)", "Yes, I can see it.", 6_000, 7_000),
        ];
        let attendees = [MeetingAttendee {
            id: 1,
            meeting_id: id,
            name: "Priya Shah".into(),
            email: Some("priya@example.com".into()),
            is_organizer: false,
            response: None,
            is_self: false,
        }];
        let pass = apply_captions(&c, id, 12_000, &entries, &[], &attendees).unwrap();
        assert!(pass.people_changed);
        assert_eq!(pass.changes.len(), 1);
        assert_eq!(pass.changes[0].segment_id, theirs.id);

        let m = get_meeting(&c, id).unwrap().unwrap();
        let priya = m
            .speakers
            .iter()
            .find(|s| s.key == "caption:Priya Shah")
            .unwrap();
        assert_eq!(priya.display_name.as_deref(), Some("Priya Shah"));
        assert_eq!(priya.email.as_deref(), Some("priya@example.com"));
        assert_eq!(priya.source, SpeakerSource::Captions);
        let by_id = |sid: i64| m.segments.iter().find(|s| s.id == sid).unwrap().speaker_id;
        assert_eq!(by_id(theirs.id), Some(priya.id));
        assert_eq!(
            by_id(mine.id),
            mine.speaker_id,
            "the microphone is never touched"
        );
        assert_eq!(by_id(late.id), late.speaker_id, "not settled yet");

        // Named segments are not offered again.
        let again = apply_captions(&c, id, 12_000, &entries, &[], &attendees).unwrap();
        assert_eq!(again, NamingPass::default());
    }

    #[test]
    fn captions_replace_voice_speakers_but_not_a_users_name() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        let voice = speakers::ensure_speaker(&c, id, "voice:1").unwrap();
        let mut s = said(id, 1_000, 2_000, "quarterly numbers look strong", "others");
        s.speaker_id = Some(voice);
        let seg = insert_segment(&mut c, &s).unwrap();
        // The user already named this caption speaker.
        let lee = speakers::ensure_speaker(&c, id, "caption:Lee Chan").unwrap();
        speakers::rename_speaker(&c, lee, Some("Lee (finance)"), None).unwrap();

        let entries = [entry(
            "Lee Chan",
            "Quarterly numbers look strong.",
            3_000,
            3_500,
        )];
        let pass = apply_captions(&c, id, 10_000, &entries, &[], &[]).unwrap();
        assert_eq!(pass.changes.len(), 1);
        let lee_now = speakers::get_speaker(&c, lee).unwrap().unwrap();
        assert_eq!(lee_now.display_name.as_deref(), Some("Lee (finance)"));
        assert_eq!(lee_now.source, SpeakerSource::User);
        let m = get_meeting(&c, id).unwrap().unwrap();
        assert_eq!(m.segments[0].id, seg.id);
        assert_eq!(m.segments[0].speaker_id, Some(lee));
    }
}
