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
/// meeting also recorded system audio: the user.
pub const SPEAKER_YOU: &str = "you";
/// [`MeetingSegment::speaker`] of the system audio: the other people on the
/// call.
pub const SPEAKER_OTHERS: &str = "others";

/// How a stored speaker reads in exported text (Markdown, summaries, Agent
/// System). `None` when the speaker is unset or unknown.
pub fn speaker_label(speaker: Option<&str>) -> Option<&'static str> {
    match speaker? {
        SPEAKER_YOU => Some("You"),
        SPEAKER_OTHERS => Some("Others"),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingSegment {
    pub meeting_id: i64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// Who spoke: [`SPEAKER_YOU`] (microphone) or [`SPEAKER_OTHERS`] (system
    /// audio). Unset for microphone-only meetings, where one microphone
    /// hears everyone in the room, and for meetings recorded before this
    /// was tracked.
    pub speaker: Option<String>,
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
