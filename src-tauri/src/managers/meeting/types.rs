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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct MeetingSegment {
    pub meeting_id: i64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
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
    /// Absolute path of the asset file.
    pub file_path: String,
    /// MIME type of the file, e.g. `image/png`.
    pub mime: String,
    pub caption: Option<String>,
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

// What a meeting screenshot captures: the whole monitor the active window
// is on (or the primary monitor), or only the active window of another app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MeetingScreenshotTarget {
    #[default]
    Screen,
    ActiveWindow,
}
