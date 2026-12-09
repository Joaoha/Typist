//! Persistence for meetings, in the transcription-history SQLite database.
//!
//! The schema is added through the history database's migration list
//! (`managers::history::MIGRATIONS`), so it is versioned with everything else
//! in that file. Functions here take a plain connection so they can be tested
//! against an in-memory database.

use super::speakers;
use super::types::{speaker_label, MeetingDetail, MeetingSegment, MeetingSummary};
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension};

/// Migration that creates the meeting tables. Appended to the history DB's
/// migration list; never edit it once released (add a new migration instead).
pub const MEETINGS_MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS meetings (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    duration_secs INTEGER NOT NULL DEFAULT 0,
    system_audio BOOLEAN NOT NULL DEFAULT 0,
    summary TEXT
);
CREATE TABLE IF NOT EXISTS meeting_segments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    meeting_id INTEGER NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    start_ms INTEGER NOT NULL,
    end_ms INTEGER NOT NULL,
    text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_meeting_segments_meeting
    ON meeting_segments(meeting_id, start_ms);
";

/// Migration that records who spoke each segment (`you` for the microphone,
/// `others` for system audio, NULL when unknown). Appended last to the
/// history DB's migration list; never edit it once released.
pub const MEETING_SEGMENT_SPEAKER_MIGRATION: &str = "
ALTER TABLE meeting_segments ADD COLUMN speaker TEXT;
";

/// Maximum characters in a list preview.
pub const PREVIEW_CHARS: usize = 160;

fn to_u64(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn to_u32(v: i64) -> u32 {
    u32::try_from(v).unwrap_or(0)
}

/// Join segment texts into one transcript (one segment per line, in time
/// order), each line led by its capture channel (`You: ...`) when that is
/// known. [`meeting_transcript_text`] uses the speakers' names instead.
pub fn transcript_text(segments: &[MeetingSegment]) -> String {
    transcript_text_with(segments, |s| {
        speaker_label(s.speaker.as_deref()).map(str::to_string)
    })
}

/// The transcript of a meeting with each line led by its speaker's name.
pub fn meeting_transcript_text(meeting: &MeetingDetail) -> String {
    transcript_text_with(&meeting.segments, |s| meeting.speaker_label_for(s))
}

fn transcript_text_with<F>(segments: &[MeetingSegment], label: F) -> String
where
    F: Fn(&MeetingSegment) -> Option<String>,
{
    let mut ordered: Vec<&MeetingSegment> = segments.iter().collect();
    ordered.sort_by_key(|s| s.start_ms);
    ordered
        .into_iter()
        .filter(|s| !s.text.trim().is_empty())
        .map(|s| match label(s) {
            Some(label) => format!("{label}: {}", s.text.trim()),
            None => s.text.trim().to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// First `max_chars` characters of `text` on one line, with an ellipsis when
/// shortened. Char-based so multi-byte text is never split.
pub fn make_preview(text: &str, max_chars: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max_chars {
        return flat;
    }
    let mut cut: String = flat.chars().take(max_chars).collect();
    cut = cut.trim_end().to_string();
    cut.push('…');
    cut
}

pub fn create_meeting(
    conn: &Connection,
    title: &str,
    started_at: i64,
    system_audio: bool,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO meetings (title, started_at, system_audio) VALUES (?1, ?2, ?3)",
        params![title, started_at, system_audio],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Store a transcribed segment and extend the meeting's duration to cover it,
/// so the duration is right even if the app exits before the meeting stops.
/// A segment without a `speaker_id` gets its capture channel's speaker
/// (created on first use). Returns the segment as stored, with its row id.
pub fn insert_segment(conn: &mut Connection, segment: &MeetingSegment) -> Result<MeetingSegment> {
    let tx = conn.transaction()?;
    let speaker_id = match (segment.speaker_id, segment.speaker.as_deref()) {
        (Some(id), _) => Some(id),
        (None, Some(channel)) if !channel.trim().is_empty() => {
            Some(speakers::ensure_speaker(&tx, segment.meeting_id, channel)?)
        }
        (None, _) => None,
    };
    tx.execute(
        "INSERT INTO meeting_segments (meeting_id, start_ms, end_ms, text, speaker, speaker_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            segment.meeting_id,
            to_i64(segment.start_ms),
            to_i64(segment.end_ms),
            segment.text,
            segment.speaker,
            speaker_id
        ],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "UPDATE meetings SET duration_secs = MAX(duration_secs, ?2) WHERE id = ?1",
        params![segment.meeting_id, to_i64(segment.end_ms / 1000)],
    )?;
    tx.commit()?;
    Ok(MeetingSegment {
        id,
        speaker_id,
        ..segment.clone()
    })
}

pub fn finish_meeting(conn: &Connection, id: i64, ended_at: i64, duration_secs: u64) -> Result<()> {
    conn.execute(
        "UPDATE meetings SET ended_at = ?2, duration_secs = MAX(duration_secs, ?3) WHERE id = ?1",
        params![id, ended_at, to_i64(duration_secs)],
    )?;
    Ok(())
}

/// Every meeting, newest first. The note and screenshot counts come from
/// the same statement (indexed sub-selects), so the list costs one query
/// however many meetings there are.
pub fn list_meetings(conn: &Connection) -> Result<Vec<MeetingSummary>> {
    let mut stmt = conn.prepare(
        "SELECT m.id, m.title, m.started_at, m.duration_secs,
                (m.summary IS NOT NULL AND TRIM(m.summary) <> '') AS has_summary,
                (SELECT COUNT(*) FROM meeting_notes n
                 WHERE n.meeting_id = m.id) AS note_count,
                (SELECT COUNT(*) FROM meeting_assets a
                 WHERE a.meeting_id = m.id AND a.kind = 'screenshot') AS screenshot_count,
                COALESCE((SELECT GROUP_CONCAT(text, ' ') FROM (
                    SELECT s.text FROM meeting_segments s
                    WHERE s.meeting_id = m.id
                    ORDER BY s.start_ms
                    LIMIT 3
                )), '') AS preview
         FROM meetings m
         ORDER BY m.started_at DESC, m.id DESC",
    )?;
    let rows = stmt.query_map([], |row| {
        let preview: String = row.get("preview")?;
        Ok(MeetingSummary {
            id: row.get("id")?,
            title: row.get("title")?,
            started_at: row.get("started_at")?,
            duration_secs: to_u64(row.get("duration_secs")?),
            preview: make_preview(&preview, PREVIEW_CHARS),
            has_summary: row.get("has_summary")?,
            note_count: to_u32(row.get("note_count")?),
            screenshot_count: to_u32(row.get("screenshot_count")?),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_segments(conn: &Connection, meeting_id: i64) -> Result<Vec<MeetingSegment>> {
    let mut stmt = conn.prepare(
        "SELECT meeting_id, start_ms, end_ms, text, speaker, id, speaker_id
         FROM meeting_segments
         WHERE meeting_id = ?1 ORDER BY start_ms, id",
    )?;
    let rows = stmt.query_map(params![meeting_id], |row| {
        Ok(MeetingSegment {
            id: row.get(5)?,
            meeting_id: row.get(0)?,
            start_ms: to_u64(row.get(1)?),
            end_ms: to_u64(row.get(2)?),
            text: row.get(3)?,
            speaker: row.get(4)?,
            speaker_id: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_meeting(conn: &Connection, id: i64) -> Result<Option<MeetingDetail>> {
    let head = conn
        .query_row(
            "SELECT id, title, started_at, duration_secs, system_audio, summary
             FROM meetings WHERE id = ?1",
            params![id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, bool>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .optional()?;
    let Some((id, title, started_at, duration_secs, system_audio, summary)) = head else {
        return Ok(None);
    };
    let people = speakers::people(conn, id)?;
    Ok(Some(MeetingDetail {
        id,
        title,
        started_at,
        duration_secs: to_u64(duration_secs),
        system_audio,
        segments: get_segments(conn, id)?,
        summary,
        calendar_event_title: people.calendar_event_title,
        speakers: people.speakers,
        attendees: people.attendees,
    }))
}

/// Delete a meeting, its segments, its notes and its asset rows (the caller
/// removes the asset files). Returns `false` if it did not exist.
/// Segments are deleted explicitly rather than relying on `ON DELETE
/// CASCADE`, which SQLite only honours when foreign keys are enabled on the
/// connection (a build-time default that this code should not depend on).
pub fn delete_meeting(conn: &mut Connection, id: i64) -> Result<bool> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM meeting_segments WHERE meeting_id = ?1",
        params![id],
    )?;
    tx.execute(
        "DELETE FROM meeting_assets WHERE meeting_id = ?1",
        params![id],
    )?;
    tx.execute(
        "DELETE FROM meeting_notes WHERE meeting_id = ?1",
        params![id],
    )?;
    speakers::delete_for_meeting(&tx, id)?;
    let removed = tx.execute("DELETE FROM meetings WHERE id = ?1", params![id])?;
    tx.commit()?;
    Ok(removed > 0)
}

pub fn rename_meeting(conn: &Connection, id: i64, title: &str) -> Result<()> {
    let title = title.trim();
    if title.is_empty() {
        return Err(anyhow!("Meeting title cannot be empty"));
    }
    let updated = conn.execute(
        "UPDATE meetings SET title = ?2 WHERE id = ?1",
        params![id, title],
    )?;
    if updated == 0 {
        return Err(anyhow!("Meeting {} not found", id));
    }
    Ok(())
}

pub fn set_summary(conn: &Connection, id: i64, summary: &str) -> Result<()> {
    let updated = conn.execute(
        "UPDATE meetings SET summary = ?2 WHERE id = ?1",
        params![id, summary],
    )?;
    if updated == 0 {
        return Err(anyhow!("Meeting {} not found", id));
    }
    Ok(())
}

/// A `LIKE` pattern matching `query` anywhere, with `%`, `_` and the escape
/// character (a backslash) escaped.
fn like_pattern(query: &str) -> String {
    let mut out = String::with_capacity(query.len() + 2);
    out.push('%');
    for c in query.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// Characters of context kept on each side of a search match.
const SNIPPET_CONTEXT_CHARS: usize = 60;

/// A one-line excerpt of `text` around the first case-insensitive occurrence
/// of `query`, with ellipses where it was cut. `None` if it does not occur.
pub fn search_snippet(text: &str, query: &str) -> Option<String> {
    let flat: Vec<char> = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let needle: Vec<char> = query.trim().chars().map(fold).collect();
    if needle.is_empty() || needle.len() > flat.len() {
        return None;
    }
    let hay: Vec<char> = flat.iter().copied().map(fold).collect();
    let at = (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()] == needle[..])?;
    let start = at.saturating_sub(SNIPPET_CONTEXT_CHARS);
    let end = (at + needle.len() + SNIPPET_CONTEXT_CHARS).min(flat.len());
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.push_str(flat[start..end].iter().collect::<String>().trim());
    if end < flat.len() {
        out.push('…');
    }
    Some(out)
}

/// Meetings whose title, transcript, screenshot titles and captions or notes
/// contain `query` (case-insensitive for ASCII), newest first. The preview of each
/// result is an excerpt around the first transcript match when there is one,
/// else around the first matching note. A blank query lists every meeting.
pub fn search_meetings(conn: &Connection, query: &str) -> Result<Vec<MeetingSummary>> {
    let query = query.trim();
    if query.is_empty() {
        return list_meetings(conn);
    }
    let pattern = like_pattern(query);
    let mut stmt = conn.prepare(
        "SELECT m.id FROM meetings m
         WHERE m.title LIKE ?1 ESCAPE '\\'
            OR EXISTS (SELECT 1 FROM meeting_segments s
                       WHERE s.meeting_id = m.id AND s.text LIKE ?1 ESCAPE '\\')
            OR EXISTS (SELECT 1 FROM meeting_assets a
                       WHERE a.meeting_id = m.id
                         AND (a.title LIKE ?1 ESCAPE '\\' OR a.caption LIKE ?1 ESCAPE '\\'))
            OR EXISTS (SELECT 1 FROM meeting_notes n
                       WHERE n.meeting_id = m.id AND n.text LIKE ?1 ESCAPE '\\')",
    )?;
    let ids = stmt
        .query_map(params![pattern], |row| row.get::<_, i64>(0))?
        .collect::<rusqlite::Result<std::collections::HashSet<i64>>>()?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut results = Vec::new();
    for mut summary in list_meetings(conn)? {
        if !ids.contains(&summary.id) {
            continue;
        }
        let mut snippet = get_segments(conn, summary.id)?
            .iter()
            .find_map(|seg| search_snippet(&seg.text, query));
        if snippet.is_none() {
            snippet = super::notes::list_notes(conn, summary.id)?
                .iter()
                .find_map(|note| search_snippet(&note.text, query));
        }
        if let Some(snippet) = snippet {
            summary.preview = snippet;
        }
        results.push(summary);
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(MEETINGS_MIGRATION).expect("migrate");
        conn.execute_batch(super::super::assets::MEETING_ASSETS_MIGRATION)
            .expect("migrate assets");
        conn.execute_batch(super::super::notes::MEETING_NOTES_MIGRATION)
            .expect("migrate notes");
        conn.execute_batch(super::super::assets::MEETING_ASSET_TITLE_MIGRATION)
            .expect("migrate asset titles");
        conn.execute_batch(MEETING_SEGMENT_SPEAKER_MIGRATION)
            .expect("migrate segment speakers");
        conn.execute_batch(speakers::MEETING_SPEAKERS_MIGRATION)
            .expect("migrate speakers");
        conn.execute_batch(super::super::voices::MEETING_VOICES_MIGRATION)
            .expect("migrate voices");
        conn
    }

    fn seg(meeting_id: i64, start_ms: u64, end_ms: u64, text: &str) -> MeetingSegment {
        MeetingSegment {
            id: 0,
            meeting_id,
            start_ms,
            end_ms,
            text: text.to_string(),
            speaker: None,
            speaker_id: None,
        }
    }

    fn spoken(
        meeting_id: i64,
        start_ms: u64,
        end_ms: u64,
        text: &str,
        speaker: &str,
    ) -> MeetingSegment {
        MeetingSegment {
            speaker: Some(speaker.to_string()),
            ..seg(meeting_id, start_ms, end_ms, text)
        }
    }

    #[test]
    fn create_insert_and_read_back() {
        let mut c = conn();
        let id = create_meeting(&c, "Standup", 1_700_000_000, true).unwrap();
        insert_segment(&mut c, &seg(id, 30_000, 61_500, "second part")).unwrap();
        insert_segment(&mut c, &seg(id, 0, 30_000, "first part")).unwrap();

        let m = get_meeting(&c, id).unwrap().expect("meeting exists");
        assert_eq!(m.title, "Standup");
        assert_eq!(m.started_at, 1_700_000_000);
        assert!(m.system_audio);
        assert_eq!(m.duration_secs, 61, "duration follows the last segment");
        assert_eq!(m.summary, None);
        let texts: Vec<_> = m.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["first part", "second part"], "ordered by start");

        finish_meeting(&c, id, 1_700_000_070, 70).unwrap();
        assert_eq!(get_meeting(&c, id).unwrap().unwrap().duration_secs, 70);
        // finish never shortens a duration the segments already cover
        finish_meeting(&c, id, 1_700_000_070, 5).unwrap();
        assert_eq!(get_meeting(&c, id).unwrap().unwrap().duration_secs, 70);

        assert!(get_meeting(&c, id + 1).unwrap().is_none());
    }

    #[test]
    fn list_has_preview_and_summary_flag_newest_first() {
        let mut c = conn();
        let a = create_meeting(&c, "Old", 100, false).unwrap();
        let b = create_meeting(&c, "New", 200, false).unwrap();
        insert_segment(&mut c, &seg(a, 0, 1000, "hello")).unwrap();
        insert_segment(&mut c, &seg(a, 1000, 2000, "world")).unwrap();
        set_summary(&c, b, "a summary").unwrap();

        let list = list_meetings(&c).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, b);
        assert!(list[0].has_summary);
        assert_eq!(list[0].preview, "");
        assert_eq!(list[1].id, a);
        assert!(!list[1].has_summary);
        assert_eq!(list[1].preview, "hello world");
    }

    #[test]
    fn list_counts_notes_and_screenshots_per_meeting() {
        let c = conn();
        let a = create_meeting(&c, "With extras", 100, false).unwrap();
        let b = create_meeting(&c, "Plain", 200, false).unwrap();
        for (text, offset_ms) in [("first", 1_000), ("second", 2_000)] {
            c.execute(
                "INSERT INTO meeting_notes (meeting_id, text, offset_ms, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 1, 1)",
                params![a, text, offset_ms],
            )
            .unwrap();
        }
        for (kind, file_name) in [("screenshot", "a.png"), ("other", "b.bin")] {
            c.execute(
                "INSERT INTO meeting_assets
                     (meeting_id, kind, file_name, mime, offset_ms, created_at)
                 VALUES (?1, ?2, ?3, 'image/png', 0, 1)",
                params![a, kind, file_name],
            )
            .unwrap();
        }

        let list = list_meetings(&c).unwrap();
        assert_eq!(list[0].id, b);
        assert_eq!((list[0].note_count, list[0].screenshot_count), (0, 0));
        assert_eq!(list[1].id, a);
        assert_eq!(list[1].note_count, 2);
        assert_eq!(list[1].screenshot_count, 1, "only screenshots are counted");
    }

    #[test]
    fn delete_removes_segments() {
        let mut c = conn();
        let a = create_meeting(&c, "A", 1, false).unwrap();
        let b = create_meeting(&c, "B", 2, false).unwrap();
        insert_segment(&mut c, &seg(a, 0, 1000, "a1")).unwrap();
        insert_segment(&mut c, &seg(b, 0, 1000, "b1")).unwrap();

        assert!(delete_meeting(&mut c, a).unwrap());
        assert!(
            !delete_meeting(&mut c, a).unwrap(),
            "second delete is a no-op"
        );
        assert!(get_meeting(&c, a).unwrap().is_none());
        let orphans: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM meeting_segments WHERE meeting_id = ?1",
                [a],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(orphans, 0);
        assert_eq!(get_meeting(&c, b).unwrap().unwrap().segments.len(), 1);
    }

    #[test]
    fn rename_validates_and_trims() {
        let c = conn();
        let id = create_meeting(&c, "A", 1, false).unwrap();
        rename_meeting(&c, id, "  Planning  ").unwrap();
        assert_eq!(get_meeting(&c, id).unwrap().unwrap().title, "Planning");
        assert!(rename_meeting(&c, id, "   ").is_err());
        assert!(rename_meeting(&c, id + 99, "X").is_err());
        assert!(set_summary(&c, id + 99, "X").is_err());
    }

    #[test]
    fn preview_and_transcript_helpers() {
        assert_eq!(make_preview("  a \n b  ", 10), "a b");
        assert_eq!(make_preview("abcdef", 3), "abc…");
        assert_eq!(make_preview("ééééé", 2), "éé…");
        let segs = [
            seg(1, 0, 1, " one "),
            seg(1, 1, 2, "  "),
            seg(1, 2, 3, "two"),
        ];
        assert_eq!(transcript_text(&segs), "one\ntwo");
    }

    #[test]
    fn speakers_are_stored_and_overlapping_segments_ordered_by_start() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 100, true).unwrap();
        // The two sources are transcribed separately, so a later "others"
        // segment can be saved before an earlier, overlapping "you" one.
        insert_segment(&mut c, &spoken(id, 2_000, 6_000, "and the plan", "others")).unwrap();
        insert_segment(&mut c, &spoken(id, 0, 4_000, "so what's next", "you")).unwrap();
        insert_segment(&mut c, &seg(id, 7_000, 8_000, "unknown")).unwrap();

        let m = get_meeting(&c, id).unwrap().unwrap();
        let got: Vec<_> = m
            .segments
            .iter()
            .map(|s| (s.start_ms, s.speaker.as_deref()))
            .collect();
        assert_eq!(
            got,
            [(0, Some("you")), (2_000, Some("others")), (7_000, None)]
        );
        assert_eq!(
            transcript_text(&m.segments),
            "You: so what's next\nOthers: and the plan\nunknown"
        );
    }

    #[test]
    fn transcript_text_orders_by_start() {
        let segs = [
            spoken(1, 5_000, 6_000, "second", "others"),
            spoken(1, 1_000, 9_000, "first", "you"),
        ];
        assert_eq!(transcript_text(&segs), "You: first\nOthers: second");
    }

    #[test]
    fn speaker_migration_keeps_existing_segments() {
        let mut c = Connection::open_in_memory().expect("open in-memory db");
        c.execute_batch(MEETINGS_MIGRATION).expect("migrate");
        let id = create_meeting(&c, "Old", 1, false).unwrap();
        c.execute(
            "INSERT INTO meeting_segments (meeting_id, start_ms, end_ms, text)
             VALUES (?1, 0, 1000, 'before speakers')",
            [id],
        )
        .unwrap();
        c.execute_batch(MEETING_SEGMENT_SPEAKER_MIGRATION)
            .expect("migrate segment speakers");
        c.execute_batch(speakers::MEETING_SPEAKERS_MIGRATION)
            .expect("migrate speakers");
        insert_segment(&mut c, &spoken(id, 1_000, 2_000, "after", "you")).unwrap();
        let segs = get_segments(&c, id).unwrap();
        assert_eq!(segs[0].text, "before speakers");
        assert_eq!(segs[0].speaker, None);
        assert_eq!(segs[1].speaker.as_deref(), Some("you"));
    }

    #[test]
    fn search_matches_title_transcript_and_captions() {
        let mut c = conn();
        let a = create_meeting(&c, "Budget review", 100, false).unwrap();
        let b = create_meeting(&c, "Standup", 200, false).unwrap();
        let d = create_meeting(&c, "Retro", 300, false).unwrap();
        insert_segment(
            &mut c,
            &seg(b, 0, 1000, "We talked about the BUDGET for Q3"),
        )
        .unwrap();
        c.execute(
            "INSERT INTO meeting_assets (meeting_id, kind, file_name, mime, caption, offset_ms, created_at)
             VALUES (?1, 'screenshot', 's.png', 'image/png', 'budget slide', 0, 0)",
            [d],
        )
        .unwrap();

        let hits = search_meetings(&c, "  budget ").unwrap();
        let ids: Vec<_> = hits.iter().map(|m| m.id).collect();
        assert_eq!(ids, [d, b, a], "newest first");
        assert_eq!(hits[1].preview, "We talked about the BUDGET for Q3");

        assert!(search_meetings(&c, "nothing like this").unwrap().is_empty());
        assert_eq!(search_meetings(&c, "   ").unwrap().len(), 3);
        // LIKE wildcards in the query are literal.
        assert!(search_meetings(&c, "%").unwrap().is_empty());
        assert!(search_meetings(&c, "_").unwrap().is_empty());
    }

    #[test]
    fn search_matches_screenshot_titles() {
        let c = conn();
        let a = create_meeting(&c, "Standup", 100, false).unwrap();
        let b = create_meeting(&c, "Retro", 200, false).unwrap();
        c.execute(
            "INSERT INTO meeting_assets
                 (meeting_id, kind, file_name, mime, title, caption, offset_ms, created_at)
             VALUES (?1, 'screenshot', 's.png', 'image/png', 'Pricing table', 'draft', 0, 0)",
            [a],
        )
        .unwrap();
        c.execute(
            "INSERT INTO meeting_assets
                 (meeting_id, kind, file_name, mime, caption, offset_ms, created_at)
             VALUES (?1, 'screenshot', 't.png', 'image/png', 'nothing here', 0, 0)",
            [b],
        )
        .unwrap();

        let hits = search_meetings(&c, "PRICING").unwrap();
        let ids: Vec<_> = hits.iter().map(|m| m.id).collect();
        assert_eq!(ids, [a], "only the meeting with the titled screenshot");
        // The caption of the same screenshot still matches.
        assert_eq!(search_meetings(&c, "draft").unwrap().len(), 1);
    }

    #[test]
    fn search_matches_notes() {
        use super::super::notes::{add_note, NoteOffset};

        let mut c = conn();
        let a = create_meeting(&c, "Standup", 100, false).unwrap();
        let b = create_meeting(&c, "Retro", 200, false).unwrap();
        let other = create_meeting(&c, "Planning", 300, false).unwrap();
        let note = "Ask Priya about the ROLLOUT date";
        insert_segment(&mut c, &seg(a, 0, 1000, "nothing relevant here")).unwrap();
        add_note(&c, a, note, NoteOffset::End, 0).unwrap();
        insert_segment(&mut c, &seg(b, 0, 1000, "the rollout went well")).unwrap();
        add_note(&c, b, "rollout follow-up", NoteOffset::End, 0).unwrap();
        add_note(&c, other, "unrelated", NoteOffset::End, 0).unwrap();

        let hits = search_meetings(&c, "rollout").unwrap();
        let ids: Vec<_> = hits.iter().map(|m| m.id).collect();
        assert_eq!(ids, [b, a], "newest first, only matching meetings");
        // A transcript match is preferred for the preview; otherwise the note.
        assert_eq!(hits[0].preview, "the rollout went well");
        assert_eq!(hits[1].preview, note);

        // A deleted meeting's notes no longer match.
        assert!(delete_meeting(&mut c, a).unwrap());
        assert!(search_meetings(&c, "priya").unwrap().is_empty());
    }

    #[test]
    fn delete_removes_note_rows() {
        use super::super::notes::{add_note, NoteOffset};

        let mut c = conn();
        let a = create_meeting(&c, "A", 1, false).unwrap();
        let b = create_meeting(&c, "B", 2, false).unwrap();
        add_note(&c, a, "one", NoteOffset::End, 0).unwrap();
        add_note(&c, a, "two", NoteOffset::End, 0).unwrap();
        add_note(&c, b, "kept", NoteOffset::End, 0).unwrap();
        assert!(delete_meeting(&mut c, a).unwrap());
        let left: i64 = c
            .query_row("SELECT COUNT(*) FROM meeting_notes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 1);
        let kept = super::super::notes::list_notes(&c, b).unwrap();
        assert_eq!(kept.len(), 1, "the other meeting keeps its note");
    }

    #[test]
    fn snippet_is_cut_around_the_match() {
        assert_eq!(
            search_snippet("Hello World", "world").as_deref(),
            Some("Hello World")
        );
        assert_eq!(search_snippet("abc", "x"), None);
        assert_eq!(search_snippet("abc", " "), None);
        let long = format!("{} needle {}", "a ".repeat(100), "b ".repeat(100));
        let snip = search_snippet(&long, "NEEDLE").unwrap();
        assert!(snip.starts_with('…') && snip.ends_with('…'));
        assert!(snip.contains("needle"));
        assert!(snip.chars().count() <= 2 * SNIPPET_CONTEXT_CHARS + 6 + 2);
        assert_eq!(
            search_snippet("Ünïcode text", "ünï").as_deref(),
            Some("Ünïcode text")
        );
    }

    #[test]
    fn delete_removes_asset_rows() {
        let mut c = conn();
        let a = create_meeting(&c, "A", 1, false).unwrap();
        c.execute(
            "INSERT INTO meeting_assets (meeting_id, kind, file_name, mime, offset_ms, created_at)
             VALUES (?1, 'screenshot', 's.png', 'image/png', 0, 0)",
            [a],
        )
        .unwrap();
        assert!(delete_meeting(&mut c, a).unwrap());
        let left: i64 = c
            .query_row("SELECT COUNT(*) FROM meeting_assets", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }
}
