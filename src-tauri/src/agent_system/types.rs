//! Types shared with the frontend (exported through tauri-specta and mirrored
//! by hand in `src/bindings.ts`). Field comments use `//` on purpose: `///`
//! doc comments would change the generated bindings.

use serde::{Deserialize, Serialize};
use specta::Type;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum AgentSystemTranscriptKind {
    Meeting,
    Dictation,
}

impl AgentSystemTranscriptKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentSystemTranscriptKind::Meeting => "meeting",
            AgentSystemTranscriptKind::Dictation => "dictation",
        }
    }
}

impl fmt::Display for AgentSystemTranscriptKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct AgentSystemUser {
    pub display_name: String,
    pub email: String,
}

// What the UI may know about the connection. Never contains the device
// secret or the pairing poll secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct AgentSystemStatus {
    // Display name of the brand's Agent System deployment (branded builds).
    pub brand_name: Option<String>,
    // Server compiled into this build, if any.
    pub default_server_url: Option<String>,
    // Server in use: the Advanced settings override, else the default.
    pub server_url: Option<String>,
    pub server_url_overridden: bool,
    pub paired: bool,
    pub user: Option<AgentSystemUser>,
    pub device_name: Option<String>,
    // Unix milliseconds.
    pub paired_at: Option<i64>,
    pub last_project_id: Option<String>,
    // Managed policy forbids sending anything off the device.
    pub blocked_by_policy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct AgentSystemPairing {
    pub user_code: String,
    pub verification_url: String,
    // Unix milliseconds.
    pub expires_at: i64,
    // How often to poll pair/complete, from the server (clamped).
    pub poll_interval_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum AgentSystemPairingState {
    Pending,
    Approved,
    Expired,
    Denied,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct AgentSystemPairingPoll {
    pub state: AgentSystemPairingState,
    // Present once approved.
    pub status: Option<AgentSystemStatus>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct AgentSystemProject {
    pub id: String,
    pub name: String,
    pub project_knowledge_enabled: bool,
}

// Last successful send of one local item. Re-sending reuses the item's
// externalKey, so the server updates the same transcript.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct AgentSystemSentItem {
    pub kind: AgentSystemTranscriptKind,
    pub local_id: i64,
    pub project_id: String,
    pub transcript_id: String,
    pub url: String,
    // Server status: "ingesting", "stored", or "ingest_failed" (saved, but
    // not added to Project Knowledge).
    pub status: String,
    pub project_knowledge: bool,
    // Unix milliseconds.
    pub sent_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct AgentSystemCalendarEvent {
    pub id: String,
    pub title: String,
    pub start: String,
    pub end: String,
    pub join_url: Option<String>,
    pub provider: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct AgentSystemCalendar {
    pub connected: bool,
    pub events: Vec<AgentSystemCalendarEvent>,
}

// Content-free error codes. The frontend maps each to a translated message
// (`agentSystem.errors.<code>`); no server body or secret is ever included.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum AgentSystemError {
    NotConfigured,
    InvalidServerUrl,
    UnpairFirst,
    NotPaired,
    DeviceRevoked,
    Unauthorized,
    NoPairingInProgress,
    BlockedByPolicy,
    CredentialStoreUnavailable,
    Network,
    Timeout,
    RateLimited,
    PayloadTooLarge,
    Rejected,
    ServerError,
    InvalidResponse,
    ItemNotFound,
    EmptyTranscript,
    Internal,
    InvalidTranscript,
    ProjectNotFound,
    InvalidSignature,
    ImageStoreFailed,
}

impl fmt::Display for AgentSystemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            AgentSystemError::NotConfigured => "no Agent System server is configured",
            AgentSystemError::InvalidServerUrl => "the Agent System server URL is not allowed",
            AgentSystemError::UnpairFirst => "disconnect before changing the server",
            AgentSystemError::NotPaired => "this device is not connected",
            AgentSystemError::DeviceRevoked => "this device was disconnected by the server",
            AgentSystemError::Unauthorized => "the server rejected the request signature",
            AgentSystemError::NoPairingInProgress => "no pairing is in progress",
            AgentSystemError::BlockedByPolicy => "blocked by managed policy",
            AgentSystemError::CredentialStoreUnavailable => "the credential store is unavailable",
            AgentSystemError::Network => "network error",
            AgentSystemError::Timeout => "request timed out",
            AgentSystemError::RateLimited => "rate limited",
            AgentSystemError::PayloadTooLarge => "payload too large",
            AgentSystemError::Rejected => "request rejected",
            AgentSystemError::ServerError => "server error",
            AgentSystemError::InvalidResponse => "unexpected response",
            AgentSystemError::ItemNotFound => "item not found",
            AgentSystemError::EmptyTranscript => "nothing to send",
            AgentSystemError::Internal => "internal error",
            AgentSystemError::InvalidTranscript => "the server rejected the transcript",
            AgentSystemError::ProjectNotFound => "the project was not found",
            AgentSystemError::InvalidSignature => {
                "the server rejected the request signature (check the system clock)"
            }
            AgentSystemError::ImageStoreFailed => "the server could not store the images",
        };
        f.write_str(text)
    }
}

impl std::error::Error for AgentSystemError {}
