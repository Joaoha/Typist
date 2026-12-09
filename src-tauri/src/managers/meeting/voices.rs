//! Telling voices apart on calls: local speaker embeddings of the system
//! audio ("others") channel, clustered while the meeting runs, and voices
//! the user named remembered for later meetings.
//!
//! Flow: the meeting worker stores each system-audio segment, then hands
//! its audio (when at least [`cluster::MIN_VOICE_SAMPLES`] long) to the
//! `meeting-voices` thread ([`start`]). That thread embeds it
//! ([`embed::SpeakerEmbedder`]), places it in the meeting's voices
//! ([`cluster::VoiceClusters`]) and moves the segment to that voice's
//! speaker (`voice:<n>`, shown as "Speaker n") through [`VoiceTracker`].
//!
//! Precedence: a segment whose speaker came from live captions or was named
//! by the user is never moved, and a user-given name is never overwritten
//! (`speakers::name_speaker` refuses). When the calendar named "Others" and
//! only one voice has been heard, that voice stays on the "Others" speaker
//! rather than becoming "Speaker 1".
//!
//! Remembered voices (`voiceprints`): when the user names a speaker that has
//! a voice, the voice's centroid is stored with the name ([`remember_voice`]).
//! In later meetings a voice matching one above
//! [`cluster::REMEMBERED_VOICE_THRESHOLD`] is named after it. Voiceprints stay
//! in the local database: nothing that sends or exports a meeting reads
//! these tables.

pub mod cluster;
pub mod embed;
pub mod fbank;

use super::speakers::{assign_segment_speaker, ensure_speaker, get_speaker, name_speaker};
use super::types::{RememberedVoice, SpeakerSource, SPEAKER_KEY_VOICE_PREFIX, SPEAKER_OTHERS};
use crate::managers::history::HistoryManager;
use crate::managers::model::ModelManager;
use anyhow::Result;
use cluster::{best_match, merge_centroids, VoiceClusters, REMEMBERED_VOICE_THRESHOLD};
use embed::{SpeakerEmbedder, VOICE_MODEL_ID};
use log::{debug, info, warn};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use tauri::{AppHandle, Emitter, Manager};

/// Event carrying a [`SegmentSpeakerChange`] when a stored segment moves to
/// another speaker (a voice was recognised after the segment was shown).
pub const SEGMENT_SPEAKER_EVENT: &str = "meeting-segment-speaker";

/// Migration adding per-meeting voice centroids and remembered voices.
/// Appended last to the history DB's migration list; never edit it once
/// released.
pub const MEETING_VOICES_MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS voiceprints (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    email TEXT,
    model TEXT NOT NULL,
    centroid BLOB NOT NULL,
    samples INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS meeting_voice_clusters (
    speaker_id INTEGER PRIMARY KEY REFERENCES meeting_speakers(id) ON DELETE CASCADE,
    meeting_id INTEGER NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    model TEXT NOT NULL,
    centroid BLOB NOT NULL,
    samples INTEGER NOT NULL DEFAULT 0,
    voiceprint_id INTEGER REFERENCES voiceprints(id) ON DELETE SET NULL
);
CREATE INDEX IF NOT EXISTS idx_meeting_voice_clusters_meeting
    ON meeting_voice_clusters(meeting_id);
";

/// Payload of [`SEGMENT_SPEAKER_EVENT`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SegmentSpeakerChange {
    pub meeting_id: i64,
    pub segment_id: i64,
    pub speaker_id: i64,
}

fn encode(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn decode(bytes: &[u8]) -> Vec<f32> {
    let (chunks, _) = bytes.as_chunks::<4>();
    chunks.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

fn clean(value: Option<&str>) -> Option<String> {
    value
        .map(|v| v.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|v| !v.is_empty())
}

fn to_i64(v: u32) -> i64 {
    i64::from(v)
}

/// A meeting voice as stored: its centroid and what it is linked to.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredCluster {
    pub speaker_id: i64,
    pub meeting_id: i64,
    pub centroid: Vec<f32>,
    pub samples: u32,
    pub voiceprint_id: Option<i64>,
}

/// Store (or update) the centroid of the voice behind `speaker_id`. A
/// remembered voice already linked is kept when `voiceprint_id` is `None`.
pub fn save_cluster(
    conn: &Connection,
    speaker_id: i64,
    meeting_id: i64,
    centroid: &[f32],
    samples: u32,
    voiceprint_id: Option<i64>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO meeting_voice_clusters
             (speaker_id, meeting_id, model, centroid, samples, voiceprint_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (speaker_id) DO UPDATE SET
             centroid = excluded.centroid,
             samples = excluded.samples,
             voiceprint_id = COALESCE(excluded.voiceprint_id,
                                      meeting_voice_clusters.voiceprint_id)",
        params![
            speaker_id,
            meeting_id,
            VOICE_MODEL_ID,
            encode(centroid),
            to_i64(samples),
            voiceprint_id
        ],
    )?;
    Ok(())
}

pub fn cluster_for_speaker(conn: &Connection, speaker_id: i64) -> Result<Option<StoredCluster>> {
    Ok(conn
        .query_row(
            "SELECT speaker_id, meeting_id, centroid, samples, voiceprint_id
             FROM meeting_voice_clusters WHERE speaker_id = ?1",
            params![speaker_id],
            |row| {
                Ok(StoredCluster {
                    speaker_id: row.get(0)?,
                    meeting_id: row.get(1)?,
                    centroid: decode(&row.get::<_, Vec<u8>>(2)?),
                    samples: u32::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                    voiceprint_id: row.get(4)?,
                })
            },
        )
        .optional()?)
}

/// Remove a meeting's voices (part of deleting a meeting). Remembered
/// voices stay.
pub fn delete_for_meeting(conn: &Connection, meeting_id: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM meeting_voice_clusters WHERE meeting_id = ?1",
        params![meeting_id],
    )?;
    Ok(())
}

/// A remembered voice with its centroid, for matching.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredVoice {
    pub id: i64,
    pub name: String,
    pub email: Option<String>,
    pub centroid: Vec<f32>,
}

/// Every remembered voice made with the current model.
pub fn load_remembered(conn: &Connection) -> Result<Vec<StoredVoice>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, email, centroid FROM voiceprints WHERE model = ?1 ORDER BY id",
    )?;
    let rows = stmt.query_map(params![VOICE_MODEL_ID], |row| {
        Ok(StoredVoice {
            id: row.get(0)?,
            name: row.get(1)?,
            email: row.get(2)?,
            centroid: decode(&row.get::<_, Vec<u8>>(3)?),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Remembered voices for the settings list (no centroids).
pub fn list_remembered(conn: &Connection) -> Result<Vec<RememberedVoice>> {
    let mut stmt = conn.prepare(
        "SELECT v.id, v.name, v.email, v.created_at, v.updated_at,
                (SELECT COUNT(*) FROM meeting_voice_clusters c WHERE c.voiceprint_id = v.id)
         FROM voiceprints v ORDER BY v.name COLLATE NOCASE, v.id",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(RememberedVoice {
            id: row.get(0)?,
            name: row.get(1)?,
            email: row.get(2)?,
            created_at: row.get(3)?,
            updated_at: row.get(4)?,
            meeting_count: u32::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Forget a remembered voice. Speakers already named after it keep their
/// name. Returns whether it existed.
pub fn delete_remembered(conn: &mut Connection, id: i64) -> Result<bool> {
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE meeting_voice_clusters SET voiceprint_id = NULL WHERE voiceprint_id = ?1",
        params![id],
    )?;
    let removed = tx.execute("DELETE FROM voiceprints WHERE id = ?1", params![id])?;
    tx.commit()?;
    Ok(removed > 0)
}

/// The user named `speaker_id`: remember its voice under `name`, so later
/// meetings recognise it. A remembered voice with the same name (any case)
/// learns this voice too; otherwise a new one is stored. `name` of `None`
/// (the name was reset) only unlinks the voice. Does nothing for a speaker
/// with no voice. Returns the remembered voice's id.
pub fn remember_voice(
    conn: &Connection,
    speaker_id: i64,
    name: Option<&str>,
    email: Option<&str>,
    now: i64,
) -> Result<Option<i64>> {
    let Some(cluster) = cluster_for_speaker(conn, speaker_id)? else {
        return Ok(None);
    };
    let Some(name) = clean(name) else {
        conn.execute(
            "UPDATE meeting_voice_clusters SET voiceprint_id = NULL WHERE speaker_id = ?1",
            params![speaker_id],
        )?;
        return Ok(None);
    };
    let email = clean(email);
    if cluster.centroid.is_empty() {
        return Ok(None);
    }

    let existing = conn
        .query_row(
            "SELECT id, centroid, samples FROM voiceprints
             WHERE model = ?1 AND lower(name) = lower(?2) ORDER BY id LIMIT 1",
            params![VOICE_MODEL_ID, name],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    decode(&row.get::<_, Vec<u8>>(1)?),
                    u32::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
                ))
            },
        )
        .optional()?;

    let id = match existing {
        // This meeting's voice is already part of it: only the name and
        // email change (folding the same voice in twice would overweight it).
        Some((id, _, _)) if cluster.voiceprint_id == Some(id) => {
            conn.execute(
                "UPDATE voiceprints SET name = ?2, email = COALESCE(?3, email), updated_at = ?4
                 WHERE id = ?1",
                params![id, name, email, now],
            )?;
            id
        }
        Some((id, centroid, samples)) => {
            let merged = merge_centroids(&centroid, samples, &cluster.centroid, cluster.samples);
            conn.execute(
                "UPDATE voiceprints
                 SET name = ?2, email = COALESCE(?3, email), centroid = ?4,
                     samples = samples + ?5, updated_at = ?6
                 WHERE id = ?1",
                params![
                    id,
                    name,
                    email,
                    encode(&merged),
                    to_i64(cluster.samples),
                    now
                ],
            )?;
            id
        }
        None => {
            conn.execute(
                "INSERT INTO voiceprints
                     (name, email, model, centroid, samples, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                params![
                    name,
                    email,
                    VOICE_MODEL_ID,
                    encode(&cluster.centroid),
                    to_i64(cluster.samples),
                    now
                ],
            )?;
            conn.last_insert_rowid()
        }
    };
    conn.execute(
        "UPDATE meeting_voice_clusters SET voiceprint_id = ?2 WHERE speaker_id = ?1",
        params![speaker_id, id],
    )?;
    Ok(Some(id))
}

/// What one embedded segment changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoiceOutcome {
    /// Segments moved to another speaker: `(segment_id, speaker_id)`.
    pub moved: Vec<(i64, i64)>,
    /// A speaker was added, removed or named.
    pub people_changed: bool,
}

/// The voices of one meeting being recorded, and the speaker each maps to.
pub struct VoiceTracker {
    meeting_id: i64,
    clusters: VoiceClusters,
    /// Speaker row of each voice, by voice index.
    speakers: Vec<i64>,
    /// Remembered voice each voice was recognised as, by voice index.
    recognised: Vec<Option<i64>>,
    /// Remembered voices already given to a voice of this meeting.
    taken: HashSet<i64>,
    remembered: Vec<StoredVoice>,
}

impl VoiceTracker {
    pub fn new(meeting_id: i64, remembered: Vec<StoredVoice>) -> Self {
        Self::with_clusters(meeting_id, remembered, VoiceClusters::default())
    }

    pub fn with_clusters(
        meeting_id: i64,
        remembered: Vec<StoredVoice>,
        clusters: VoiceClusters,
    ) -> Self {
        Self {
            meeting_id,
            clusters,
            speakers: Vec::new(),
            recognised: Vec::new(),
            taken: HashSet::new(),
            remembered,
        }
    }

    /// The "others" speaker, when the calendar named it.
    fn calendar_others(&self, conn: &Connection) -> Result<Option<i64>> {
        Ok(conn
            .query_row(
                "SELECT id FROM meeting_speakers
                 WHERE meeting_id = ?1 AND key = ?2 AND source = 'calendar'
                   AND display_name IS NOT NULL",
                params![self.meeting_id, SPEAKER_OTHERS],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// While one voice has been heard and it became an unnamed
    /// "Speaker 1" before the calendar named "Others" (the calendar match
    /// runs a moment after recording starts), move it onto "Others".
    fn fold_single_voice(&mut self, conn: &Connection, outcome: &mut VoiceOutcome) -> Result<()> {
        if self.speakers.len() != 1 {
            return Ok(());
        }
        let Some(others) = self.calendar_others(conn)? else {
            return Ok(());
        };
        let current = self.speakers[0];
        if current == others {
            return Ok(());
        }
        let Some(speaker) = get_speaker(conn, current)? else {
            return Ok(());
        };
        if !speaker.key.starts_with(SPEAKER_KEY_VOICE_PREFIX)
            || speaker.source != SpeakerSource::Voice
            || speaker.display_name.is_some()
        {
            return Ok(());
        }
        let moved: Vec<i64> = {
            let mut stmt = conn.prepare(
                "SELECT id FROM meeting_segments WHERE meeting_id = ?1 AND speaker_id = ?2",
            )?;
            let rows = stmt.query_map(params![self.meeting_id, current], |row| row.get(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        conn.execute(
            "UPDATE meeting_segments SET speaker_id = ?3 WHERE meeting_id = ?1 AND speaker_id = ?2",
            params![self.meeting_id, current, others],
        )?;
        conn.execute(
            "DELETE FROM meeting_voice_clusters WHERE speaker_id = ?1",
            params![current],
        )?;
        conn.execute(
            "DELETE FROM meeting_speakers WHERE id = ?1",
            params![current],
        )?;
        self.speakers[0] = others;
        outcome
            .moved
            .extend(moved.into_iter().map(|id| (id, others)));
        outcome.people_changed = true;
        Ok(())
    }

    /// Name voice `index` after a remembered voice it matches. A voice on
    /// "Others" (named by the calendar) keeps that name and is only linked
    /// when the names agree.
    fn recognise(
        &mut self,
        conn: &Connection,
        index: usize,
        outcome: &mut VoiceOutcome,
    ) -> Result<()> {
        if self.recognised[index].is_some() || self.remembered.is_empty() {
            return Ok(());
        }
        let Some(centroid) = self.clusters.centroid(index) else {
            return Ok(());
        };
        let candidates: Vec<(i64, Vec<f32>)> = self
            .remembered
            .iter()
            .map(|v| (v.id, v.centroid.clone()))
            .collect();
        let Some((id, score)) = best_match(
            &centroid,
            &candidates,
            REMEMBERED_VOICE_THRESHOLD,
            &self.taken,
        ) else {
            return Ok(());
        };
        let Some(voice) = self.remembered.iter().find(|v| v.id == id).cloned() else {
            return Ok(());
        };
        let speaker_id = self.speakers[index];
        let Some(speaker) = get_speaker(conn, speaker_id)? else {
            return Ok(());
        };
        let accepted = if speaker.key.starts_with(SPEAKER_KEY_VOICE_PREFIX) {
            let named = name_speaker(
                conn,
                speaker_id,
                Some(voice.name.as_str()),
                voice.email.as_deref(),
                SpeakerSource::Voice,
            )?;
            outcome.people_changed |= named;
            // Refused only when the user already named this speaker.
            named || speaker.source == SpeakerSource::Voice
        } else {
            speaker
                .display_name
                .as_deref()
                .is_some_and(|n| n.trim().eq_ignore_ascii_case(voice.name.trim()))
        };
        if accepted {
            debug!(
                "Meeting {} voice {} recognised as a remembered voice ({:.2})",
                self.meeting_id,
                index + 1,
                score
            );
            self.recognised[index] = Some(id);
            self.taken.insert(id);
        }
        Ok(())
    }

    /// Place the voice of stored segment `segment_id` and move the segment
    /// to that voice's speaker. Segments attributed by live captions or by
    /// the user are left alone.
    pub fn observe(
        &mut self,
        conn: &Connection,
        segment_id: i64,
        embedding: &[f32],
    ) -> Result<VoiceOutcome> {
        let mut outcome = VoiceOutcome::default();
        let current = conn
            .query_row(
                "SELECT s.meeting_id, s.speaker_id, sp.source
                 FROM meeting_segments s
                 LEFT JOIN meeting_speakers sp ON sp.id = s.speaker_id
                 WHERE s.id = ?1",
                params![segment_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((meeting_id, current_speaker, source)) = current else {
            return Ok(outcome);
        };
        if meeting_id != self.meeting_id {
            return Ok(outcome);
        }
        if let Some(source) = source.as_deref().map(SpeakerSource::parse) {
            if matches!(source, SpeakerSource::Captions | SpeakerSource::User) {
                return Ok(outcome);
            }
        }

        let Some(placement) = self.clusters.assign(embedding) else {
            return Ok(outcome);
        };
        let index = placement.index;
        if placement.created {
            let speaker = match (index, self.calendar_others(conn)?) {
                (0, Some(others)) => others,
                _ => ensure_speaker(
                    conn,
                    self.meeting_id,
                    &format!("{SPEAKER_KEY_VOICE_PREFIX}{}", index + 1),
                )?,
            };
            self.speakers.push(speaker);
            self.recognised.push(None);
            outcome.people_changed = true;
        }
        self.fold_single_voice(conn, &mut outcome)?;
        self.recognise(conn, index, &mut outcome)?;

        let speaker = self.speakers[index];
        if let Some(centroid) = self.clusters.centroid(index) {
            save_cluster(
                conn,
                speaker,
                self.meeting_id,
                &centroid,
                self.clusters.count(index),
                self.recognised[index],
            )?;
        }
        let already_moved = outcome.moved.iter().any(|(s, _)| *s == segment_id);
        if current_speaker != Some(speaker) && !already_moved {
            assign_segment_speaker(conn, segment_id, speaker)?;
            outcome.moved.push((segment_id, speaker));
        }
        Ok(outcome)
    }
}

/// A stored system-audio segment and the audio it was transcribed from.
pub struct VoiceJob {
    pub segment_id: i64,
    pub samples: Vec<f32>,
}

/// Start the `meeting-voices` thread for `meeting_id` when the voice model
/// is downloaded. It ends once the returned sender is dropped and its queue
/// is drained.
pub fn start(app: &AppHandle, meeting_id: i64) -> Option<(mpsc::Sender<VoiceJob>, JoinHandle<()>)> {
    let path = match app
        .state::<Arc<ModelManager>>()
        .get_model_path(VOICE_MODEL_ID)
    {
        Ok(path) => path,
        Err(e) => {
            warn!("Telling voices apart is on, but the voice model is not ready: {e}");
            return None;
        }
    };
    let (tx, rx) = mpsc::channel::<VoiceJob>();
    let app = app.clone();
    let handle = std::thread::Builder::new()
        .name("meeting-voices".into())
        .spawn(move || run(app, meeting_id, &path, rx))
        .map_err(|e| warn!("Failed to start the meeting voice thread: {e}"))
        .ok()?;
    Some((tx, handle))
}

fn run(app: AppHandle, meeting_id: i64, path: &std::path::Path, rx: mpsc::Receiver<VoiceJob>) {
    let mut embedder = match SpeakerEmbedder::load(path) {
        Ok(e) => e,
        Err(e) => {
            warn!("Meeting {meeting_id}: {e}; voices will not be told apart");
            // Drain so the worker's sends never fail loudly.
            for _ in rx {}
            return;
        }
    };
    let hm = app.state::<Arc<HistoryManager>>().inner().clone();
    let remembered = hm
        .open_connection()
        .and_then(|conn| load_remembered(&conn))
        .unwrap_or_else(|e| {
            warn!("Could not read remembered voices: {e}");
            Vec::new()
        });
    info!(
        "Meeting {meeting_id}: telling voices apart ({} remembered)",
        remembered.len()
    );
    let mut tracker = VoiceTracker::new(meeting_id, remembered);

    for job in rx {
        let embedding = match embedder.embed(&job.samples) {
            Ok(e) => e,
            Err(e) => {
                debug!("Meeting {meeting_id} segment {}: {e}", job.segment_id);
                continue;
            }
        };
        let outcome = hm
            .open_connection()
            .and_then(|conn| tracker.observe(&conn, job.segment_id, &embedding));
        let outcome = match outcome {
            Ok(o) => o,
            Err(e) => {
                warn!("Meeting {meeting_id} segment {}: {e}", job.segment_id);
                continue;
            }
        };
        if outcome.people_changed {
            match hm
                .open_connection()
                .and_then(|conn| super::speakers::people(&conn, meeting_id))
            {
                Ok(people) => super::emit_people(&app, &people),
                Err(e) => warn!("Could not read meeting {meeting_id} people: {e}"),
            }
        }
        for (segment_id, speaker_id) in outcome.moved {
            let change = SegmentSpeakerChange {
                meeting_id,
                segment_id,
                speaker_id,
            };
            if let Err(e) = app.emit(SEGMENT_SPEAKER_EVENT, &change) {
                warn!("Failed to emit {}: {}", SEGMENT_SPEAKER_EVENT, e);
            }
        }
    }
    debug!("Meeting {meeting_id} voice thread finished");
}

#[cfg(test)]
mod tests {
    use super::cluster::tests::{jitter, voice};
    use super::*;
    use crate::managers::meeting::speakers::{
        self, apply_calendar, list_speakers, rename_speaker, CalendarEventInfo, NewAttendee,
    };
    use crate::managers::meeting::store::{self, create_meeting, insert_segment};
    use crate::managers::meeting::types::MeetingSegment;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        for m in [
            store::MEETINGS_MIGRATION,
            super::super::assets::MEETING_ASSETS_MIGRATION,
            super::super::notes::MEETING_NOTES_MIGRATION,
            super::super::assets::MEETING_ASSET_TITLE_MIGRATION,
            store::MEETING_SEGMENT_SPEAKER_MIGRATION,
            speakers::MEETING_SPEAKERS_MIGRATION,
            MEETING_VOICES_MIGRATION,
        ] {
            conn.execute_batch(m).expect("migrate");
        }
        conn
    }

    fn others_said(c: &mut Connection, meeting_id: i64, start_ms: u64) -> i64 {
        insert_segment(
            c,
            &MeetingSegment {
                id: 0,
                meeting_id,
                start_ms,
                end_ms: start_ms + 2_000,
                text: format!("at {start_ms}"),
                speaker: Some(SPEAKER_OTHERS.to_string()),
                speaker_id: None,
            },
        )
        .unwrap()
        .id
    }

    fn label_of(c: &Connection, meeting_id: i64, segment_id: i64) -> String {
        let m = store::get_meeting(c, meeting_id).unwrap().unwrap();
        let s = m.segments.iter().find(|s| s.id == segment_id).unwrap();
        m.speaker_label_for(s).unwrap()
    }

    fn calendar_with(c: &mut Connection, id: i64, other: &str) {
        let event = CalendarEventInfo {
            event_id: "evt".into(),
            title: "1:1".into(),
            attendees: vec![NewAttendee {
                name: other.to_string(),
                email: Some(format!("{}@example.com", other.to_lowercase())),
                is_organizer: false,
                response: Some("accepted".into()),
                is_self: false,
            }],
        };
        apply_calendar(c, id, None, Some(&event), None, None).unwrap();
    }

    #[test]
    fn two_voices_become_two_speakers() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        let (a, b) = (voice(1, 512), voice(2, 512));
        let mut t = VoiceTracker::new(id, Vec::new());

        let s1 = others_said(&mut c, id, 0);
        let o1 = t.observe(&c, s1, &jitter(&a, 1, 0.3)).unwrap();
        assert!(o1.people_changed);
        let s2 = others_said(&mut c, id, 2_000);
        let o2 = t.observe(&c, s2, &jitter(&b, 2, 0.3)).unwrap();
        assert!(o2.people_changed);
        let s3 = others_said(&mut c, id, 4_000);
        let o3 = t.observe(&c, s3, &jitter(&a, 3, 0.3)).unwrap();
        assert!(!o3.people_changed);
        assert_eq!(o3.moved.len(), 1);

        assert_eq!(label_of(&c, id, s1), "Speaker 1");
        assert_eq!(label_of(&c, id, s2), "Speaker 2");
        assert_eq!(label_of(&c, id, s3), "Speaker 1");
        let keys: Vec<_> = list_speakers(&c, id)
            .unwrap()
            .into_iter()
            .map(|s| s.key)
            .collect();
        assert_eq!(keys, ["others", "voice:1", "voice:2"]);
        // Each voice's centroid is stored for later naming.
        let v1 = &list_speakers(&c, id).unwrap()[1];
        assert_eq!(cluster_for_speaker(&c, v1.id).unwrap().unwrap().samples, 2);
    }

    #[test]
    fn captions_and_user_names_win_over_voices() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        let mut t = VoiceTracker::new(id, Vec::new());

        // Live captions attributed this segment: voices leave it alone.
        let captioned = others_said(&mut c, id, 0);
        let lee = ensure_speaker(&c, id, "caption:Lee").unwrap();
        assign_segment_speaker(&c, captioned, lee).unwrap();
        let o = t.observe(&c, captioned, &voice(1, 512)).unwrap();
        assert_eq!(o, VoiceOutcome::default());
        assert_eq!(label_of(&c, id, captioned), "Lee");
        assert!(t.clusters.is_empty());

        // A voice speaker the user named keeps the name, and its later
        // segments still join it.
        let first = others_said(&mut c, id, 2_000);
        t.observe(&c, first, &jitter(&voice(5, 512), 1, 0.3))
            .unwrap();
        let v1 = ensure_speaker(&c, id, "voice:1").unwrap();
        rename_speaker(&c, v1, Some("Priya"), None).unwrap();
        let later = others_said(&mut c, id, 4_000);
        t.observe(&c, later, &jitter(&voice(5, 512), 2, 0.3))
            .unwrap();
        assert_eq!(label_of(&c, id, later), "Priya");

        // A segment already on a user-named speaker is not moved.
        let pinned = others_said(&mut c, id, 6_000);
        assign_segment_speaker(&c, pinned, v1).unwrap();
        let o = t.observe(&c, pinned, &voice(9, 512)).unwrap();
        assert!(o.moved.is_empty());
        assert_eq!(label_of(&c, id, pinned), "Priya");
        // Automatic sources cannot rename it either.
        assert!(!name_speaker(&c, v1, Some("Bot"), None, SpeakerSource::Voice).unwrap());
    }

    #[test]
    fn one_voice_keeps_the_calendar_name_of_others() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        calendar_with(&mut c, id, "Priya");
        let mut t = VoiceTracker::new(id, Vec::new());
        let a = voice(1, 512);

        let s1 = others_said(&mut c, id, 0);
        let o = t.observe(&c, s1, &jitter(&a, 1, 0.3)).unwrap();
        assert!(o.moved.is_empty(), "already on Others");
        assert_eq!(label_of(&c, id, s1), "Priya");
        assert!(list_speakers(&c, id)
            .unwrap()
            .iter()
            .all(|s| !s.key.starts_with("voice:")));

        // A second voice is a new speaker; the first stays Priya.
        let s2 = others_said(&mut c, id, 2_000);
        t.observe(&c, s2, &jitter(&voice(2, 512), 2, 0.3)).unwrap();
        assert_eq!(label_of(&c, id, s2), "Speaker 2");
        let s3 = others_said(&mut c, id, 4_000);
        t.observe(&c, s3, &jitter(&a, 3, 0.3)).unwrap();
        assert_eq!(label_of(&c, id, s3), "Priya");
    }

    #[test]
    fn a_late_calendar_match_folds_speaker_one_into_others() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        let mut t = VoiceTracker::new(id, Vec::new());
        let a = voice(1, 512);
        let s1 = others_said(&mut c, id, 0);
        t.observe(&c, s1, &jitter(&a, 1, 0.3)).unwrap();
        assert_eq!(label_of(&c, id, s1), "Speaker 1");

        calendar_with(&mut c, id, "Priya");
        let s2 = others_said(&mut c, id, 2_000);
        let o = t.observe(&c, s2, &jitter(&a, 2, 0.3)).unwrap();
        assert!(o.people_changed);
        assert!(o.moved.contains(&(s1, t.speakers[0])));
        assert_eq!(label_of(&c, id, s1), "Priya");
        assert_eq!(label_of(&c, id, s2), "Priya");
        assert!(list_speakers(&c, id)
            .unwrap()
            .iter()
            .all(|s| s.key != "voice:1"));
    }

    #[test]
    fn a_named_voice_is_recognised_in_a_later_meeting() {
        let mut c = conn();
        let priya = voice(11, 512);
        let lee = voice(12, 512);

        // Meeting one: two voices; the user names the first.
        let first = create_meeting(&c, "One", 1, true).unwrap();
        let mut t = VoiceTracker::new(first, load_remembered(&c).unwrap());
        for (i, v) in [&priya, &lee, &priya].into_iter().enumerate() {
            let s = others_said(&mut c, first, i as u64 * 2_000);
            t.observe(&c, s, &jitter(v, i as u64, 0.3)).unwrap();
        }
        let v1 = ensure_speaker(&c, first, "voice:1").unwrap();
        rename_speaker(&c, v1, Some("Priya Shah"), Some("priya@example.com")).unwrap();
        let remembered = remember_voice(&c, v1, Some("Priya Shah"), Some("priya@example.com"), 100)
            .unwrap()
            .expect("stored");
        // A speaker with no voice is not remembered.
        let others = ensure_speaker(&c, first, SPEAKER_OTHERS).unwrap();
        assert!(remember_voice(&c, others, Some("X"), None, 100)
            .unwrap()
            .is_none());
        let listed = list_remembered(&c).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Priya Shah");
        assert_eq!(listed[0].meeting_count, 1);

        // Meeting two: Priya's voice is named straight away, Lee's is not.
        let second = create_meeting(&c, "Two", 2, true).unwrap();
        let mut t = VoiceTracker::new(second, load_remembered(&c).unwrap());
        let s1 = others_said(&mut c, second, 0);
        let o = t.observe(&c, s1, &jitter(&lee, 7, 0.3)).unwrap();
        assert!(o.people_changed);
        let s2 = others_said(&mut c, second, 2_000);
        t.observe(&c, s2, &jitter(&priya, 8, 0.3)).unwrap();
        assert_eq!(label_of(&c, second, s1), "Speaker 1");
        assert_eq!(label_of(&c, second, s2), "Priya Shah");
        let named = list_speakers(&c, second)
            .unwrap()
            .into_iter()
            .find(|s| s.key == "voice:2")
            .unwrap();
        assert_eq!(named.source, SpeakerSource::Voice);
        assert_eq!(named.email.as_deref(), Some("priya@example.com"));

        // Naming the same person again in meeting two folds the voice into
        // the same remembered voice instead of adding another.
        assert_eq!(
            remember_voice(&c, named.id, Some("priya shah"), None, 200).unwrap(),
            Some(remembered)
        );
        assert_eq!(list_remembered(&c).unwrap().len(), 1);

        // Forgetting it keeps the names already given.
        assert!(delete_remembered(&mut c, remembered).unwrap());
        assert!(list_remembered(&c).unwrap().is_empty());
        assert_eq!(label_of(&c, second, s2), "Priya Shah");
    }

    #[test]
    fn a_weak_match_is_not_named() {
        let mut c = conn();
        let known = normalise_or_panic(&voice(21, 512));
        let other = normalise_or_panic(&voice(22, 512));
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        let stored = vec![StoredVoice {
            id: 1,
            name: "Priya".into(),
            email: None,
            centroid: known.clone(),
        }];
        let mut t = VoiceTracker::new(id, stored);
        // cos ≈ 0.58: the same voice for clustering, too weak to be named.
        let weak: Vec<f32> = known.iter().zip(&other).map(|(k, o)| k + 1.4 * o).collect();
        let s = others_said(&mut c, id, 0);
        t.observe(&c, s, &weak).unwrap();
        assert_eq!(label_of(&c, id, s), "Speaker 1");
    }

    fn normalise_or_panic(v: &[f32]) -> Vec<f32> {
        cluster::normalise(v).unwrap()
    }

    #[test]
    fn deleting_a_meeting_removes_its_voices_but_not_remembered_ones() {
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        let mut t = VoiceTracker::new(id, Vec::new());
        let s = others_said(&mut c, id, 0);
        t.observe(&c, s, &voice(1, 512)).unwrap();
        let v1 = ensure_speaker(&c, id, "voice:1").unwrap();
        remember_voice(&c, v1, Some("Lee"), None, 1).unwrap();
        assert!(store::delete_meeting(&mut c, id).unwrap());
        assert!(cluster_for_speaker(&c, v1).unwrap().is_none());
        let left = list_remembered(&c).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].meeting_count, 0);
    }

    #[test]
    fn voiceprints_are_not_part_of_a_meeting() {
        // Sends to Agent System and exports are built from the meeting
        // detail: it carries speaker names, never voice data.
        let mut c = conn();
        let id = create_meeting(&c, "Call", 1, true).unwrap();
        let mut t = VoiceTracker::new(id, Vec::new());
        let s = others_said(&mut c, id, 0);
        t.observe(&c, s, &voice(1, 512)).unwrap();
        let v1 = ensure_speaker(&c, id, "voice:1").unwrap();
        rename_speaker(&c, v1, Some("Lee"), None).unwrap();
        remember_voice(&c, v1, Some("Lee"), None, 1).unwrap();
        let detail = store::get_meeting(&c, id).unwrap().unwrap();
        let json = serde_json::to_string(&detail).unwrap();
        assert!(json.contains("Lee"));
        assert!(!json.contains("centroid") && !json.contains("voiceprint"));
    }

    #[test]
    fn centroids_survive_the_round_trip() {
        let v = vec![0.25f32, -1.5, 3.0e-7, f32::MAX];
        assert_eq!(decode(&encode(&v)), v);
    }
}
