//! The after-meeting send prompt: when a meeting recording stops, offer to
//! send it to an Agent System project.
//!
//! This module only ever *asks*. It records which meeting the prompt is for
//! and tells the UI; nothing is sent until the user picks a project and the
//! UI calls `agent_system_send`, which makes every check of a normal send.
//! The prompt lives in memory only, so it never outlasts the app.

use super::types::{AgentSystemAfterMeeting, AgentSystemSendPrompt};
use crate::managers::history::HistoryManager;
use crate::managers::meeting::{assets, notes, store};
use crate::security::managed_policy;
use rusqlite::Connection;
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{AppHandle, Emitter, Manager};

/// Event carrying an [`AgentSystemSendPrompt`] when a stopped meeting is
/// offered for sending.
pub const SEND_PROMPT_EVENT: &str = "agent-system-send-prompt";

/// Everything that decides whether a stopped meeting is offered for sending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PromptConditions {
    /// The saved meeting has transcript text.
    pub has_transcript: bool,
    /// This device is paired with the current server.
    pub paired: bool,
    /// The managed offline-only policy forbids the connector.
    pub blocked_by_policy: bool,
    /// The user's `agent_system_after_meeting` setting.
    pub mode: AgentSystemAfterMeeting,
}

impl PromptConditions {
    /// True only when every condition holds; anything else means no prompt.
    pub fn should_prompt(self) -> bool {
        self.has_transcript
            && self.paired
            && !self.blocked_by_policy
            && self.mode == AgentSystemAfterMeeting::Ask
    }
}

/// The one prompt waiting for the user's answer. A newer meeting replaces
/// an older one that was never answered.
pub struct PendingPrompt(Mutex<Option<AgentSystemSendPrompt>>);

impl PendingPrompt {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn slot(&self) -> MutexGuard<'_, Option<AgentSystemSendPrompt>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Record `prompt` as pending if the conditions allow it. Returns
    /// whether it was recorded.
    pub fn offer(&self, conditions: PromptConditions, prompt: AgentSystemSendPrompt) -> bool {
        if !conditions.should_prompt() {
            return false;
        }
        *self.slot() = Some(prompt);
        true
    }

    pub fn get(&self) -> Option<AgentSystemSendPrompt> {
        self.slot().clone()
    }

    /// Clear the prompt if it is for `meeting_id` (the meeting was sent,
    /// dismissed or deleted). A prompt for another meeting is left alone.
    pub fn clear_for(&self, meeting_id: i64) -> bool {
        let mut slot = self.slot();
        if slot.as_ref().is_some_and(|p| p.meeting_id == meeting_id) {
            *slot = None;
            return true;
        }
        false
    }

    pub fn clear(&self) {
        *self.slot() = None;
    }
}

static PENDING: PendingPrompt = PendingPrompt::new();

/// The app's pending prompt.
pub fn pending() -> &'static PendingPrompt {
    &PENDING
}

/// Clear the pending prompt if it is for `meeting_id`.
pub fn clear_for_meeting(meeting_id: i64) {
    PENDING.clear_for(meeting_id);
}

/// The prompt payload for a meeting, and whether the meeting has any
/// transcript text. `None` when the meeting does not exist.
pub fn describe_meeting(
    conn: &Connection,
    meeting_id: i64,
) -> anyhow::Result<Option<(AgentSystemSendPrompt, bool)>> {
    let Some(meeting) = store::get_meeting(conn, meeting_id)? else {
        return Ok(None);
    };
    let has_transcript = !store::transcript_text(&meeting.segments).is_empty();
    let screenshots = assets::list_assets(conn, meeting_id)?
        .iter()
        .filter(|row| row.kind == assets::KIND_SCREENSHOT)
        .count();
    let prompt = AgentSystemSendPrompt {
        meeting_id,
        title: meeting.title,
        duration_secs: meeting.duration_secs,
        note_count: notes::count_notes(conn, meeting_id)?,
        screenshot_count: u32::try_from(screenshots).unwrap_or(u32::MAX),
    };
    Ok(Some((prompt, has_transcript)))
}

/// True while the connector may be used and the user wants to be asked.
/// Checked again whenever the pending prompt is read, so a prompt recorded
/// before the device was unpaired (or the policy changed) is not shown.
pub fn still_wanted(app: &AppHandle) -> bool {
    PromptConditions {
        has_transcript: true,
        paired: super::commands::is_paired(app),
        blocked_by_policy: managed_policy::current().disable_external_processing,
        mode: crate::settings::get_settings(app).agent_system_after_meeting,
    }
    .should_prompt()
}

/// Called once a meeting recording has stopped and been saved, however it
/// was started or stopped. Records the prompt and tells the UI when the
/// conditions hold; otherwise does nothing. Never sends anything, and never
/// fails the stop. Blocking (database read).
pub fn after_meeting_saved(app: &AppHandle, meeting_id: i64) {
    let Some(history) = app.try_state::<Arc<HistoryManager>>() else {
        return;
    };
    let described = history
        .open_connection()
        .and_then(|conn| describe_meeting(&conn, meeting_id));
    let (prompt, has_transcript) = match described {
        Ok(Some(found)) => found,
        Ok(None) => return,
        Err(e) => {
            log::warn!("Could not prepare the send prompt for meeting {meeting_id}: {e}");
            return;
        }
    };
    let conditions = PromptConditions {
        has_transcript,
        paired: super::commands::is_paired(app),
        blocked_by_policy: managed_policy::current().disable_external_processing,
        mode: crate::settings::get_settings(app).agent_system_after_meeting,
    };
    if !PENDING.offer(conditions, prompt.clone()) {
        return;
    }
    log::info!("Offering to send meeting {meeting_id} to Agent System");
    if let Err(e) = app.emit(SEND_PROMPT_EVENT, &prompt) {
        log::warn!("Failed to emit {}: {}", SEND_PROMPT_EVENT, e);
    }
    // Hidden in the tray: bring the window back so the prompt is seen. A
    // window that is already on screen is left where it is.
    let hidden = app
        .get_webview_window("main")
        .is_some_and(|window| !window.is_visible().unwrap_or(true));
    if hidden {
        crate::show_main_window(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::managers::meeting::types::MeetingSegment;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(store::MEETINGS_MIGRATION)
            .expect("migrate");
        conn.execute_batch(assets::MEETING_ASSETS_MIGRATION)
            .expect("migrate assets");
        conn.execute_batch(notes::MEETING_NOTES_MIGRATION)
            .expect("migrate notes");
        conn.execute_batch(assets::MEETING_ASSET_TITLE_MIGRATION)
            .expect("migrate asset titles");
        conn.execute_batch(store::MEETING_SEGMENT_SPEAKER_MIGRATION)
            .expect("migrate segment speakers");
        conn.execute_batch(crate::managers::meeting::speakers::MEETING_SPEAKERS_MIGRATION)
            .expect("migrate speakers");
        conn
    }

    fn prompt(meeting_id: i64) -> AgentSystemSendPrompt {
        AgentSystemSendPrompt {
            meeting_id,
            title: "Standup".to_string(),
            duration_secs: 60,
            note_count: 0,
            screenshot_count: 0,
        }
    }

    const READY: PromptConditions = PromptConditions {
        has_transcript: true,
        paired: true,
        blocked_by_policy: false,
        mode: AgentSystemAfterMeeting::Ask,
    };

    #[test]
    fn a_prompt_is_created_only_when_every_condition_holds() {
        assert!(READY.should_prompt());
        let pending = PendingPrompt::new();
        assert!(pending.offer(READY, prompt(1)));
        assert_eq!(pending.get(), Some(prompt(1)));

        let refused = [
            PromptConditions {
                has_transcript: false,
                ..READY
            },
            PromptConditions {
                paired: false,
                ..READY
            },
            PromptConditions {
                blocked_by_policy: true,
                ..READY
            },
            PromptConditions {
                mode: AgentSystemAfterMeeting::Never,
                ..READY
            },
        ];
        for conditions in refused {
            assert!(!conditions.should_prompt(), "{conditions:?}");
            let pending = PendingPrompt::new();
            assert!(!pending.offer(conditions, prompt(1)), "{conditions:?}");
            assert_eq!(pending.get(), None, "{conditions:?}");
        }
    }

    #[test]
    fn a_refused_offer_leaves_the_earlier_prompt() {
        let pending = PendingPrompt::new();
        assert!(pending.offer(READY, prompt(1)));
        let empty = PromptConditions {
            has_transcript: false,
            ..READY
        };
        assert!(!pending.offer(empty, prompt(2)));
        assert_eq!(pending.get(), Some(prompt(1)));
        // A newer meeting that qualifies replaces it.
        assert!(pending.offer(READY, prompt(3)));
        assert_eq!(pending.get(), Some(prompt(3)));
    }

    #[test]
    fn sending_or_dismissing_clears_only_that_meeting() {
        let pending = PendingPrompt::new();
        assert!(!pending.clear_for(1), "nothing pending");
        pending.offer(READY, prompt(1));
        assert!(!pending.clear_for(2), "another meeting's prompt stays");
        assert_eq!(pending.get(), Some(prompt(1)));
        assert!(pending.clear_for(1));
        assert_eq!(pending.get(), None);

        pending.offer(READY, prompt(4));
        pending.clear();
        assert_eq!(pending.get(), None);
    }

    #[test]
    fn describes_a_meeting_with_its_counts() {
        let mut c = conn();
        let id = store::create_meeting(&c, "Planning", 100, false).unwrap();
        assert_eq!(describe_meeting(&c, id + 1).unwrap(), None);

        // No transcript yet: described, but flagged as empty.
        let (empty, has_transcript) = describe_meeting(&c, id).unwrap().unwrap();
        assert!(!has_transcript);
        assert_eq!((empty.note_count, empty.screenshot_count), (0, 0));

        let segment = MeetingSegment {
            id: 0,
            meeting_id: id,
            start_ms: 0,
            end_ms: 90_000,
            text: "hello".to_string(),
            speaker: None,
            speaker_id: None,
        };
        store::insert_segment(&mut c, &segment).unwrap();
        notes::add_note(&c, id, "one", notes::NoteOffset::End, 0).unwrap();
        notes::add_note(&c, id, "two", notes::NoteOffset::End, 0).unwrap();
        c.execute(
            "INSERT INTO meeting_assets (meeting_id, kind, file_name, mime, offset_ms, created_at)
             VALUES (?1, 'screenshot', 's.png', 'image/png', 0, 0)",
            [id],
        )
        .unwrap();
        // Another meeting's note and screenshot are not counted.
        let other = store::create_meeting(&c, "Other", 200, false).unwrap();
        notes::add_note(&c, other, "x", notes::NoteOffset::End, 0).unwrap();

        let (found, has_transcript) = describe_meeting(&c, id).unwrap().unwrap();
        assert!(has_transcript);
        let expected = AgentSystemSendPrompt {
            meeting_id: id,
            title: "Planning".to_string(),
            duration_secs: 90,
            note_count: 2,
            screenshot_count: 1,
        };
        assert_eq!(found, expected);
    }

    #[test]
    fn whitespace_only_speech_is_not_a_transcript() {
        let mut c = conn();
        let id = store::create_meeting(&c, "Quiet", 100, false).unwrap();
        let segment = MeetingSegment {
            id: 0,
            meeting_id: id,
            start_ms: 0,
            end_ms: 1000,
            text: "   ".to_string(),
            speaker: None,
            speaker_id: None,
        };
        store::insert_segment(&mut c, &segment).unwrap();
        // Notes alone do not make a transcript.
        notes::add_note(&c, id, "typed", notes::NoteOffset::End, 0).unwrap();
        let (_, has_transcript) = describe_meeting(&c, id).unwrap().unwrap();
        assert!(!has_transcript);
    }
}
