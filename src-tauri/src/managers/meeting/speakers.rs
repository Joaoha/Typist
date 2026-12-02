//! Who spoke in a meeting: its speakers, and the calendar event and
//! attendees it was matched to.
//!
//! Model:
//! - `meeting_speakers`: one row per voice (or group of voices) in a
//!   meeting, unique on `(meeting_id, key)`. Keys: `you` (the microphone),
//!   `others` (everyone on system audio), and for later naming streams
//!   `caption:<name>` (Teams live captions) and `voice:<n>` (local voice
//!   clustering). `display_name` is NULL until a name is known.
//! - `meeting_segments.speaker_id`: who said the segment. A new segment gets
//!   its capture channel's speaker (`speaker` column, which never changes);
//!   [`assign_segment_speaker`] and [`assign_channel_range`] move segments to
//!   another speaker.
//! - `meeting_attendees`: the matched calendar event's invitees, and
//!   `meetings.calendar_event_id` / `calendar_event_title`.
//!
//! Naming precedence: a name the user gave (`source = 'user'`) is never
//! overwritten by an automatic source ([`name_speaker`] refuses).

use super::types::{
    MeetingAttendee, MeetingPeople, MeetingSpeaker, SpeakerSource, SPEAKER_KEY_CAPTION_PREFIX,
    SPEAKER_KEY_VOICE_PREFIX, SPEAKER_OTHERS, SPEAKER_YOU,
};
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};

/// Migration that adds speakers, attendees and the matched calendar event,
/// and moves every existing segment's `speaker` (`you`/`others`) onto a
/// speaker row. Appended last to the history DB's migration list; never
/// edit it once released.
pub const MEETING_SPEAKERS_MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS meeting_speakers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    meeting_id INTEGER NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    display_name TEXT,
    source TEXT NOT NULL,
    email TEXT,
    UNIQUE (meeting_id, key)
);
CREATE TABLE IF NOT EXISTS meeting_attendees (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    meeting_id INTEGER NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    position INTEGER NOT NULL DEFAULT 0,
    name TEXT NOT NULL,
    email TEXT,
    is_organizer BOOLEAN NOT NULL DEFAULT 0,
    response TEXT,
    is_self BOOLEAN NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_meeting_attendees_meeting
    ON meeting_attendees(meeting_id, position);
ALTER TABLE meetings ADD COLUMN calendar_event_id TEXT;
ALTER TABLE meetings ADD COLUMN calendar_event_title TEXT;
ALTER TABLE meeting_segments ADD COLUMN speaker_id INTEGER REFERENCES meeting_speakers(id);
CREATE INDEX IF NOT EXISTS idx_meeting_segments_speaker
    ON meeting_segments(speaker_id);
INSERT OR IGNORE INTO meeting_speakers (meeting_id, key, source)
    SELECT DISTINCT meeting_id, speaker,
           CASE speaker WHEN 'you' THEN 'self' ELSE 'system' END
    FROM meeting_segments
    WHERE speaker IN ('you', 'others');
UPDATE meeting_segments
    SET speaker_id = (
        SELECT sp.id FROM meeting_speakers sp
        WHERE sp.meeting_id = meeting_segments.meeting_id
          AND sp.key = meeting_segments.speaker
    )
    WHERE speaker IN ('you', 'others');
";

const SPEAKER_COLUMNS: &str = "id, meeting_id, key, display_name, source, email";

fn read_speaker(row: &Row<'_>) -> rusqlite::Result<MeetingSpeaker> {
    let source: String = row.get(4)?;
    Ok(MeetingSpeaker {
        id: row.get(0)?,
        meeting_id: row.get(1)?,
        key: row.get(2)?,
        display_name: row.get(3)?,
        source: SpeakerSource::parse(&source),
        email: row.get(5)?,
    })
}

/// The source a speaker starts with (and returns to when a name is reset).
pub fn default_source_for_key(key: &str) -> SpeakerSource {
    if key == SPEAKER_YOU {
        SpeakerSource::SelfMic
    } else if key.starts_with(SPEAKER_KEY_CAPTION_PREFIX) {
        SpeakerSource::Captions
    } else if key.starts_with(SPEAKER_KEY_VOICE_PREFIX) {
        SpeakerSource::Voice
    } else {
        SpeakerSource::System
    }
}

fn clean(value: Option<&str>) -> Option<String> {
    value
        .map(|v| v.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|v| !v.is_empty())
}

/// Speakers of a meeting, in the order they were created.
pub fn list_speakers(conn: &Connection, meeting_id: i64) -> Result<Vec<MeetingSpeaker>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SPEAKER_COLUMNS} FROM meeting_speakers WHERE meeting_id = ?1 ORDER BY id"
    ))?;
    let rows = stmt.query_map(params![meeting_id], read_speaker)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_speaker(conn: &Connection, speaker_id: i64) -> Result<Option<MeetingSpeaker>> {
    Ok(conn
        .query_row(
            &format!("SELECT {SPEAKER_COLUMNS} FROM meeting_speakers WHERE id = ?1"),
            params![speaker_id],
            read_speaker,
        )
        .optional()?)
}

/// The id of the meeting's speaker with `key`, creating it (unnamed, with
/// the key's default source) when it does not exist. An existing speaker is
/// left as it is.
pub fn ensure_speaker(conn: &Connection, meeting_id: i64, key: &str) -> Result<i64> {
    let key = key.trim();
    if key.is_empty() {
        return Err(anyhow!("A speaker key cannot be empty"));
    }
    conn.execute(
        "INSERT INTO meeting_speakers (meeting_id, key, source) VALUES (?1, ?2, ?3)
         ON CONFLICT (meeting_id, key) DO NOTHING",
        params![meeting_id, key, default_source_for_key(key).as_str()],
    )?;
    Ok(conn.query_row(
        "SELECT id FROM meeting_speakers WHERE meeting_id = ?1 AND key = ?2",
        params![meeting_id, key],
        |row| row.get(0),
    )?)
}

/// Name a speaker from an automatic `source` (or the user). A name the user
/// gave is kept unless `source` is [`SpeakerSource::User`]. `name` of
/// `None` (or blank) clears the name. Returns whether the row changed.
pub fn name_speaker(
    conn: &Connection,
    speaker_id: i64,
    name: Option<&str>,
    email: Option<&str>,
    source: SpeakerSource,
) -> Result<bool> {
    let updated = conn.execute(
        "UPDATE meeting_speakers SET display_name = ?2, email = ?3, source = ?4
         WHERE id = ?1 AND (source <> 'user' OR ?4 = 'user')
           AND (display_name IS NOT ?2 OR email IS NOT ?3 OR source <> ?4)",
        params![speaker_id, clean(name), clean(email), source.as_str()],
    )?;
    Ok(updated > 0)
}

/// The user names a speaker (every segment it said shows the new name).
/// `None` or a blank name resets it to its default label.
pub fn rename_speaker(
    conn: &Connection,
    speaker_id: i64,
    name: Option<&str>,
    email: Option<&str>,
) -> Result<MeetingSpeaker> {
    let speaker = get_speaker(conn, speaker_id)?
        .ok_or_else(|| anyhow!("Speaker {} not found", speaker_id))?;
    match clean(name) {
        Some(name) => {
            name_speaker(
                conn,
                speaker_id,
                Some(name.as_str()),
                email,
                SpeakerSource::User,
            )?;
        }
        None => {
            conn.execute(
                "UPDATE meeting_speakers SET display_name = NULL, email = NULL, source = ?2
                 WHERE id = ?1",
                params![speaker_id, default_source_for_key(&speaker.key).as_str()],
            )?;
        }
    }
    get_speaker(conn, speaker_id)?.ok_or_else(|| anyhow!("Speaker {} not found", speaker_id))
}

/// Move one segment to another speaker of the same meeting.
pub fn assign_segment_speaker(conn: &Connection, segment_id: i64, speaker_id: i64) -> Result<()> {
    let updated = conn.execute(
        "UPDATE meeting_segments SET speaker_id = ?2
         WHERE id = ?1
           AND meeting_id = (SELECT meeting_id FROM meeting_speakers WHERE id = ?2)",
        params![segment_id, speaker_id],
    )?;
    if updated == 0 {
        return Err(anyhow!(
            "Segment {} and speaker {} are not in the same meeting",
            segment_id,
            speaker_id
        ));
    }
    Ok(())
}

/// Move every segment of `channel` (`you`/`others`) that overlaps
/// `start_ms..end_ms` to `speaker_id`. For a naming stream that knows who
/// spoke when (live captions). Returns how many segments moved.
pub fn assign_channel_range(
    conn: &Connection,
    meeting_id: i64,
    channel: &str,
    start_ms: u64,
    end_ms: u64,
    speaker_id: i64,
) -> Result<usize> {
    let to_i64 = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    Ok(conn.execute(
        "UPDATE meeting_segments SET speaker_id = ?5
         WHERE meeting_id = ?1 AND speaker = ?2 AND start_ms < ?4 AND end_ms > ?3
           AND EXISTS (SELECT 1 FROM meeting_speakers
                       WHERE id = ?5 AND meeting_id = ?1)",
        params![
            meeting_id,
            channel,
            to_i64(start_ms),
            to_i64(end_ms),
            speaker_id
        ],
    )?)
}

/// An attendee to store with [`replace_attendees`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewAttendee {
    pub name: String,
    pub email: Option<String>,
    pub is_organizer: bool,
    pub response: Option<String>,
    pub is_self: bool,
}

pub fn list_attendees(conn: &Connection, meeting_id: i64) -> Result<Vec<MeetingAttendee>> {
    let mut stmt = conn.prepare(
        "SELECT id, meeting_id, name, email, is_organizer, response, is_self
         FROM meeting_attendees WHERE meeting_id = ?1 ORDER BY position, id",
    )?;
    let rows = stmt.query_map(params![meeting_id], |row| {
        Ok(MeetingAttendee {
            id: row.get(0)?,
            meeting_id: row.get(1)?,
            name: row.get(2)?,
            email: row.get(3)?,
            is_organizer: row.get(4)?,
            response: row.get(5)?,
            is_self: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Replace a meeting's attendees, keeping the given order.
pub fn replace_attendees(
    conn: &mut Connection,
    meeting_id: i64,
    attendees: &[NewAttendee],
) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM meeting_attendees WHERE meeting_id = ?1",
        params![meeting_id],
    )?;
    for (position, a) in attendees.iter().enumerate() {
        tx.execute(
            "INSERT INTO meeting_attendees
                 (meeting_id, position, name, email, is_organizer, response, is_self)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                meeting_id,
                i64::try_from(position).unwrap_or(i64::MAX),
                a.name.trim(),
                clean(a.email.as_deref()),
                a.is_organizer,
                clean(a.response.as_deref()),
                a.is_self
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Everything about who was in a meeting, for the UI.
pub fn people(conn: &Connection, meeting_id: i64) -> Result<MeetingPeople> {
    let (title, calendar_event_title) = conn
        .query_row(
            "SELECT title, calendar_event_title FROM meetings WHERE id = ?1",
            params![meeting_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("Meeting {} not found", meeting_id))?;
    Ok(MeetingPeople {
        meeting_id,
        title,
        calendar_event_title,
        speakers: list_speakers(conn, meeting_id)?,
        attendees: list_attendees(conn, meeting_id)?,
    })
}

/// Remove a meeting's speakers and attendees (part of deleting a meeting).
pub fn delete_for_meeting(conn: &Connection, meeting_id: i64) -> Result<()> {
    super::voices::delete_for_meeting(conn, meeting_id)?;
    conn.execute(
        "DELETE FROM meeting_attendees WHERE meeting_id = ?1",
        params![meeting_id],
    )?;
    conn.execute(
        "DELETE FROM meeting_speakers WHERE meeting_id = ?1",
        params![meeting_id],
    )?;
    Ok(())
}

/// The calendar event matched to a meeting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarEventInfo {
    pub event_id: String,
    pub title: String,
    pub attendees: Vec<NewAttendee>,
}

/// The one person on the other side of the call: the only attendee who is
/// not the user and did not decline. `None` with zero or several.
pub fn single_other_attendee(attendees: &[NewAttendee]) -> Option<&NewAttendee> {
    let mut others = attendees.iter().filter(|a| {
        !a.is_self
            && !a.name.trim().is_empty()
            && !a
                .response
                .as_deref()
                .is_some_and(|r| r.trim().eq_ignore_ascii_case("declined"))
    });
    let first = others.next()?;
    others.next().is_none().then_some(first)
}

/// Apply what the calendar and the paired account say about a meeting:
/// store the matched event and its attendees, take the event's title when
/// the meeting still has `default_title`, name `you` after the user, and
/// name `others` after the single other attendee when there is exactly one.
/// Speakers are only named in meetings that recorded system audio (with the
/// microphone alone, one channel hears everyone). Names the user gave are
/// kept.
pub fn apply_calendar(
    conn: &mut Connection,
    meeting_id: i64,
    default_title: Option<&str>,
    event: Option<&CalendarEventInfo>,
    self_name: Option<&str>,
    self_email: Option<&str>,
) -> Result<()> {
    let system_audio: bool = conn.query_row(
        "SELECT system_audio FROM meetings WHERE id = ?1",
        params![meeting_id],
        |row| row.get(0),
    )?;

    let self_attendee_name = event
        .and_then(|e| e.attendees.iter().find(|a| a.is_self))
        .and_then(|a| clean(Some(a.name.as_str())));
    let self_name = clean(self_name).or(self_attendee_name);

    if let Some(event) = event {
        let title = clean(Some(event.title.as_str()));
        conn.execute(
            "UPDATE meetings SET calendar_event_id = ?2, calendar_event_title = ?3 WHERE id = ?1",
            params![meeting_id, event.event_id, title],
        )?;
        if let (Some(title), Some(default_title)) = (title.as_deref(), default_title) {
            conn.execute(
                "UPDATE meetings SET title = ?2 WHERE id = ?1 AND title = ?3",
                params![meeting_id, title, default_title],
            )?;
        }
        replace_attendees(conn, meeting_id, &event.attendees)?;
    }

    if !system_audio {
        return Ok(());
    }
    if let Some(name) = self_name.as_deref() {
        let you = ensure_speaker(conn, meeting_id, SPEAKER_YOU)?;
        name_speaker(conn, you, Some(name), self_email, SpeakerSource::SelfMic)?;
    }
    if let Some(other) = event.and_then(|e| single_other_attendee(&e.attendees)) {
        let others = ensure_speaker(conn, meeting_id, SPEAKER_OTHERS)?;
        name_speaker(
            conn,
            others,
            Some(other.name.as_str()),
            other.email.as_deref(),
            SpeakerSource::Calendar,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::managers::meeting::store::{
        self, create_meeting, get_meeting, insert_segment, MEETINGS_MIGRATION,
        MEETING_SEGMENT_SPEAKER_MIGRATION,
    };
    use crate::managers::meeting::types::MeetingSegment;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(MEETINGS_MIGRATION).expect("migrate");
        conn.execute_batch(crate::managers::meeting::assets::MEETING_ASSETS_MIGRATION)
            .expect("migrate assets");
        conn.execute_batch(crate::managers::meeting::notes::MEETING_NOTES_MIGRATION)
            .expect("migrate notes");
        conn.execute_batch(crate::managers::meeting::assets::MEETING_ASSET_TITLE_MIGRATION)
            .expect("migrate asset titles");
        conn.execute_batch(MEETING_SEGMENT_SPEAKER_MIGRATION)
            .expect("migrate segment speakers");
        conn.execute_batch(MEETING_SPEAKERS_MIGRATION)
            .expect("migrate speakers");
        conn.execute_batch(crate::managers::meeting::voices::MEETING_VOICES_MIGRATION)
            .expect("migrate voices");
        conn
    }

    fn said(meeting_id: i64, start_ms: u64, text: &str, channel: Option<&str>) -> MeetingSegment {
        MeetingSegment {
            id: 0,
            meeting_id,
            start_ms,
            end_ms: start_ms + 1000,
            text: text.to_string(),
            speaker: channel.map(str::to_string),
            speaker_id: None,
        }
    }

    fn attendee(name: &str, email: &str) -> NewAttendee {
        NewAttendee {
            name: name.to_string(),
            email: Some(email.to_string()),
            is_organizer: false,
            response: Some("accepted".to_string()),
            is_self: false,
        }
    }

    fn me() -> NewAttendee {
        NewAttendee {
            is_self: true,
            is_organizer: true,
            ..attendee("Sam Example", "sam@example.com")
        }
    }

    #[test]
    fn migration_moves_existing_speakers_onto_speaker_rows() {
        let mut c = Connection::open_in_memory().expect("open in-memory db");
        c.execute_batch(MEETINGS_MIGRATION).expect("migrate");
        c.execute_batch(MEETING_SEGMENT_SPEAKER_MIGRATION)
            .expect("migrate segment speakers");
        let call = create_meeting(&c, "Call", 1, true).unwrap();
        let solo = create_meeting(&c, "Solo", 2, false).unwrap();
        for (meeting, start, speaker) in [
            (call, 0, Some("you")),
            (call, 1000, Some("others")),
            (call, 2000, Some("you")),
            (solo, 0, None),
        ] {
            c.execute(
                "INSERT INTO meeting_segments (meeting_id, start_ms, end_ms, text, speaker)
                 VALUES (?1, ?2, ?2 + 500, 'x', ?3)",
                params![meeting, start, speaker],
            )
            .unwrap();
        }
        c.execute_batch(MEETING_SPEAKERS_MIGRATION)
            .expect("migrate speakers");

        let speakers = list_speakers(&c, call).unwrap();
        let keys: Vec<_> = speakers
            .iter()
            .map(|s| (s.key.as_str(), s.source, s.display_name.clone()))
            .collect();
        assert_eq!(keys.len(), 2);
        assert!(keys.contains(&("you", SpeakerSource::SelfMic, None)));
        assert!(keys.contains(&("others", SpeakerSource::System, None)));
        assert!(list_speakers(&c, solo).unwrap().is_empty());

        let id_of = |key: &str| speakers.iter().find(|s| s.key == key).unwrap().id;
        let segs = store::get_segments(&c, call).unwrap();
        let got: Vec<_> = segs.iter().map(|s| s.speaker_id).collect();
        assert_eq!(
            got,
            [
                Some(id_of("you")),
                Some(id_of("others")),
                Some(id_of("you"))
            ]
        );
        assert_eq!(store::get_segments(&c, solo).unwrap()[0].speaker_id, None);

        // New segments after the migration join the same rows.
        let stored = insert_segment(&mut c, &said(call, 3000, "more", Some("others"))).unwrap();
        assert_eq!(stored.speaker_id, Some(id_of("others")));
        assert!(stored.id > 0);
    }

    #[test]
    fn segments_get_their_channel_speaker() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        let a = insert_segment(&mut c, &said(id, 0, "hi", Some("you"))).unwrap();
        let b = insert_segment(&mut c, &said(id, 500, "hello", Some("others"))).unwrap();
        let none = insert_segment(&mut c, &said(id, 900, "?", None)).unwrap();
        assert_ne!(a.speaker_id, b.speaker_id);
        assert_eq!(none.speaker_id, None);
        assert_eq!(list_speakers(&c, id).unwrap().len(), 2);
    }

    #[test]
    fn renaming_a_speaker_names_all_its_segments() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        insert_segment(&mut c, &said(id, 0, "one", Some("others"))).unwrap();
        insert_segment(&mut c, &said(id, 1000, "two", Some("others"))).unwrap();
        let others = ensure_speaker(&c, id, SPEAKER_OTHERS).unwrap();
        let renamed = rename_speaker(&c, others, Some("  Priya   Shah "), None).unwrap();
        assert_eq!(renamed.display_name.as_deref(), Some("Priya Shah"));
        assert_eq!(renamed.source, SpeakerSource::User);

        let m = get_meeting(&c, id).unwrap().unwrap();
        let labels: Vec<_> = m.segments.iter().map(|s| m.speaker_label_for(s)).collect();
        assert_eq!(
            labels,
            [
                Some("Priya Shah".to_string()),
                Some("Priya Shah".to_string())
            ]
        );

        // An automatic source does not overwrite the user's name...
        assert!(!name_speaker(&c, others, Some("Bot"), None, SpeakerSource::Calendar).unwrap());
        // ...and a reset brings the default back.
        let reset = rename_speaker(&c, others, None, None).unwrap();
        assert_eq!(reset.display_name, None);
        assert_eq!(reset.source, SpeakerSource::System);
        assert_eq!(reset.label().as_deref(), Some("Others"));
    }

    #[test]
    fn single_segments_can_move_to_a_new_speaker() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        let other = create_meeting(&c, "Other", 2, true).unwrap();
        let first = insert_segment(&mut c, &said(id, 0, "one", Some("others"))).unwrap();
        insert_segment(&mut c, &said(id, 1000, "two", Some("others"))).unwrap();
        insert_segment(&mut c, &said(id, 1500, "me", Some("you"))).unwrap();

        let voice = ensure_speaker(&c, id, "voice:1").unwrap();
        assert_eq!(
            get_speaker(&c, voice).unwrap().unwrap().source,
            SpeakerSource::Voice
        );
        assign_segment_speaker(&c, first.id, voice).unwrap();
        let caption = ensure_speaker(&c, id, "caption:Lee").unwrap();
        // Only the system-audio segment in range moves.
        assert_eq!(
            assign_channel_range(&c, id, SPEAKER_OTHERS, 1000, 2000, caption).unwrap(),
            1
        );

        let m = get_meeting(&c, id).unwrap().unwrap();
        let labels: Vec<_> = m
            .segments
            .iter()
            .map(|s| m.speaker_label_for(s).unwrap())
            .collect();
        assert_eq!(labels, ["Speaker 1", "Lee", "You"]);

        // A speaker of another meeting cannot be assigned.
        let foreign = ensure_speaker(&c, other, SPEAKER_OTHERS).unwrap();
        assert!(assign_segment_speaker(&c, first.id, foreign).is_err());
    }

    #[test]
    fn one_other_attendee_names_others() {
        let mut c = conn();
        let default = "Meeting November 30, 2026 9:00AM";
        let id = create_meeting(&c, default, 1, true).unwrap();
        let event = CalendarEventInfo {
            event_id: "evt-1".into(),
            title: "1:1 with Priya".into(),
            attendees: vec![
                me(),
                attendee("Priya Shah", "priya@example.com"),
                NewAttendee {
                    response: Some("Declined".into()),
                    ..attendee("Lee Chan", "lee@example.com")
                },
            ],
        };
        apply_calendar(
            &mut c,
            id,
            Some(default),
            Some(&event),
            Some("Sam Example"),
            Some("sam@example.com"),
        )
        .unwrap();

        let m = get_meeting(&c, id).unwrap().unwrap();
        assert_eq!(m.title, "1:1 with Priya");
        assert_eq!(m.calendar_event_title.as_deref(), Some("1:1 with Priya"));
        assert_eq!(m.attendees.len(), 3);
        assert_eq!(m.other_attendee_names(), ["Priya Shah"]);
        let by_key = |key: &str| m.speakers.iter().find(|s| s.key == key).unwrap().clone();
        let others = by_key("others");
        assert_eq!(others.display_name.as_deref(), Some("Priya Shah"));
        assert_eq!(others.email.as_deref(), Some("priya@example.com"));
        assert_eq!(others.source, SpeakerSource::Calendar);
        assert_eq!(by_key("you").display_name.as_deref(), Some("Sam Example"));
    }

    #[test]
    fn several_attendees_keep_others_and_a_renamed_title_stays() {
        let mut c = conn();
        let id = create_meeting(&c, "My own title", 1, true).unwrap();
        let event = CalendarEventInfo {
            event_id: "evt-2".into(),
            title: "Weekly sync".into(),
            attendees: vec![
                me(),
                attendee("Priya Shah", "priya@example.com"),
                attendee("Lee Chan", "lee@example.com"),
            ],
        };
        apply_calendar(
            &mut c,
            id,
            Some("Meeting default"),
            Some(&event),
            None,
            Some("sam@example.com"),
        )
        .unwrap();
        let m = get_meeting(&c, id).unwrap().unwrap();
        assert_eq!(m.title, "My own title");
        assert_eq!(m.other_attendee_names(), ["Priya Shah", "Lee Chan"]);
        // No "others" name; "you" takes the name from the self attendee.
        assert!(m.speakers.iter().all(|s| s.key != "others"));
        let you = m.speakers.iter().find(|s| s.key == "you").unwrap();
        assert_eq!(you.display_name.as_deref(), Some("Sam Example"));
    }

    #[test]
    fn microphone_only_meetings_store_attendees_but_name_no_one() {
        let mut c = conn();
        let id = create_meeting(&c, "Room", 1, false).unwrap();
        let event = CalendarEventInfo {
            event_id: "evt-3".into(),
            title: "Room booking".into(),
            attendees: vec![me(), attendee("Priya Shah", "priya@example.com")],
        };
        apply_calendar(&mut c, id, None, Some(&event), Some("Sam"), None).unwrap();
        let m = get_meeting(&c, id).unwrap().unwrap();
        assert_eq!(m.attendees.len(), 2);
        assert!(m.speakers.is_empty());
    }

    #[test]
    fn single_other_needs_exactly_one() {
        assert!(single_other_attendee(&[me()]).is_none());
        let two = [attendee("A", "a@x"), attendee("B", "b@x")];
        assert!(single_other_attendee(&two).is_none());
        let one = [me(), attendee("A", "a@x")];
        assert_eq!(single_other_attendee(&one).unwrap().name, "A");
    }

    #[test]
    fn deleting_a_meeting_removes_its_people() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        insert_segment(&mut c, &said(id, 0, "hi", Some("you"))).unwrap();
        replace_attendees(&mut c, id, &[attendee("A", "a@x")]).unwrap();
        assert!(store::delete_meeting(&mut c, id).unwrap());
        assert!(list_speakers(&c, id).unwrap().is_empty());
        assert!(list_attendees(&c, id).unwrap().is_empty());
    }
}
