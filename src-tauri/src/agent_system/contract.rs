//! Wire types of the pinned `/typist/v1` connector contract (camelCase JSON).
//!
//! These mirror the "Connector contract" section of the Typist Agent System
//! spec exactly; the server is built to the same contract. Response types
//! are lenient (missing optional fields default, ids may be strings or
//! numbers) so a small server-side addition never breaks the client.

use super::types::AgentSystemTranscriptKind;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// Accept a JSON string or number and keep it as a string.
fn string_or_number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    match Value::deserialize(deserializer)? {
        Value::String(s) => Ok(s),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(serde::de::Error::custom("expected a string or a number")),
    }
}

/// `expiresAt` may be ISO 8601 or unix time (seconds or milliseconds).
/// Returns unix milliseconds.
pub fn parse_timestamp_ms(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().map(|v| {
            // Anything below ~2286-11-20 in seconds is treated as seconds.
            if v < 10_000_000_000 {
                v.saturating_mul(1000)
            } else {
                v
            }
        }),
        Value::String(s) => chrono::DateTime::parse_from_rfc3339(s.trim())
            .ok()
            .map(|d| d.timestamp_millis()),
        _ => None,
    }
}

// ---- pairing -------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairStartRequest {
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairStartResponse {
    #[serde(deserialize_with = "string_or_number")]
    pub pairing_id: String,
    pub user_code: String,
    pub poll_secret: String,
    #[serde(default)]
    pub expires_at: Value,
    pub verification_url: String,
    #[serde(default)]
    pub poll_interval_ms: Option<u64>,
}

/// Default and bounds for the pairing poll interval.
pub const DEFAULT_POLL_INTERVAL_MS: u64 = 3000;
const MIN_POLL_INTERVAL_MS: u64 = 1000;
const MAX_POLL_INTERVAL_MS: u64 = 30_000;

/// The server's suggested poll interval, kept within sane bounds.
pub fn poll_interval_ms(suggested: Option<u64>) -> u32 {
    let ms = suggested
        .unwrap_or(DEFAULT_POLL_INTERVAL_MS)
        .clamp(MIN_POLL_INTERVAL_MS, MAX_POLL_INTERVAL_MS);
    u32::try_from(ms).unwrap_or(3000)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairCompleteRequest {
    pub pairing_id: String,
    pub poll_secret: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireUser {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairCompleteResponse {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub device_id: Option<Value>,
    #[serde(default)]
    pub device_secret: Option<String>,
    #[serde(default)]
    pub user: Option<WireUser>,
}

// ---- signed routes -------------------------------------------------------

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireDevice {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub paired_at: Value,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeResponse {
    #[serde(default)]
    pub user: WireUser,
    #[serde(default)]
    pub device: Option<WireDevice>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireProject {
    #[serde(deserialize_with = "string_or_number")]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub project_knowledge_enabled: bool,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectsResponse {
    #[serde(default)]
    pub projects: Vec<WireProject>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WireImage {
    #[serde(rename = "ref")]
    pub ref_id: String,
    pub mime_type: String,
    pub data_base64: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset_seconds: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptRequest {
    pub project_id: String,
    pub kind: AgentSystemTranscriptKind,
    pub title: String,
    pub markdown: String,
    /// ISO 8601.
    pub recorded_at: String,
    pub duration_seconds: u64,
    pub external_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub participants: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<WireImage>>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptResponse {
    #[serde(deserialize_with = "string_or_number")]
    pub transcript_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub project_knowledge: bool,
    #[serde(default)]
    pub url: String,
}

/// `502 {error:"ingest_failed", transcriptId, url}`: the transcript record
/// was kept but could not be embedded into Project Knowledge.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestFailedResponse {
    #[serde(default)]
    pub error: String,
    #[serde(deserialize_with = "string_or_number")]
    pub transcript_id: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireCalendarEvent {
    #[serde(deserialize_with = "string_or_number")]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub start: String,
    #[serde(default)]
    pub end: String,
    #[serde(default)]
    pub join_url: Option<String>,
    #[serde(default)]
    pub provider: String,
    /// Invitees, when the server reports them (older servers do not).
    #[serde(default, deserialize_with = "null_as_default")]
    pub attendees: Vec<WireAttendee>,
    /// Whether the event is an online meeting (Teams, Zoom, ...), when known.
    #[serde(default)]
    pub is_online_meeting: Option<bool>,
}

/// One invitee of a calendar event.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireAttendee {
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_organizer: bool,
    /// `accepted`, `declined`, `tentative`, `none`, ... as the calendar says.
    #[serde(default)]
    pub response: Option<String>,
}

/// A JSON `null` reads as the type's default.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarResponse {
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub events: Vec<WireCalendarEvent>,
}

/// Error bodies: only the machine-readable code is read.
#[derive(Clone, Default, Deserialize)]
pub struct ErrorBody {
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn transcript_request_uses_contract_field_names() {
        let req = TranscriptRequest {
            project_id: "p1".into(),
            kind: AgentSystemTranscriptKind::Meeting,
            title: "Standup".into(),
            markdown: "# Standup".into(),
            recorded_at: "2026-11-27T09:00:00Z".into(),
            duration_seconds: 600,
            external_key: "typist:abc:meeting:7".into(),
            summary: Some("Short".into()),
            participants: None,
            images: Some(vec![WireImage {
                ref_id: "shot-1".into(),
                mime_type: "image/png".into(),
                data_base64: "Zm9v".into(),
                caption: Some("Slide".into()),
                offset_seconds: Some(12.5),
            }]),
        };
        let value = serde_json::to_value(&req).unwrap();
        assert_eq!(
            value,
            json!({
                "projectId": "p1",
                "kind": "meeting",
                "title": "Standup",
                "markdown": "# Standup",
                "recordedAt": "2026-11-27T09:00:00Z",
                "durationSeconds": 600,
                "externalKey": "typist:abc:meeting:7",
                "summary": "Short",
                "images": [{
                    "ref": "shot-1",
                    "mimeType": "image/png",
                    "dataBase64": "Zm9v",
                    "caption": "Slide",
                    "offsetSeconds": 12.5
                }]
            })
        );
    }

    #[test]
    fn optional_request_fields_are_omitted() {
        let req = TranscriptRequest {
            project_id: "p1".into(),
            kind: AgentSystemTranscriptKind::Dictation,
            title: "t".into(),
            markdown: "m".into(),
            recorded_at: "2026-11-27T09:00:00Z".into(),
            duration_seconds: 3,
            external_key: "k".into(),
            summary: None,
            participants: None,
            images: None,
        };
        let value = serde_json::to_value(&req).unwrap();
        let obj = value.as_object().unwrap();
        assert_eq!(obj["kind"], "dictation");
        assert!(!obj.contains_key("summary"));
        assert!(!obj.contains_key("participants"));
        assert!(!obj.contains_key("images"));
    }

    #[test]
    fn pairing_requests_use_contract_field_names() {
        let start = PairStartRequest {
            device_name: "Desk".into(),
            platform: "windows".into(),
            app_version: "1.0.0".into(),
        };
        assert_eq!(
            serde_json::to_value(&start).unwrap(),
            json!({"deviceName": "Desk", "platform": "windows", "appVersion": "1.0.0"})
        );
        let complete = PairCompleteRequest {
            pairing_id: "pr_1".into(),
            poll_secret: "ps".into(),
        };
        assert_eq!(
            serde_json::to_value(&complete).unwrap(),
            json!({"pairingId": "pr_1", "pollSecret": "ps"})
        );
    }

    #[test]
    fn responses_parse_leniently() {
        let start: PairStartResponse = serde_json::from_value(json!({
            "pairingId": 42,
            "userCode": "ABCD-EFGH",
            "pollSecret": "ps",
            "expiresAt": "2026-11-27T10:00:00.000Z",
            "verificationUrl": "https://agent.example.com/settings/devices"
        }))
        .unwrap();
        assert_eq!(start.pairing_id, "42");
        assert_eq!(
            parse_timestamp_ms(&start.expires_at),
            Some(1_795_773_600_000)
        );

        let approved: PairCompleteResponse = serde_json::from_value(json!({
            "status": "approved",
            "deviceId": "dev_1",
            "deviceSecret": "sec",
            "user": {"displayName": "Ada", "email": "ada@example.com"}
        }))
        .unwrap();
        assert_eq!(approved.status, "approved");
        assert_eq!(approved.device_secret.as_deref(), Some("sec"));

        let projects: ProjectsResponse = serde_json::from_value(json!({
            "projects": [
                {"id": "p1", "name": "One", "projectKnowledgeEnabled": true},
                {"id": 2, "name": "Two"}
            ]
        }))
        .unwrap();
        assert_eq!(projects.projects.len(), 2);
        assert!(projects.projects[0].project_knowledge_enabled);
        assert_eq!(projects.projects[1].id, "2");
        assert!(!projects.projects[1].project_knowledge_enabled);

        let sent: TranscriptResponse = serde_json::from_value(json!({
            "transcriptId": "t1",
            "status": "ingesting",
            "projectKnowledge": true,
            "url": "https://agent.example.com/p/p1/transcripts/t1"
        }))
        .unwrap();
        assert_eq!(sent.transcript_id, "t1");
        assert!(sent.project_knowledge);

        let cal: CalendarResponse =
            serde_json::from_value(json!({"connected": false, "events": []})).unwrap();
        assert!(!cal.connected);
    }

    #[test]
    fn calendar_events_parse_with_and_without_attendees() {
        let cal: CalendarResponse = serde_json::from_value(json!({
            "connected": true,
            "events": [
                {
                    "id": "e1",
                    "title": "Sync",
                    "start": "2026-11-30T09:00:00Z",
                    "end": "2026-11-30T09:30:00Z",
                    "joinUrl": "https://teams.microsoft.com/l/meetup-join/x",
                    "provider": "microsoft",
                    "isOnlineMeeting": true,
                    "attendees": [
                        {"name": "Priya Shah", "email": "priya@example.com",
                         "isOrganizer": true, "response": "accepted"},
                        {"name": null, "email": null, "isOrganizer": null},
                        {"name": "Room 4"}
                    ]
                },
                {"id": 7, "title": "Old server", "start": "", "end": "",
                 "attendees": null}
            ]
        }))
        .unwrap();
        let first = &cal.events[0];
        assert_eq!(first.is_online_meeting, Some(true));
        assert_eq!(first.attendees.len(), 3);
        assert_eq!(
            first.attendees[0],
            WireAttendee {
                name: "Priya Shah".into(),
                email: Some("priya@example.com".into()),
                is_organizer: true,
                response: Some("accepted".into()),
            }
        );
        assert_eq!(first.attendees[1], WireAttendee::default());
        assert_eq!(first.attendees[2].email, None);
        let second = &cal.events[1];
        assert_eq!(second.id, "7");
        assert!(second.attendees.is_empty());
        assert_eq!(second.is_online_meeting, None);
    }

    #[test]
    fn poll_interval_is_parsed_and_clamped() {
        let start: PairStartResponse = serde_json::from_value(json!({
            "pairingId": "p",
            "userCode": "C",
            "pollSecret": "s",
            "verificationUrl": "https://a.example",
            "pollIntervalMs": 5000
        }))
        .unwrap();
        assert_eq!(start.poll_interval_ms, Some(5000));
        assert_eq!(poll_interval_ms(start.poll_interval_ms), 5000);
        assert_eq!(poll_interval_ms(None), 3000);
        assert_eq!(poll_interval_ms(Some(10)), 1000);
        assert_eq!(poll_interval_ms(Some(600_000)), 30_000);
    }

    #[test]
    fn timestamps_in_seconds_millis_or_iso() {
        assert_eq!(
            parse_timestamp_ms(&json!(1_795_773_600)),
            Some(1_795_773_600_000)
        );
        assert_eq!(
            parse_timestamp_ms(&json!(1_795_773_600_000i64)),
            Some(1_795_773_600_000)
        );
        assert_eq!(
            parse_timestamp_ms(&json!("2026-11-27T10:00:00Z")),
            Some(1_795_773_600_000)
        );
        assert_eq!(parse_timestamp_ms(&json!("soon")), None);
        assert_eq!(parse_timestamp_ms(&Value::Null), None);
    }
}
