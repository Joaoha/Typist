//! Types shared with the frontend (exported through tauri-specta). Field
//! names are part of the meeting-mode command contract: keep them snake_case
//! and do not add `rename_all`.

use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum MeetingState {
    Idle,
    Recording,
    Finalising,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingStatus {
    pub state: MeetingState,
    pub meeting_id: Option<i64>,
    /// Unix seconds.
    pub started_at: Option<i64>,
    pub elapsed_secs: u64,
    pub system_audio: bool,
    pub segments_transcribed: u32,
}

impl MeetingStatus {
    pub fn idle() -> Self {
        Self {
            state: MeetingState::Idle,
            meeting_id: None,
            started_at: None,
            elapsed_secs: 0,
            system_audio: false,
            segments_transcribed: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingSummary {
    pub id: i64,
    pub title: String,
    pub started_at: i64,
    pub duration_secs: u64,
    pub preview: String,
    pub has_summary: bool,
    /// Notes the user typed in this meeting.
    pub note_count: u32,
    /// Screenshots captured in this meeting.
    pub screenshot_count: u32,
}

/// [`MeetingSegment::speaker`] of what the microphone picked up when the
/// meeting also recorded system audio: the user. Also the
/// [`MeetingSpeaker::key`] of the user's speaker row.
pub const SPEAKER_YOU: &str = "you";
/// [`MeetingSegment::speaker`] of the system audio: the other people on the
/// call. Also the [`MeetingSpeaker::key`] of their shared speaker row.
pub const SPEAKER_OTHERS: &str = "others";
/// Key prefix of a speaker named by Teams live captions (`caption:<name>`).
pub const SPEAKER_KEY_CAPTION_PREFIX: &str = "caption:";
/// Key prefix of a speaker found by local voice clustering (`voice:<n>`).
pub const SPEAKER_KEY_VOICE_PREFIX: &str = "voice:";

/// Where a [`MeetingSpeaker`]'s name came from. Stored as the lowercase
/// string in `meeting_speakers.source`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum SpeakerSource {
    /// The user's own microphone (`you`); named from the paired account.
    #[serde(rename = "self")]
    SelfMic,
    /// Everyone heard through system audio (`others`), not yet named.
    System,
    /// Named from the matched calendar event's attendees.
    Calendar,
    /// Named by the user. Automatic sources never overwrite this.
    User,
    /// Named from Teams live captions.
    Captions,
    /// Found by local voice clustering.
    Voice,
}

impl SpeakerSource {
    pub fn as_str(self) -> &'static str {
        match self {
            SpeakerSource::SelfMic => "self",
            SpeakerSource::System => "system",
            SpeakerSource::Calendar => "calendar",
            SpeakerSource::User => "user",
            SpeakerSource::Captions => "captions",
            SpeakerSource::Voice => "voice",
        }
    }

    /// Unknown strings (written by a newer build) read as `System`.
    pub fn parse(value: &str) -> Self {
        match value {
            "self" => SpeakerSource::SelfMic,
            "calendar" => SpeakerSource::Calendar,
            "user" => SpeakerSource::User,
            "captions" => SpeakerSource::Captions,
            "voice" => SpeakerSource::Voice,
            _ => SpeakerSource::System,
        }
    }
}

/// One voice (or group of voices) in a meeting. Segments point at a speaker
/// through [`MeetingSegment::speaker_id`], so renaming a speaker renames
/// every segment it said, and a segment can be moved to another speaker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingSpeaker {
    pub id: i64,
    pub meeting_id: i64,
    /// Unique within the meeting: `you`, `others`, `caption:<name>`,
    /// `voice:<n>`.
    pub key: String,
    /// The name to show. `null` when no name is known: the UI then shows
    /// the default label for the key ("You", "Others", "Speaker n").
    pub display_name: Option<String>,
    pub source: SpeakerSource,
    pub email: Option<String>,
}

impl MeetingSpeaker {
    /// How this speaker reads in exported text: the name when one is set,
    /// else the English default for its key.
    pub fn label(&self) -> Option<String> {
        self.display_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .or_else(|| default_speaker_label(&self.key))
    }
}

/// A person invited to the calendar event matched to a meeting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingAttendee {
    pub id: i64,
    pub meeting_id: i64,
    pub name: String,
    pub email: Option<String>,
    pub is_organizer: bool,
    /// The invitation response as the calendar reports it (`accepted`,
    /// `declined`, `tentative`, `none`), when known.
    pub response: Option<String>,
    /// This is the user (matched on the paired account's email).
    pub is_self: bool,
}

impl MeetingAttendee {
    pub fn declined(&self) -> bool {
        self.response
            .as_deref()
            .is_some_and(|r| r.trim().eq_ignore_ascii_case("declined"))
    }
}

/// The people side of a meeting: its speakers, and the calendar event and
/// attendees it was matched to. Sent with the `meeting-people-changed`
/// event whenever any of it changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingPeople {
    pub meeting_id: i64,
    /// The meeting's title as stored now (a calendar match can set it).
    pub title: String,
    /// Title of the matched calendar event, when one was matched.
    pub calendar_event_title: Option<String>,
    pub speakers: Vec<MeetingSpeaker>,
    pub attendees: Vec<MeetingAttendee>,
}

/// A voice the user named, remembered so later meetings can name it
/// automatically. Its voiceprint (the voice's embedding centroid) stays in
/// the local database and is never sent or exported.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct RememberedVoice {
    pub id: i64,
    pub name: String,
    pub email: Option<String>,
    /// Unix seconds.
    pub created_at: i64,
    /// Unix seconds.
    pub updated_at: i64,
    /// Meetings whose voices are linked to it.
    pub meeting_count: u32,
}

/// The English label of a speaker key with no name: `You`, `Others`, the
/// caption name, or `Speaker n`. `None` for an unknown key.
pub fn default_speaker_label(key: &str) -> Option<String> {
    match key {
        SPEAKER_YOU => Some("You".to_string()),
        SPEAKER_OTHERS => Some("Others".to_string()),
        _ => {
            if let Some(name) = key.strip_prefix(SPEAKER_KEY_CAPTION_PREFIX) {
                let name = name.trim();
                return (!name.is_empty()).then(|| name.to_string());
            }
            let n = key.strip_prefix(SPEAKER_KEY_VOICE_PREFIX)?;
            Some(format!("Speaker {}", n.trim()))
        }
    }
}

/// How a capture channel reads in exported text when no speaker row is
/// known. `None` when the channel is unset or unknown.
pub fn speaker_label(speaker: Option<&str>) -> Option<&'static str> {
    match speaker? {
        SPEAKER_YOU => Some("You"),
        SPEAKER_OTHERS => Some("Others"),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingSegment {
    /// Row id (0 for a segment that is not stored yet).
    pub id: i64,
    pub meeting_id: i64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// The capture channel: [`SPEAKER_YOU`] (microphone) or
    /// [`SPEAKER_OTHERS`] (system audio). Never changes after capture. Unset
    /// for microphone-only meetings, where one microphone hears everyone in
    /// the room, and for meetings recorded before this was tracked.
    pub speaker: Option<String>,
    /// Who said it: a [`MeetingSpeaker`] of this meeting. Starts as the
    /// channel's speaker and may be reassigned (captions, voice clustering).
    pub speaker_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingDetail {
    pub id: i64,
    pub title: String,
    pub started_at: i64,
    pub duration_secs: u64,
    pub system_audio: bool,
    pub segments: Vec<MeetingSegment>,
    pub summary: Option<String>,
    /// Title of the matched calendar event, when one was matched.
    pub calendar_event_title: Option<String>,
    pub speakers: Vec<MeetingSpeaker>,
    pub attendees: Vec<MeetingAttendee>,
}

impl MeetingDetail {
    /// How `segment`'s speaker reads in exported text: its speaker's name or
    /// default label, else the label of its capture channel.
    pub fn speaker_label_for(&self, segment: &MeetingSegment) -> Option<String> {
        segment
            .speaker_id
            .and_then(|id| self.speakers.iter().find(|s| s.id == id))
            .and_then(MeetingSpeaker::label)
            .or_else(|| speaker_label(segment.speaker.as_deref()).map(str::to_string))
    }

    /// Names of the attendees other than the user who did not decline.
    pub fn other_attendee_names(&self) -> Vec<String> {
        other_attendee_names(&self.attendees)
    }

    /// Names of everyone invited who did not decline, the user included:
    /// the attendee list of exports and sends.
    pub fn attendee_names(&self) -> Vec<String> {
        self.attendees
            .iter()
            .filter(|a| !a.declined())
            .map(|a| a.name.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect()
    }
}

/// Names of `attendees` other than the user who did not decline, in stored
/// order.
pub fn other_attendee_names(attendees: &[MeetingAttendee]) -> Vec<String> {
    attendees
        .iter()
        .filter(|a| !a.is_self && !a.declined())
        .map(|a| a.name.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect()
}

/// A file captured during a meeting (currently only screenshots), stored in
/// the meeting's directory beside its other files. Shared with the Agent
/// System send path, which attaches these as transcript images.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingAsset {
    pub id: i64,
    pub meeting_id: i64,
    /// Asset kind. Always `"screenshot"` for now.
    pub kind: String,
    /// Absolute path of the asset file: the annotated image when the
    /// screenshot has annotations, else the image as it was captured.
    pub file_path: String,
    /// MIME type of the file, e.g. `image/png`.
    pub mime: String,
    /// A short line that says what the screenshot shows.
    pub title: Option<String>,
    /// An optional longer description.
    pub caption: Option<String>,
    /// Whether the screenshot has annotations drawn on it.
    pub annotated: bool,
    /// Time from the start of the meeting to the capture, in seconds.
    pub offset_seconds: f64,
    /// Unix seconds.
    pub created_at: i64,
}

/// A [`MeetingAsset`] together with its file contents.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingAssetData {
    pub asset: MeetingAsset,
    /// The file's bytes, standard base64 with padding.
    pub data_base64: String,
}

/// A note the user typed during or after a meeting. It sits in the meeting's
/// timeline at its offset, between transcript segments and screenshots.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingNote {
    pub id: i64,
    pub meeting_id: i64,
    pub text: String,
    /// Time from the start of the meeting to the note, in seconds.
    pub offset_seconds: f64,
    /// Unix seconds.
    pub created_at: i64,
    /// Unix seconds.
    pub updated_at: i64,
}

// What a meeting screenshot captures: a region the user drags out on a
// frozen frame of the screen, the whole monitor the active window is on (or
// the primary monitor), or only the active window of another app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MeetingScreenshotTarget {
    #[default]
    Region,
    Screen,
    ActiveWindow,
}

/// The frozen frame the snip overlay shows while the user picks a region.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct SnipFrame {
    /// Identifies this snip; passed back to `finish_snip` or `cancel_snip`.
    pub session_id: u32,
    /// Size of the frame in image pixels.
    pub width: u32,
    pub height: u32,
    /// The frame as a PNG, standard base64 with padding.
    pub data_base64: String,
}

/// The rectangle dragged in the snip overlay, in the CSS pixels of the
/// displayed frame, with the size the frame was displayed at. The backend
/// scales it to image pixels, so the display scale never matters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct SnipSelection {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub view_width: f64,
    pub view_height: f64,
}

/// What the screenshot editor opens: the screenshot as it was captured, and
/// the annotations drawn on it so far.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct ScreenshotEditorData {
    pub asset: MeetingAsset,
    /// The original image's bytes, standard base64 with padding.
    pub original_base64: String,
    /// Size of the original in image pixels.
    pub width: u32,
    pub height: u32,
    /// The stored annotations as JSON (coordinates in image pixels).
    pub annotations: Option<String>,
    /// True when the editor opened straight after the capture.
    pub fresh: bool,
}
