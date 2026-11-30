//! Tauri commands for the Agent System connector. Names, arguments and return
//! types are mirrored by hand in `src/bindings.ts`, so command doc comments
//! use `//` (a `///` comment would change the generated bindings).

use super::brand::{default_api_base, Brand};
use super::client::{
    self, parse_server_url, PairOutcome, MAX_TRANSCRIPT_BODY_BYTES, SHORT_TIMEOUT, UPLOAD_TIMEOUT,
};
use super::contract::{
    parse_timestamp_ms, poll_interval_ms, CalendarResponse, MeResponse, PairStartRequest,
    ProjectsResponse, WireUser,
};
use super::images::{meeting_images, ImageAttachment};
use super::markdown::{build_transcript_request, DraftNote, DraftSegment, TranscriptDraft};
use super::prompt;
use super::state::{self, sent_key, DeviceCredential, PairedDevice, SentRecord};
use super::types::{
    AgentSystemAfterMeeting, AgentSystemCalendar, AgentSystemCalendarEvent, AgentSystemError,
    AgentSystemPairing, AgentSystemPairingPoll, AgentSystemPairingState, AgentSystemProject,
    AgentSystemSendOptions, AgentSystemSendPrompt, AgentSystemSentItem, AgentSystemStatus,
    AgentSystemTranscriptKind, AgentSystemUser,
};
use crate::managers::history::HistoryManager;
use crate::managers::meeting::notes as meeting_notes;
use crate::managers::meeting::store as meeting_store;
use crate::security::managed_policy;
use crate::security::secret_store::KeyringBackend;
use crate::security::url_policy::ProviderEndpoint;
use crate::settings::{get_settings, write_settings};
use reqwest::Method;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, State};

/// Pairing codes last ten minutes; used when the server omits `expiresAt`.
const DEFAULT_PAIRING_TTL_MS: i64 = 10 * 60 * 1000;

/// A pairing started on this device and not yet completed. The poll secret
/// stays in the backend; the webview only sees the user code.
#[derive(Clone)]
struct PendingPairing {
    origin: String,
    pairing_id: String,
    poll_secret: String,
    expires_at: i64,
}

static PENDING: Mutex<Option<PendingPairing>> = Mutex::new(None);

fn pending() -> std::sync::MutexGuard<'static, Option<PendingPairing>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Sending transcripts leaves the device, so the offline-only managed policy
/// (and a fail-closed invalid policy) blocks the connector entirely.
fn ensure_allowed() -> Result<(), AgentSystemError> {
    if managed_policy::current().disable_external_processing {
        Err(AgentSystemError::BlockedByPolicy)
    } else {
        Ok(())
    }
}

fn effective_server_url(persisted: &state::PersistedState) -> Option<String> {
    persisted
        .server_url_override
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(default_api_base)
}

fn current_endpoint(
    persisted: &state::PersistedState,
) -> Result<ProviderEndpoint, AgentSystemError> {
    let url = effective_server_url(persisted).ok_or(AgentSystemError::NotConfigured)?;
    parse_server_url(&url)
}

/// The paired device for the current server, if any.
fn paired_device(persisted: &state::PersistedState) -> Option<(ProviderEndpoint, PairedDevice)> {
    let endpoint = current_endpoint(persisted).ok()?;
    let device = persisted.device.clone()?;
    if device.origin == endpoint.origin() {
        Some((endpoint, device))
    } else {
        None
    }
}

/// Whether this device is paired with the current server. Makes no network
/// request and does not touch the credential store.
pub(super) fn is_paired(app: &AppHandle) -> bool {
    paired_device(&state::load(app)).is_some()
}

fn build_status(persisted: &state::PersistedState) -> AgentSystemStatus {
    let paired = paired_device(persisted);
    let device = paired.as_ref().map(|(_, d)| d);
    AgentSystemStatus {
        brand_name: Brand::current().server_name().map(str::to_string),
        default_server_url: default_api_base(),
        server_url: effective_server_url(persisted),
        server_url_overridden: persisted
            .server_url_override
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty()),
        paired: device.is_some(),
        user: device.and_then(|d| d.user.clone()),
        device_name: device.and_then(|d| d.device_name.clone()),
        paired_at: device.map(|d| d.paired_at),
        last_project_id: persisted.last_project_id.clone(),
        blocked_by_policy: managed_policy::current().disable_external_processing,
    }
}

fn to_user(user: WireUser) -> AgentSystemUser {
    AgentSystemUser {
        display_name: user.display_name.unwrap_or_default(),
        email: user.email.unwrap_or_default(),
    }
}

/// Drop the local pairing: device metadata, the keychain secret, and the
/// sent records and last project that belonged to that pairing.
fn forget_device(app: &AppHandle) {
    state::update(app, |s| s.forget_device());
    if let Err(e) = state::delete_credential(&KeyringBackend) {
        log::warn!("Could not remove the Agent System device credential: {}", e);
    }
}

/// Endpoint and credential for a signed request.
pub(super) fn signed_context(
    app: &AppHandle,
) -> Result<(ProviderEndpoint, DeviceCredential), AgentSystemError> {
    ensure_allowed()?;
    let persisted = state::load(app);
    current_endpoint(&persisted)?;
    let (endpoint, device) = paired_device(&persisted).ok_or(AgentSystemError::NotPaired)?;
    match state::load_credential(&KeyringBackend, endpoint.origin()) {
        Ok(Some(cred)) if cred.device_id == device.device_id => Ok((endpoint, cred)),
        Ok(_) => {
            // Metadata without a matching secret cannot sign anything.
            state::update(app, |s| s.forget_device());
            Err(AgentSystemError::NotPaired)
        }
        Err(_) => Err(AgentSystemError::CredentialStoreUnavailable),
    }
}

/// A revoked device is forgotten locally so the UI offers pairing again.
pub(super) fn handle_error(app: &AppHandle, error: AgentSystemError) -> AgentSystemError {
    if error == AgentSystemError::DeviceRevoked {
        log::info!("Agent System reports this device as revoked; removing the local pairing");
        forget_device(app);
    }
    error
}

fn device_name() -> String {
    for var in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(value) = std::env::var(var) {
            let value = value.trim();
            if !value.is_empty() {
                return value.to_string();
            }
        }
    }
    #[cfg(target_os = "macos")]
    let probe = std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output();
    #[cfg(not(target_os = "macos"))]
    let probe = std::process::Command::new("hostname").output();
    if let Ok(output) = probe {
        let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if output.status.success() && !name.is_empty() {
            return name;
        }
    }
    "Typist".to_string()
}

// Connection state for the settings UI. Makes no network request.
#[tauri::command]
#[specta::specta]
pub fn agent_system_get_status(app: AppHandle) -> AgentSystemStatus {
    build_status(&state::load(&app))
}

// Set (or clear, with null) the server URL override from Advanced settings.
#[tauri::command]
#[specta::specta]
pub fn agent_system_set_server_url(
    app: AppHandle,
    url: Option<String>,
) -> Result<AgentSystemStatus, AgentSystemError> {
    let url = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    let canonical = match url {
        Some(raw) => Some(parse_server_url(&raw)?.base_url()),
        None => None,
    };
    state::update(&app, |s| {
        let mut next = s.clone();
        next.server_url_override = canonical.clone();
        let changes_server = current_endpoint(&next).ok().map(|e| e.origin().to_string())
            != current_endpoint(s).ok().map(|e| e.origin().to_string());
        if paired_device(s).is_some() && changes_server {
            return Err(AgentSystemError::UnpairFirst);
        }
        s.server_url_override = canonical.clone();
        Ok(())
    })?;
    *pending() = None;
    Ok(build_status(&state::load(&app)))
}

// Start pairing: returns the code the user enters or approves in Agent System.
#[tauri::command]
#[specta::specta]
pub async fn agent_system_start_pairing(
    app: AppHandle,
) -> Result<AgentSystemPairing, AgentSystemError> {
    ensure_allowed()?;
    let endpoint = current_endpoint(&state::load(&app))?;
    let request = PairStartRequest {
        device_name: device_name(),
        platform: std::env::consts::OS.to_string(),
        app_version: app.package_info().version.to_string(),
    };
    let response = client::pair_start(&endpoint, &request).await?;
    let expires_at = parse_timestamp_ms(&response.expires_at)
        .unwrap_or_else(|| now_ms() + DEFAULT_PAIRING_TTL_MS);
    *pending() = Some(PendingPairing {
        origin: endpoint.origin().to_string(),
        pairing_id: response.pairing_id,
        poll_secret: response.poll_secret,
        expires_at,
    });
    Ok(AgentSystemPairing {
        user_code: response.user_code,
        verification_url: response.verification_url,
        expires_at,
        poll_interval_ms: poll_interval_ms(response.poll_interval_ms),
    })
}

// Poll the pairing started with agent_system_start_pairing.
#[tauri::command]
#[specta::specta]
pub async fn agent_system_poll_pairing(
    app: AppHandle,
) -> Result<AgentSystemPairingPoll, AgentSystemError> {
    ensure_allowed()?;
    let current = pending()
        .clone()
        .ok_or(AgentSystemError::NoPairingInProgress)?;
    let endpoint = current_endpoint(&state::load(&app))?;
    let finished =
        |state: AgentSystemPairingState| -> Result<AgentSystemPairingPoll, AgentSystemError> {
            *pending() = None;
            Ok(AgentSystemPairingPoll {
                state,
                status: None,
            })
        };
    if endpoint.origin() != current.origin {
        *pending() = None;
        return Err(AgentSystemError::NoPairingInProgress);
    }
    if now_ms() > current.expires_at {
        return finished(AgentSystemPairingState::Expired);
    }

    match client::pair_complete(&endpoint, &current.pairing_id, &current.poll_secret).await? {
        PairOutcome::Pending => Ok(AgentSystemPairingPoll {
            state: AgentSystemPairingState::Pending,
            status: None,
        }),
        PairOutcome::Expired => finished(AgentSystemPairingState::Expired),
        PairOutcome::Denied => finished(AgentSystemPairingState::Denied),
        PairOutcome::Approved {
            device_id,
            device_secret,
            user,
        } => {
            *pending() = None;
            let credential =
                DeviceCredential::new(device_id.clone(), current.origin.clone(), device_secret);
            if state::save_credential(&KeyringBackend, &credential).is_err() {
                // The secret exists only in memory now and would be lost, so
                // release the device on the server rather than leave an
                // orphaned pairing behind.
                if let Err(e) =
                    client::signed_empty(&endpoint, &credential, Method::DELETE, "/device").await
                {
                    log::warn!("Could not release the unsaved Agent System device: {}", e);
                }
                return Err(AgentSystemError::CredentialStoreUnavailable);
            }
            let device = PairedDevice {
                device_id,
                origin: current.origin,
                user: Some(to_user(user)),
                device_name: Some(device_name()),
                paired_at: now_ms(),
            };
            let persisted = state::update(&app, |s| {
                s.device = Some(device);
                s.clone()
            });
            log::info!("Paired this device with Agent System");
            Ok(AgentSystemPairingPoll {
                state: AgentSystemPairingState::Approved,
                status: Some(build_status(&persisted)),
            })
        }
    }
}

// Abandon a pairing in progress (nothing is sent to the server).
#[tauri::command]
#[specta::specta]
pub fn agent_system_cancel_pairing() {
    *pending() = None;
}

// Refresh the connected user and device from GET /me.
#[tauri::command]
#[specta::specta]
pub async fn agent_system_refresh(app: AppHandle) -> Result<AgentSystemStatus, AgentSystemError> {
    let (endpoint, credential) = signed_context(&app)?;
    let me: MeResponse = client::signed_json(
        &endpoint,
        &credential,
        Method::GET,
        "/me",
        None,
        None,
        SHORT_TIMEOUT,
    )
    .await
    .map_err(|e| handle_error(&app, e))?;
    let user = to_user(me.user);
    let device = me.device;
    let persisted = state::update(&app, |s| {
        if let Some(d) = s.device.as_mut() {
            d.user = Some(user);
            if let Some(dev) = device {
                if let Some(name) = dev.name.filter(|n| !n.trim().is_empty()) {
                    d.device_name = Some(name);
                }
                if let Some(at) = parse_timestamp_ms(&dev.paired_at) {
                    d.paired_at = at;
                }
            }
        }
        s.clone()
    });
    Ok(build_status(&persisted))
}

// Unpair: tell the server (best effort) and forget the device locally.
#[tauri::command]
#[specta::specta]
pub async fn agent_system_unpair(app: AppHandle) -> Result<AgentSystemStatus, AgentSystemError> {
    if let Ok((endpoint, credential)) = signed_context(&app) {
        if let Err(e) =
            client::signed_empty(&endpoint, &credential, Method::DELETE, "/device").await
        {
            // The device is still forgotten locally; a revoked or unreachable
            // server must not keep the user stuck in a paired state.
            log::warn!("Agent System unpair request failed: {}", e);
        }
    }
    forget_device(&app);
    Ok(build_status(&state::load(&app)))
}

// The caller's active projects.
#[tauri::command]
#[specta::specta]
pub async fn agent_system_list_projects(
    app: AppHandle,
) -> Result<Vec<AgentSystemProject>, AgentSystemError> {
    let (endpoint, credential) = signed_context(&app)?;
    let response: ProjectsResponse = client::signed_json(
        &endpoint,
        &credential,
        Method::GET,
        "/projects",
        None,
        None,
        SHORT_TIMEOUT,
    )
    .await
    .map_err(|e| handle_error(&app, e))?;
    Ok(response
        .projects
        .into_iter()
        .map(|p| AgentSystemProject {
            id: p.id,
            name: p.name,
            project_knowledge_enabled: p.project_knowledge_enabled,
        })
        .collect())
}

// Every item sent so far, with its transcript id and link.
#[tauri::command]
#[specta::specta]
pub fn agent_system_get_sent_items(app: AppHandle) -> Vec<AgentSystemSentItem> {
    let persisted = state::load(&app);
    match current_endpoint(&persisted) {
        Ok(endpoint) => persisted.sent_items(endpoint.origin()),
        Err(_) => Vec::new(),
    }
}

fn wav_duration_secs(path: &std::path::Path) -> u64 {
    match hound::WavReader::open(path) {
        Ok(reader) => {
            let rate = u64::from(reader.spec().sample_rate.max(1));
            u64::from(reader.duration()) / rate
        }
        Err(_) => 0,
    }
}

/// The draft for meeting `local_id`, read from the history database. The
/// meeting and its notes are looked up by that id here, so a send can only
/// carry content of the meeting it names, and a meeting that does not exist
/// cannot be sent. Notes that are left out are not read at all.
fn meeting_draft(
    conn: &rusqlite::Connection,
    local_id: i64,
    include_notes: bool,
) -> Result<TranscriptDraft, AgentSystemError> {
    let meeting = meeting_store::get_meeting(conn, local_id)
        .map_err(|_| AgentSystemError::Internal)?
        .ok_or(AgentSystemError::ItemNotFound)?;
    let notes = if include_notes {
        meeting_notes::list_notes(conn, local_id).map_err(|_| AgentSystemError::Internal)?
    } else {
        Vec::new()
    };
    let title = if meeting.title.trim().is_empty() {
        "Meeting".to_string()
    } else {
        meeting.title.clone()
    };
    let segments = meeting
        .segments
        .iter()
        .map(|s| DraftSegment {
            start_ms: s.start_ms,
            text: s.text.clone(),
            speaker: meeting.speaker_label_for(s),
        })
        .collect();
    Ok(TranscriptDraft {
        kind: AgentSystemTranscriptKind::Meeting,
        local_id,
        title,
        recorded_at: meeting.started_at,
        duration_seconds: meeting.duration_secs,
        summary: meeting.summary.clone(),
        participants: meeting.attendee_names(),
        segments,
        notes: notes
            .into_iter()
            .map(|n| DraftNote {
                offset_ms: (n.offset_seconds.max(0.0) * 1000.0).round() as u64,
                text: n.text,
            })
            .collect(),
        original_text: None,
    })
}

async fn load_meeting_draft(
    history: Arc<HistoryManager>,
    local_id: i64,
    include_notes: bool,
) -> Result<TranscriptDraft, AgentSystemError> {
    tauri::async_runtime::spawn_blocking(move || {
        let conn = history
            .open_connection()
            .map_err(|_| AgentSystemError::Internal)?;
        meeting_draft(&conn, local_id, include_notes)
    })
    .await
    .map_err(|_| AgentSystemError::Internal)?
}

async fn load_dictation_draft(
    history: Arc<HistoryManager>,
    local_id: i64,
) -> Result<TranscriptDraft, AgentSystemError> {
    let entry = history
        .get_entry_by_id(local_id)
        .await
        .map_err(|_| AgentSystemError::Internal)?
        .ok_or(AgentSystemError::ItemNotFound)?;
    let duration_seconds = history
        .get_audio_file_path(&entry.file_name)
        .map(|p| wav_duration_secs(&p))
        .unwrap_or(0);
    // The cleaned (post-processed) text is what the user kept; the raw
    // transcription is included as well when it differs.
    let raw = entry.transcription_text.trim().to_string();
    let cleaned = entry
        .post_processed_text
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let (text, original_text) = match cleaned {
        Some(c) if c != raw => {
            let original = if raw.is_empty() { None } else { Some(raw) };
            (c, original)
        }
        _ => (raw, None),
    };
    Ok(TranscriptDraft {
        kind: AgentSystemTranscriptKind::Dictation,
        local_id,
        title: entry.title,
        recorded_at: entry.timestamp,
        duration_seconds,
        summary: None,
        segments: vec![DraftSegment {
            start_ms: 0,
            text,
            speaker: None,
        }],
        notes: Vec::new(),
        original_text,
        participants: Vec::new(),
    })
}

// The meeting's screenshots, read off the async runtime. A failed read
// sends the meeting without images rather than failing the send.
async fn load_meeting_images(
    app: AppHandle,
    history: Arc<HistoryManager>,
    meeting_id: i64,
) -> Vec<ImageAttachment> {
    let task = move || meeting_images(&app, &history, meeting_id);
    tauri::async_runtime::spawn_blocking(task)
        .await
        .unwrap_or_default()
}

// Send a meeting or dictation to a project. Re-sending the same item updates
// the same server transcript (same externalKey). For a meeting, `options`
// can leave out its notes or screenshots (null sends everything); the
// transcript is always sent. Options are ignored for a dictation.
#[tauri::command]
#[specta::specta]
pub async fn agent_system_send(
    app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    kind: AgentSystemTranscriptKind,
    local_id: i64,
    project_id: String,
    options: Option<AgentSystemSendOptions>,
) -> Result<AgentSystemSentItem, AgentSystemError> {
    let options = options.unwrap_or_default();
    let project_id = project_id.trim().to_string();
    if project_id.is_empty() {
        return Err(AgentSystemError::Rejected);
    }
    let (endpoint, credential) = signed_context(&app)?;
    let history = history_manager.inner().clone();
    let draft = match kind {
        AgentSystemTranscriptKind::Meeting => {
            load_meeting_draft(history, local_id, options.include_notes).await?
        }
        AgentSystemTranscriptKind::Dictation => load_dictation_draft(history, local_id).await?,
    };
    if !draft.has_content() {
        return Err(AgentSystemError::EmptyTranscript);
    }
    let images = match kind {
        AgentSystemTranscriptKind::Meeting if options.include_screenshots => {
            let history = history_manager.inner().clone();
            load_meeting_images(app.clone(), history, local_id).await
        }
        _ => Vec::new(),
    };
    let sent = send_draft(&app, &endpoint, &credential, &draft, &project_id, &images).await?;
    if kind == AgentSystemTranscriptKind::Meeting {
        // The user answered the after-meeting prompt for this meeting.
        prompt::pending().clear_for(local_id);
    }
    Ok(sent)
}

/// Build, size-check and upload one transcript, then record it as sent.
pub async fn send_draft(
    app: &AppHandle,
    endpoint: &ProviderEndpoint,
    credential: &DeviceCredential,
    draft: &TranscriptDraft,
    project_id: &str,
    images: &[ImageAttachment],
) -> Result<AgentSystemSentItem, AgentSystemError> {
    let install_id = state::update(app, |s| s.ensure_install_id());
    let request = build_transcript_request(draft, project_id, &install_id, images)?;
    let body = serde_json::to_vec(&request).map_err(|_| AgentSystemError::Internal)?;
    if body.len() > MAX_TRANSCRIPT_BODY_BYTES {
        return Err(AgentSystemError::PayloadTooLarge);
    }
    let response = client::post_transcript(endpoint, credential, body, UPLOAD_TIMEOUT)
        .await
        .map_err(|e| {
            if e == AgentSystemError::ProjectNotFound {
                // The project was deleted or archived: stop preselecting it.
                state::update(app, |s| {
                    if s.last_project_id.as_deref() == Some(project_id) {
                        s.last_project_id = None;
                    }
                });
            }
            handle_error(app, e)
        })?;

    let record = SentRecord {
        origin: endpoint.origin().to_string(),
        project_id: project_id.to_string(),
        transcript_id: response.transcript_id,
        url: response.url,
        status: response.status,
        project_knowledge: response.project_knowledge,
        sent_at: now_ms(),
    };
    let item = AgentSystemSentItem {
        kind: draft.kind,
        local_id: draft.local_id,
        project_id: record.project_id.clone(),
        transcript_id: record.transcript_id.clone(),
        url: record.url.clone(),
        status: record.status.clone(),
        project_knowledge: record.project_knowledge,
        sent_at: record.sent_at,
    };
    state::update(app, |s| {
        s.last_project_id = Some(project_id.to_string());
        s.sent.insert(sent_key(draft.kind, draft.local_id), record);
    });
    log::info!(
        "Sent {} {} to Agent System ({} images, {} notes)",
        draft.kind,
        draft.local_id,
        images.len(),
        draft.notes.len()
    );
    Ok(item)
}

// Upcoming events from the user's connected calendar (for auto-record).
#[tauri::command]
#[specta::specta]
pub async fn agent_system_calendar_upcoming(
    app: AppHandle,
    hours: u32,
) -> Result<AgentSystemCalendar, AgentSystemError> {
    let (endpoint, credential) = signed_context(&app)?;
    let query = format!("hours={}", hours.clamp(1, 72));
    let response: CalendarResponse = client::signed_json(
        &endpoint,
        &credential,
        Method::GET,
        "/calendar/upcoming",
        Some(&query),
        None,
        SHORT_TIMEOUT,
    )
    .await
    .map_err(|e| handle_error(&app, e))?;
    Ok(AgentSystemCalendar {
        connected: response.connected,
        events: response
            .events
            .into_iter()
            .map(|e| AgentSystemCalendarEvent {
                id: e.id,
                title: e.title,
                start: e.start,
                end: e.end,
                join_url: e.join_url,
                provider: e.provider,
            })
            .collect(),
    })
}

// The finished meeting the user is being asked about sending, if any. A
// window shown after the `agent-system-send-prompt` event fired reads it
// here. Reading it never sends anything.
#[tauri::command]
#[specta::specta]
pub fn agent_system_get_send_prompt(app: AppHandle) -> Option<AgentSystemSendPrompt> {
    let pending = prompt::pending().get()?;
    if !prompt::still_wanted(&app) {
        // Unpaired, blocked by policy or switched off since it was recorded.
        prompt::pending().clear();
        return None;
    }
    Some(pending)
}

// Dismiss the send prompt for a meeting without sending it.
#[tauri::command]
#[specta::specta]
pub fn agent_system_dismiss_send_prompt(meeting_id: i64) {
    prompt::pending().clear_for(meeting_id);
}

// Whether to offer sending a meeting when its recording stops.
#[tauri::command]
#[specta::specta]
pub fn change_agent_system_after_meeting_setting(
    app: AppHandle,
    mode: AgentSystemAfterMeeting,
) -> Result<(), String> {
    let mut settings = get_settings(&app);
    settings.agent_system_after_meeting = mode;
    write_settings(&app, settings);
    if mode == AgentSystemAfterMeeting::Never {
        prompt::pending().clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::managers::meeting::assets::{
        MEETING_ASSETS_MIGRATION, MEETING_ASSET_TITLE_MIGRATION,
    };
    use crate::managers::meeting::notes::{add_note, NoteOffset, MEETING_NOTES_MIGRATION};
    use crate::managers::meeting::speakers::{
        self, CalendarEventInfo, NewAttendee, MEETING_SPEAKERS_MIGRATION,
    };
    use crate::managers::meeting::types::MeetingSegment;
    use rusqlite::Connection;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(meeting_store::MEETINGS_MIGRATION)
            .expect("migrate");
        conn.execute_batch(MEETING_ASSETS_MIGRATION)
            .expect("migrate assets");
        conn.execute_batch(MEETING_NOTES_MIGRATION)
            .expect("migrate notes");
        conn.execute_batch(MEETING_ASSET_TITLE_MIGRATION)
            .expect("migrate asset titles");
        conn.execute_batch(meeting_store::MEETING_SEGMENT_SPEAKER_MIGRATION)
            .expect("migrate segment speakers");
        conn.execute_batch(MEETING_SPEAKERS_MIGRATION)
            .expect("migrate speakers");
        conn
    }

    /// A meeting with one spoken segment and one typed note.
    fn meeting(c: &mut Connection, title: &str, speech: &str, note: &str) -> i64 {
        let id = meeting_store::create_meeting(c, title, 100, false).unwrap();
        let segment = MeetingSegment {
            id: 0,
            meeting_id: id,
            start_ms: 0,
            end_ms: 60_000,
            text: speech.to_string(),
            speaker: None,
            speaker_id: None,
        };
        meeting_store::insert_segment(c, &segment).unwrap();
        add_note(c, id, note, NoteOffset::At(12.5), 0).unwrap();
        id
    }

    #[test]
    fn a_meeting_that_does_not_exist_cannot_be_sent() {
        let mut c = conn();
        let id = meeting(&mut c, "Real", "speech", "note");
        for include_notes in [true, false] {
            let missing = meeting_draft(&c, id + 404, include_notes);
            assert_eq!(missing.err(), Some(AgentSystemError::ItemNotFound));
        }
    }

    #[test]
    fn a_draft_carries_only_its_own_meeting() {
        let mut c = conn();
        let a = meeting(&mut c, "Alpha", "alpha speech", "alpha note");
        let b = meeting(&mut c, "Beta", "beta speech", "beta note");

        let draft = meeting_draft(&c, a, true).unwrap();
        assert_eq!(draft.kind, AgentSystemTranscriptKind::Meeting);
        assert_eq!((draft.local_id, draft.title.as_str()), (a, "Alpha"));
        let speech: Vec<_> = draft.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(speech, ["alpha speech"]);
        let expected = DraftNote {
            offset_ms: 12_500,
            text: "alpha note".to_string(),
        };
        assert_eq!(draft.notes, [expected]);

        let other = meeting_draft(&c, b, true).unwrap();
        assert_eq!(other.notes.len(), 1);
        assert_eq!(other.notes[0].text, "beta note");
    }

    #[test]
    fn a_send_carries_speaker_names_and_attendees() {
        let mut c = conn();
        let id = meeting_store::create_meeting(&c, "Call", 100, true).unwrap();
        for (start_ms, text, channel) in [(0, "Morning.", "you"), (2_000, "Hi there.", "others")] {
            let segment = MeetingSegment {
                id: 0,
                meeting_id: id,
                start_ms,
                end_ms: start_ms + 1_000,
                text: text.to_string(),
                speaker: Some(channel.to_string()),
                speaker_id: None,
            };
            meeting_store::insert_segment(&mut c, &segment).unwrap();
        }
        let person = |name: &str, email: &str, is_self: bool| NewAttendee {
            name: name.to_string(),
            email: Some(email.to_string()),
            is_organizer: false,
            response: None,
            is_self,
        };
        let event = CalendarEventInfo {
            event_id: "e".into(),
            title: "Call".into(),
            attendees: vec![
                person("Sam Example", "sam@example.com", true),
                person("Priya Shah", "priya@example.com", false),
            ],
        };
        speakers::apply_calendar(
            &mut c,
            id,
            None,
            Some(&event),
            Some("Sam Example"),
            Some("sam@example.com"),
        )
        .unwrap();

        let draft = meeting_draft(&c, id, true).unwrap();
        let names: Vec<_> = draft
            .segments
            .iter()
            .map(|s| s.speaker.as_deref())
            .collect();
        assert_eq!(names, [Some("Sam Example"), Some("Priya Shah")]);
        assert_eq!(draft.participants, ["Sam Example", "Priya Shah"]);
        let request = build_transcript_request(&draft, "proj", "inst", &[]).unwrap();
        assert!(request
            .markdown
            .contains("**[00:02]** **Priya Shah:** Hi there."));
        assert!(request
            .markdown
            .contains("**Attendees:** Sam Example, Priya Shah\n"));
        assert_eq!(
            request.participants,
            Some(vec!["Sam Example".to_string(), "Priya Shah".to_string()])
        );
    }

    #[test]
    fn notes_are_left_out_when_the_option_is_off() {
        let mut c = conn();
        let id = meeting(&mut c, "Alpha", "alpha speech", "alpha note");
        let draft = meeting_draft(&c, id, false).unwrap();
        assert!(draft.notes.is_empty());
        assert!(draft.has_content(), "the transcript is always sent");

        let request = build_transcript_request(&draft, "proj", "inst", &[]).unwrap();
        assert!(request.markdown.contains("alpha speech"));
        assert!(!request.markdown.contains("alpha note"));
        assert!(request.images.is_none());
    }
}
