//! Notes the user types during or after a meeting.
//!
//! A note is text with a time offset into the meeting, so it sits in the
//! timeline between transcript segments and screenshots. Functions take a
//! plain connection so they can be tested against an in-memory database.
//! Note text is user content: it is never logged.

use super::types::MeetingNote;
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension};

/// Migration that creates the meeting notes table. Appended to the history
/// DB's migration list after [`super::assets::MEETING_ASSETS_MIGRATION`];
/// never edit it once released.
pub const MEETING_NOTES_MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS meeting_notes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    meeting_id INTEGER NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    text TEXT NOT NULL,
    offset_ms INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_meeting_notes_meeting
    ON meeting_notes(meeting_id, offset_ms);
";

/// Event carrying each new [`MeetingNote`].
pub const NOTE_EVENT: &str = "meeting-note-added";

/// Longest note accepted, in characters. Longer notes are rejected rather
/// than cut, so the user never loses text without being told.
pub const MAX_NOTE_CHARS: usize = 10_000;

fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn to_u64(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

/// The note text trimmed, or an error when it is blank or too long.
pub fn validate_text(text: &str) -> Result<&str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("A note cannot be empty"));
    }
    if trimmed.chars().count() > MAX_NOTE_CHARS {
        return Err(anyhow!(
            "A note cannot be longer than {} characters",
            MAX_NOTE_CHARS
        ));
    }
    Ok(trimmed)
}

/// An offset in seconds as whole milliseconds. Refuses anything that is not
/// a finite, non-negative number.
pub fn offset_seconds_to_ms(offset_seconds: f64) -> Result<u64> {
    if !offset_seconds.is_finite() || offset_seconds < 0.0 {
        return Err(anyhow!("A note's time offset must be zero or more"));
    }
    let ms = (offset_seconds * 1000.0).round();
    // Above i64::MAX the value could not be stored; no meeting is that long.
    if ms >= i64::MAX as f64 {
        return Err(anyhow!("A note's time offset is too large"));
    }
    Ok(ms as u64)
}

/// Where a new note goes in its meeting's timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteOffset {
    /// The meeting is being recorded: the elapsed time measured by the
    /// backend, in milliseconds. A caller-supplied offset is ignored.
    Live(u64),
    /// The meeting is over and the caller chose a time, in seconds. Checked,
    /// then capped at the meeting's length.
    At(f64),
    /// The meeting is over and no time was given: the note goes at the end.
    End,
}

impl NoteOffset {
    /// Pick the offset for a new note on `meeting_id`. `live` is the
    /// meeting being recorded (or finalised) and its elapsed milliseconds:
    /// for that meeting the backend's clock wins over `requested`.
    pub fn resolve(live: Option<(i64, u64)>, meeting_id: i64, requested: Option<f64>) -> Self {
        if let Some((live_id, elapsed_ms)) = live {
            if live_id == meeting_id {
                return Self::Live(elapsed_ms);
            }
        }
        match requested {
            Some(seconds) => Self::At(seconds),
            None => Self::End,
        }
    }
}

fn meeting_duration_ms(conn: &Connection, meeting_id: i64) -> Result<Option<u64>> {
    let secs: Option<i64> = conn
        .query_row(
            "SELECT duration_secs FROM meetings WHERE id = ?1",
            params![meeting_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(secs.map(|s| to_u64(s).saturating_mul(1000)))
}

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MeetingNote> {
    Ok(MeetingNote {
        id: row.get(0)?,
        meeting_id: row.get(1)?,
        text: row.get(2)?,
        offset_seconds: to_u64(row.get(3)?) as f64 / 1000.0,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

const SELECT_COLUMNS: &str =
    "SELECT id, meeting_id, text, offset_ms, created_at, updated_at FROM meeting_notes";

/// Add a note to a meeting. Fails when the meeting does not exist, the text
/// is blank or too long, or the offset is not a finite, non-negative number.
/// `now` is Unix seconds.
pub fn add_note(
    conn: &Connection,
    meeting_id: i64,
    text: &str,
    offset: NoteOffset,
    now: i64,
) -> Result<MeetingNote> {
    let text = validate_text(text)?;
    // Checked before the meeting lookup so a bad offset is always refused.
    let requested_ms = match offset {
        NoteOffset::At(seconds) => Some(offset_seconds_to_ms(seconds)?),
        NoteOffset::Live(_) | NoteOffset::End => None,
    };
    let duration_ms = meeting_duration_ms(conn, meeting_id)?
        .ok_or_else(|| anyhow!("Meeting {} not found", meeting_id))?;
    let offset_ms = match (offset, requested_ms) {
        (NoteOffset::Live(ms), _) => ms,
        (_, Some(ms)) => ms.min(duration_ms),
        (_, None) => duration_ms,
    };
    conn.execute(
        "INSERT INTO meeting_notes (meeting_id, text, offset_ms, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?4)",
        params![meeting_id, text, to_i64(offset_ms), now],
    )?;
    Ok(MeetingNote {
        id: conn.last_insert_rowid(),
        meeting_id,
        text: text.to_string(),
        offset_seconds: offset_ms as f64 / 1000.0,
        created_at: now,
        updated_at: now,
    })
}

pub fn get_note(conn: &Connection, note_id: i64) -> Result<Option<MeetingNote>> {
    Ok(conn
        .query_row(
            &format!("{SELECT_COLUMNS} WHERE id = ?1"),
            params![note_id],
            map_row,
        )
        .optional()?)
}

/// Notes of a meeting in time order (oldest first at equal offsets).
pub fn list_notes(conn: &Connection, meeting_id: i64) -> Result<Vec<MeetingNote>> {
    let mut stmt = conn.prepare(&format!(
        "{SELECT_COLUMNS} WHERE meeting_id = ?1 ORDER BY offset_ms, id"
    ))?;
    let rows = stmt.query_map(params![meeting_id], map_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Replace a note's text (its offset stays). `now` is Unix seconds.
pub fn update_note_text(
    conn: &Connection,
    note_id: i64,
    text: &str,
    now: i64,
) -> Result<MeetingNote> {
    let text = validate_text(text)?;
    let updated = conn.execute(
        "UPDATE meeting_notes SET text = ?2, updated_at = ?3 WHERE id = ?1",
        params![note_id, text, now],
    )?;
    if updated == 0 {
        return Err(anyhow!("Meeting note {} not found", note_id));
    }
    get_note(conn, note_id)?.ok_or_else(|| anyhow!("Meeting note {} not found", note_id))
}

/// Delete one note. Returns `false` if it did not exist.
pub fn delete_note(conn: &Connection, note_id: i64) -> Result<bool> {
    let removed = conn.execute("DELETE FROM meeting_notes WHERE id = ?1", [note_id])?;
    Ok(removed > 0)
}

/// How many notes a meeting has.
pub fn count_notes(conn: &Connection, meeting_id: i64) -> Result<u32> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM meeting_notes WHERE meeting_id = ?1",
        params![meeting_id],
        |row| row.get(0),
    )?;
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::managers::meeting::assets::{
        MEETING_ASSETS_MIGRATION, MEETING_ASSET_TITLE_MIGRATION,
    };
    use crate::managers::meeting::store::{
        create_meeting, delete_meeting, finish_meeting, MEETINGS_MIGRATION,
    };

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(MEETINGS_MIGRATION).expect("migrate");
        conn.execute_batch(MEETING_ASSETS_MIGRATION)
            .expect("migrate assets");
        conn.execute_batch(MEETING_NOTES_MIGRATION)
            .expect("migrate notes");
        conn.execute_batch(MEETING_ASSET_TITLE_MIGRATION)
            .expect("migrate asset titles");
        conn.execute_batch(crate::managers::meeting::store::MEETING_SEGMENT_SPEAKER_MIGRATION)
            .expect("migrate segment speakers");
        conn.execute_batch(crate::managers::meeting::speakers::MEETING_SPEAKERS_MIGRATION)
            .expect("migrate speakers");
        conn.execute_batch(crate::managers::meeting::voices::MEETING_VOICES_MIGRATION)
            .expect("migrate voices");
        conn
    }

    /// A finished meeting lasting `duration_secs`.
    fn meeting(c: &Connection, duration_secs: u64) -> i64 {
        let id = create_meeting(c, "M", 1, false).unwrap();
        finish_meeting(c, id, 100, duration_secs).unwrap();
        id
    }

    fn count_all(c: &Connection) -> i64 {
        c.query_row("SELECT COUNT(*) FROM meeting_notes", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn add_list_update_delete() {
        let c = conn();
        let m = meeting(&c, 600);
        let late = add_note(&c, m, "  follow up  ", NoteOffset::At(90.5), 10).unwrap();
        let early = add_note(&c, m, "agenda", NoteOffset::At(5.0), 11).unwrap();
        assert_eq!(late.text, "follow up", "text is trimmed");
        assert!((late.offset_seconds - 90.5).abs() < 1e-9);
        assert_eq!((late.created_at, late.updated_at), (10, 10));

        let ids: Vec<_> = list_notes(&c, m).unwrap().iter().map(|n| n.id).collect();
        assert_eq!(ids, [early.id, late.id], "ordered by offset");
        assert_eq!(count_notes(&c, m).unwrap(), 2);
        assert_eq!(get_note(&c, late.id).unwrap(), Some(late.clone()));

        let edited = update_note_text(&c, late.id, " changed ", 20).unwrap();
        assert_eq!(edited.text, "changed");
        assert_eq!((edited.created_at, edited.updated_at), (10, 20));
        assert!((edited.offset_seconds - 90.5).abs() < 1e-9, "offset stays");

        assert!(delete_note(&c, early.id).unwrap());
        assert!(!delete_note(&c, early.id).unwrap(), "second delete no-op");
        assert_eq!(list_notes(&c, m).unwrap(), [edited]);
    }

    #[test]
    fn rejects_empty_and_too_long_text() {
        let c = conn();
        let m = meeting(&c, 60);
        for blank in ["", "   ", "\n\t "] {
            assert!(add_note(&c, m, blank, NoteOffset::End, 0).is_err());
        }
        let longest = "é".repeat(MAX_NOTE_CHARS);
        let note = add_note(&c, m, &longest, NoteOffset::End, 0).unwrap();
        assert_eq!(note.text.chars().count(), MAX_NOTE_CHARS);
        let too_long = "x".repeat(MAX_NOTE_CHARS + 1);
        assert!(add_note(&c, m, &too_long, NoteOffset::End, 0).is_err());
        // Surrounding whitespace does not count towards the limit.
        let padded = format!("  {}  ", "x".repeat(MAX_NOTE_CHARS));
        assert!(add_note(&c, m, &padded, NoteOffset::End, 0).is_ok());

        // The same rules apply to edits, and a refused edit changes nothing.
        assert!(update_note_text(&c, note.id, "  ", 5).is_err());
        assert!(update_note_text(&c, note.id, &too_long, 5).is_err());
        assert_eq!(get_note(&c, note.id).unwrap().unwrap(), note);
        assert_eq!(count_all(&c), 2);
    }

    #[test]
    fn rejects_bad_offsets() {
        let c = conn();
        let m = meeting(&c, 60);
        for bad in [-0.001, -5.0, f64::NAN, f64::INFINITY, 1e300] {
            assert!(
                add_note(&c, m, "note", NoteOffset::At(bad), 0).is_err(),
                "{bad} must be rejected"
            );
        }
        assert!(add_note(&c, m, "note", NoteOffset::At(f64::NEG_INFINITY), 0).is_err());
        assert_eq!(count_all(&c), 0, "nothing was stored");
        assert_eq!(offset_seconds_to_ms(0.0).unwrap(), 0);
        assert_eq!(offset_seconds_to_ms(1.2346).unwrap(), 1235);
    }

    #[test]
    fn rejects_missing_meeting() {
        let c = conn();
        let m = meeting(&c, 60);
        for offset in [NoteOffset::End, NoteOffset::Live(5)] {
            assert!(add_note(&c, m + 99, "note", offset, 0).is_err());
        }
        assert!(add_note(&c, m + 99, "note", NoteOffset::At(1.0), 0).is_err());
        assert!(update_note_text(&c, 12345, "note", 0).is_err());
        assert_eq!(get_note(&c, 12345).unwrap(), None);
        assert_eq!(count_all(&c), 0);
        assert!(list_notes(&c, m + 99).unwrap().is_empty());
    }

    #[test]
    fn offsets_follow_the_meeting() {
        let c = conn();
        let m = meeting(&c, 120);
        // No offset: at the end of the meeting.
        let end = add_note(&c, m, "end", NoteOffset::End, 0).unwrap();
        assert!((end.offset_seconds - 120.0).abs() < 1e-9);
        // An offset past the end is capped at the meeting's length.
        let capped = add_note(&c, m, "late", NoteOffset::At(999.0), 0).unwrap();
        assert!((capped.offset_seconds - 120.0).abs() < 1e-9);
        // A live offset is the backend's clock and is used as it is.
        let live = add_note(&c, m, "live", NoteOffset::Live(300_250), 0).unwrap();
        assert!((live.offset_seconds - 300.25).abs() < 1e-9);
        // Notes at the same offset keep the order they were added in.
        let ids: Vec<_> = list_notes(&c, m).unwrap().iter().map(|n| n.id).collect();
        assert_eq!(ids, [end.id, capped.id, live.id]);
    }

    #[test]
    fn live_meetings_use_the_backend_clock() {
        // The meeting being recorded: the caller's offset is ignored.
        let live = Some((7, 42_000));
        let on_air = NoteOffset::Live(42_000);
        assert_eq!(NoteOffset::resolve(live, 7, None), on_air);
        assert_eq!(NoteOffset::resolve(live, 7, Some(f64::NAN)), on_air);
        assert_eq!(NoteOffset::resolve(live, 7, Some(1.0)), on_air);
        // Another meeting, or nothing recording: the caller's offset, else
        // the end.
        let at = NoteOffset::At(3.5);
        assert_eq!(NoteOffset::resolve(live, 8, Some(3.5)), at);
        assert_eq!(NoteOffset::resolve(live, 8, None), NoteOffset::End);
        assert_eq!(NoteOffset::resolve(None, 7, Some(3.5)), at);
        assert_eq!(NoteOffset::resolve(None, 7, None), NoteOffset::End);
    }

    #[test]
    fn deleting_a_meeting_removes_its_notes() {
        let mut c = conn();
        let a = meeting(&c, 60);
        let b = meeting(&c, 60);
        add_note(&c, a, "a1", NoteOffset::End, 0).unwrap();
        add_note(&c, a, "a2", NoteOffset::At(1.0), 0).unwrap();
        let kept = add_note(&c, b, "b1", NoteOffset::End, 0).unwrap();

        assert!(delete_meeting(&mut c, a).unwrap());
        assert!(list_notes(&c, a).unwrap().is_empty());
        assert_eq!(count_all(&c), 1, "only the other meeting's note is left");
        assert_eq!(list_notes(&c, b).unwrap(), [kept]);
    }

    #[test]
    fn text_is_stored_verbatim_not_interpreted_as_sql() {
        let c = conn();
        let m = meeting(&c, 60);
        let text = "'); DROP TABLE meeting_notes; --";
        let note = add_note(&c, m, text, NoteOffset::End, 0).unwrap();
        assert_eq!(get_note(&c, note.id).unwrap().unwrap().text, text);
        assert_eq!(count_all(&c), 1);
    }
}
