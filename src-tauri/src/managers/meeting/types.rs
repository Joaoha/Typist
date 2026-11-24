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
