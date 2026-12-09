//! Name the people on a Teams call from its live captions, while a meeting
//! is recording (Windows and macOS; a no-op on Linux).
//!
//! A background thread wakes about once a second. While a meeting with
//! system audio is recording, the `meeting_teams_captions` setting is on
//! and Microsoft Teams holds the microphone (as in
//! [`crate::managers::call_detect`]), it reads the Teams captions pane over
//! UI Automation on Windows or the Accessibility API on macOS (`uia`,
//! `ax`), tracks the caption lines, and moves settled
//! "others" segments to a `caption:<name>` speaker when one caption speaker
//! clearly said them (see [`super::captions`]). Every change is announced:
//! `meeting-segment-speakers-changed` for the moved segments and
//! `meeting-people-changed` for the speakers. The thread costs one sleep and
//! a lock per second while no meeting is recording.
//!
//! When Teams is in a call but shows no captions pane, the live view is
//! told (`meeting-captions-status`) so it can suggest turning captions on.
//!
//! Caption text is never stored or logged, and neither are names.
#![cfg_attr(
    not(any(target_os = "windows", target_os = "macos")),
    allow(dead_code)
)]

#[cfg(target_os = "macos")]
mod ax;
#[cfg(target_os = "windows")]
mod uia;

use super::captions::SegmentSpeakerChange;
use log::warn;
use serde::Serialize;
use specta::Type;
use std::sync::{Mutex, MutexGuard};
use tauri::{AppHandle, Emitter};

/// Event carrying a [`MeetingCaptionsStatus`] whenever it changes.
pub const CAPTIONS_STATUS_EVENT: &str = "meeting-captions-status";
/// Event carrying [`SegmentSpeakersChanged`] when segments move to another
/// speaker.
pub const SEGMENT_SPEAKERS_EVENT: &str = "meeting-segment-speakers-changed";

/// What the captions reader sees in the meeting being recorded.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Type)]
pub struct MeetingCaptionsStatus {
    /// The meeting being recorded, while captions are being watched for it.
    pub meeting_id: Option<i64>,
    /// Microsoft Teams is in a call.
    pub teams_call: bool,
    /// Its live captions pane is open.
    pub captions_found: bool,
    /// Suggest turning on live captions in Teams (in a call without a
    /// captions pane for a few seconds).
    pub show_hint: bool,
}

/// Segments of a meeting that now belong to another speaker.
#[derive(Clone, Debug, Serialize)]
pub struct SegmentSpeakersChanged {
    pub meeting_id: i64,
    pub changes: Vec<SegmentSpeakerChange>,
}

static STATUS: Mutex<Option<MeetingCaptionsStatus>> = Mutex::new(None);

fn status_lock() -> MutexGuard<'static, Option<MeetingCaptionsStatus>> {
    STATUS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The captions status as last announced.
pub fn current_status() -> MeetingCaptionsStatus {
    status_lock().clone().unwrap_or_default()
}

/// Store and announce `next` when it differs from the last status.
fn publish_status(app: &AppHandle, next: MeetingCaptionsStatus) {
    {
        let mut current = status_lock();
        if current.as_ref() == Some(&next) {
            return;
        }
        *current = Some(next.clone());
    }
    if let Err(e) = app.emit(CAPTIONS_STATUS_EVENT, &next) {
        warn!("Failed to emit {}: {}", CAPTIONS_STATUS_EVENT, e);
    }
}

/// Start the captions thread (Windows, macOS). Does nothing elsewhere.
pub fn start_caption_namer(app: &AppHandle) {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let app = app.clone();
        let spawned = std::thread::Builder::new()
            .name("teams-captions".into())
            .spawn(move || run::run(app));
        if let Err(e) = spawned {
            log::error!("Failed to start the Teams captions reader: {}", e);
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let _ = app;
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod run {
    use super::super::captions::{self, CaptionHint, CaptionTracker, KEEP_ENTRIES_MS, SETTLE_MS};
    use super::super::types::SPEAKER_YOU;
    use super::super::{emit_people, speakers, MeetingManager};
    #[cfg(target_os = "macos")]
    use super::ax::TeamsCaptionsReader;
    #[cfg(target_os = "windows")]
    use super::uia::TeamsCaptionsReader;
    use super::{
        publish_status, MeetingCaptionsStatus, SegmentSpeakersChanged, SEGMENT_SPEAKERS_EVENT,
    };
    use crate::managers::call_detect;
    use crate::managers::history::HistoryManager;
    use crate::settings::get_settings;
    use log::{debug, info, warn};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use tauri::{AppHandle, Emitter, Manager};

    const POLL_INTERVAL: Duration = Duration::from_secs(1);
    /// How often the microphone sessions are checked for a Teams call.
    const CALL_CHECK_INTERVAL: Duration = Duration::from_secs(5);

    /// Captions followed for one meeting.
    struct Live {
        meeting_id: i64,
        tracker: CaptionTracker,
        hint: CaptionHint,
        teams_call: bool,
        call_checked: Option<Instant>,
    }

    impl Live {
        fn new(meeting_id: i64) -> Self {
            Self {
                meeting_id,
                tracker: CaptionTracker::new(),
                hint: CaptionHint::default(),
                teams_call: false,
                call_checked: None,
            }
        }
    }

    pub fn run(app: AppHandle) {
        // COM for this thread's lifetime (UI Automation and the audio
        // sessions read by the call check).
        #[cfg(target_os = "windows")]
        let _com = call_detect::init_com_thread();
        let mut reader: Option<TeamsCaptionsReader> = None;
        let mut live: Option<Live> = None;
        loop {
            std::thread::sleep(POLL_INTERVAL);
            let Some(manager) = app
                .try_state::<Arc<MeetingManager>>()
                .map(|m| m.inner().clone())
            else {
                continue;
            };
            // Recording, or finalising (segments still arrive; the clock
            // stands where recording stopped). Settings are only read while
            // a meeting runs.
            let timeline = manager.timeline_position();
            let watch = timeline.is_some()
                && manager.status().system_audio
                && get_settings(&app).meeting_teams_captions;
            let recording = manager.recording_position().is_some();
            let Some((meeting_id, now_ms)) = timeline.filter(|_| watch) else {
                if live.take().is_some() {
                    reader = None;
                }
                publish_status(&app, MeetingCaptionsStatus::default());
                continue;
            };
            if live.as_ref().is_none_or(|l| l.meeting_id != meeting_id) {
                live = Some(Live::new(meeting_id));
            }
            let Some(state) = live.as_mut() else {
                continue;
            };

            if !recording {
                // Finalising: name the last segments from what was seen.
                publish_status(&app, MeetingCaptionsStatus::default());
                name_segments(&app, state, now_ms.saturating_add(SETTLE_MS));
                continue;
            }

            if state
                .call_checked
                .is_none_or(|at| at.elapsed() >= CALL_CHECK_INTERVAL)
            {
                state.teams_call = call_detect::teams_in_call();
                state.call_checked = Some(Instant::now());
            }
            if !state.teams_call {
                state.hint.update(None);
                publish_status(
                    &app,
                    MeetingCaptionsStatus {
                        meeting_id: Some(meeting_id),
                        ..MeetingCaptionsStatus::default()
                    },
                );
                name_segments(&app, state, now_ms);
                continue;
            }

            if reader.is_none() {
                reader = TeamsCaptionsReader::new();
                if reader.is_none() {
                    debug!(
                        "The accessibility reader is unavailable (UI Automation on Windows, \
                         Accessibility permission on macOS); Teams captions are not read"
                    );
                }
            }
            let read = reader.as_mut().map(|r| r.read()).unwrap_or_default();
            let show_hint = state.hint.update(Some(read.pane_found));
            publish_status(
                &app,
                MeetingCaptionsStatus {
                    meeting_id: Some(meeting_id),
                    teams_call: true,
                    captions_found: read.pane_found,
                    show_hint,
                },
            );
            if !read.rows.is_empty() {
                state.tracker.observe(&read.rows, now_ms);
            }
            state.tracker.prune(now_ms.saturating_sub(KEEP_ENTRIES_MS));
            name_segments(&app, state, now_ms);
        }
    }

    /// Name the meeting's settled segments from the caption lines seen.
    fn name_segments(app: &AppHandle, state: &Live, now_ms: u64) {
        if state.tracker.entries().is_empty() {
            return;
        }
        let Some(hm) = app.try_state::<Arc<HistoryManager>>() else {
            return;
        };
        let meeting_id = state.meeting_id;
        let conn = match hm.open_connection() {
            Ok(conn) => conn,
            Err(e) => {
                warn!("Teams captions: could not open the history database: {}", e);
                return;
            }
        };
        let people = match speakers::people(&conn, meeting_id) {
            Ok(people) => people,
            Err(e) => {
                warn!(
                    "Teams captions: could not read meeting {} people: {}",
                    meeting_id, e
                );
                return;
            }
        };
        // Teams captions the user too; their voice is on the microphone.
        let mut exclude: Vec<String> = people
            .attendees
            .iter()
            .filter(|a| a.is_self)
            .map(|a| a.name.clone())
            .collect();
        exclude.extend(
            people
                .speakers
                .iter()
                .filter(|s| s.key == SPEAKER_YOU)
                .filter_map(|s| s.display_name.clone()),
        );
        let pass = match captions::apply_captions(
            &conn,
            meeting_id,
            now_ms,
            state.tracker.entries(),
            &exclude,
            &people.attendees,
        ) {
            Ok(pass) => pass,
            Err(e) => {
                warn!(
                    "Teams captions: naming meeting {} failed: {}",
                    meeting_id, e
                );
                return;
            }
        };
        if !pass.changes.is_empty() {
            info!(
                "Teams captions named {} segment(s) in meeting {}",
                pass.changes.len(),
                meeting_id
            );
            let payload = SegmentSpeakersChanged {
                meeting_id,
                changes: pass.changes,
            };
            if let Err(e) = app.emit(SEGMENT_SPEAKERS_EVENT, &payload) {
                warn!("Failed to emit {}: {}", SEGMENT_SPEAKERS_EVENT, e);
            }
        }
        if pass.people_changed {
            match speakers::people(&conn, meeting_id) {
                Ok(people) => emit_people(app, &people),
                Err(e) => warn!(
                    "Teams captions: could not read meeting {} people: {}",
                    meeting_id, e
                ),
            }
        }
    }
}
