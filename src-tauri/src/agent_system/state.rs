//! Persistent connector state.
//!
//! Non-secret state (install id, server override, paired device metadata,
//! last project, per-item sent records) lives in its own store file,
//! `agent_system.json`, next to the settings store. The device secret lives
//! only in the OS credential store (see [`save_credential`]), bound to the
//! server origin it was issued by, and never reaches the webview or logs.

use super::brand::Brand;
use super::codec::new_install_id;
use super::types::{AgentSystemSentItem, AgentSystemTranscriptKind, AgentSystemUser};
use crate::security::secret_store::{SecretBackend, SecretStoreError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

pub const STORE_FILE: &str = "agent_system.json";
const STATE_KEY: &str = "state";

/// Credential-store account for the paired device. Branded and unbranded
/// builds share the credential service name, so the brand is part of the
/// account and each build keeps its own pairing.
pub fn credential_account() -> String {
    let brand = match Brand::current() {
        Brand::Unbranded => "default",
        Brand::AgentPurple => "agent-purple",
        Brand::AgentX => "agentx",
    };
    format!("agent-system-device:{}", brand)
}

/// Serialises read-modify-write cycles on the store.
static STATE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedDevice {
    pub device_id: String,
    /// Canonical origin of the server that issued the device.
    pub origin: String,
    #[serde(default)]
    pub user: Option<AgentSystemUser>,
    #[serde(default)]
    pub device_name: Option<String>,
    /// Unix milliseconds.
    pub paired_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentRecord {
    /// Canonical origin of the server the item was sent to. Records from
    /// another server are kept but not shown (their links and ids belong to
    /// that server). Empty for records written before this field existed.
    #[serde(default)]
    pub origin: String,
    pub project_id: String,
    pub transcript_id: String,
    pub url: String,
    pub status: String,
    pub project_knowledge: bool,
    /// Unix milliseconds.
    pub sent_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedState {
    #[serde(default)]
    pub install_id: Option<String>,
    #[serde(default)]
    pub server_url_override: Option<String>,
    #[serde(default)]
    pub device: Option<PairedDevice>,
    #[serde(default)]
    pub last_project_id: Option<String>,
    /// Keyed by [`sent_key`].
    #[serde(default)]
    pub sent: BTreeMap<String, SentRecord>,
}

pub fn sent_key(kind: AgentSystemTranscriptKind, local_id: i64) -> String {
    format!("{}:{}", kind.as_str(), local_id)
}

fn parse_sent_key(key: &str) -> Option<(AgentSystemTranscriptKind, i64)> {
    let (kind, id) = key.split_once(':')?;
    let kind = match kind {
        "meeting" => AgentSystemTranscriptKind::Meeting,
        "dictation" => AgentSystemTranscriptKind::Dictation,
        _ => return None,
    };
    Some((kind, id.parse().ok()?))
}

impl PersistedState {
    /// The install id, generated and stored on first use.
    pub fn ensure_install_id(&mut self) -> String {
        match &self.install_id {
            Some(id) if !id.trim().is_empty() => id.clone(),
            _ => {
                let id = new_install_id();
                self.install_id = Some(id.clone());
                id
            }
        }
    }

    /// Forget the paired device and everything tied to its account: sent
    /// records for its server (and legacy records with no origin) and the
    /// last-used project. Their ids and links would be stale after pairing
    /// again, possibly as a different user.
    pub fn forget_device(&mut self) {
        if let Some(device) = self.device.take() {
            self.sent
                .retain(|_, rec| !rec.origin.is_empty() && rec.origin != device.origin);
            self.last_project_id = None;
        }
    }

    /// Sent records for the server at `origin`.
    pub fn sent_items(&self, origin: &str) -> Vec<AgentSystemSentItem> {
        self.sent
            .iter()
            .filter(|(_, rec)| rec.origin == origin)
            .filter_map(|(key, rec)| {
                let (kind, local_id) = parse_sent_key(key)?;
                Some(AgentSystemSentItem {
                    kind,
                    local_id,
                    project_id: rec.project_id.clone(),
                    transcript_id: rec.transcript_id.clone(),
                    url: rec.url.clone(),
                    status: rec.status.clone(),
                    project_knowledge: rec.project_knowledge,
                    sent_at: rec.sent_at,
                })
            })
            .collect()
    }
}

fn read(app: &AppHandle) -> PersistedState {
    match app.store(crate::portable::store_path(STORE_FILE)) {
        Ok(store) => store
            .get(STATE_KEY)
            .and_then(|v| serde_json::from_value::<PersistedState>(v).ok())
            .unwrap_or_default(),
        Err(e) => {
            log::warn!("Agent System state store unavailable: {}", e);
            PersistedState::default()
        }
    }
}

fn write(app: &AppHandle, state: &PersistedState) {
    let store = match app.store(crate::portable::store_path(STORE_FILE)) {
        Ok(store) => store,
        Err(e) => {
            log::warn!("Agent System state store unavailable: {}", e);
            return;
        }
    };
    match serde_json::to_value(state) {
        Ok(value) => {
            store.set(STATE_KEY, value);
            if let Err(e) = store.save() {
                log::warn!("Failed to save Agent System state: {}", e);
            }
        }
        Err(e) => log::warn!("Failed to serialise Agent System state: {}", e),
    }
}

/// Current state. The install id is created and saved on first read.
pub fn load(app: &AppHandle) -> PersistedState {
    update(app, |s| s.clone())
}

/// Read, modify and save the state atomically with respect to other callers.
pub fn update<T>(app: &AppHandle, f: impl FnOnce(&mut PersistedState) -> T) -> T {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut state = read(app);
    let had_install_id = state.install_id.is_some();
    state.ensure_install_id();
    let before = state.clone();
    let out = f(&mut state);
    if state != before || !had_install_id {
        write(app, &state);
    }
    out
}

// ---- device credential ---------------------------------------------------

/// The paired device's credentials. `Debug` never prints the secret.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceCredential {
    pub device_id: String,
    pub origin: String,
    secret: String,
}

impl DeviceCredential {
    pub fn new(device_id: String, origin: String, secret: String) -> Self {
        Self {
            device_id,
            origin,
            secret,
        }
    }

    pub fn secret(&self) -> &str {
        &self.secret
    }
}

impl fmt::Debug for DeviceCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCredential")
            .field("device_id", &self.device_id)
            .field("origin", &self.origin)
            .field("secret", &"[REDACTED]")
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
struct StoredCredential {
    v: u8,
    origin: String,
    device_id: String,
    secret: String,
}

fn read_credential(
    backend: &dyn SecretBackend,
) -> Result<Option<StoredCredential>, SecretStoreError> {
    match backend.get(&credential_account())? {
        None => Ok(None),
        Some(raw) => serde_json::from_str::<StoredCredential>(&raw)
            .map(Some)
            .map_err(|_| SecretStoreError::Corrupt),
    }
}

/// Save the device credential, then read it back to verify.
pub fn save_credential(
    backend: &dyn SecretBackend,
    credential: &DeviceCredential,
) -> Result<(), SecretStoreError> {
    let payload = serde_json::to_string(&StoredCredential {
        v: 1,
        origin: credential.origin.clone(),
        device_id: credential.device_id.clone(),
        secret: credential.secret.clone(),
    })
    .map_err(|_| SecretStoreError::Corrupt)?;
    backend.set(&credential_account(), &payload)?;
    match read_credential(backend)? {
        Some(c)
            if c.secret == credential.secret
                && c.origin == credential.origin
                && c.device_id == credential.device_id =>
        {
            Ok(())
        }
        _ => Err(SecretStoreError::VerificationFailed),
    }
}

/// The credential for `origin`, or `None` when there is none or it was
/// issued by a different server (it is then never sent anywhere).
pub fn load_credential(
    backend: &dyn SecretBackend,
    origin: &str,
) -> Result<Option<DeviceCredential>, SecretStoreError> {
    match read_credential(backend)? {
        Some(c) if c.origin == origin && !c.secret.is_empty() => Ok(Some(DeviceCredential {
            device_id: c.device_id,
            origin: c.origin,
            secret: c.secret,
        })),
        _ => Ok(None),
    }
}

pub fn delete_credential(backend: &dyn SecretBackend) -> Result<(), SecretStoreError> {
    backend.delete(&credential_account())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::secret_store::testing::MemoryBackend;

    fn cred(origin: &str) -> DeviceCredential {
        DeviceCredential::new("dev_1".into(), origin.into(), "s3cr3t".into())
    }

    #[test]
    fn credential_round_trip_and_origin_binding() {
        let b = MemoryBackend::default();
        assert_eq!(load_credential(&b, "https://a.example").unwrap(), None);
        save_credential(&b, &cred("https://a.example")).unwrap();
        let loaded = load_credential(&b, "https://a.example").unwrap().unwrap();
        assert_eq!(loaded.device_id, "dev_1");
        assert_eq!(loaded.secret(), "s3cr3t");
        // Never released for another server.
        assert_eq!(load_credential(&b, "https://b.example").unwrap(), None);
        delete_credential(&b).unwrap();
        assert_eq!(load_credential(&b, "https://a.example").unwrap(), None);
    }

    #[test]
    fn credential_store_failures_are_reported() {
        let b = MemoryBackend::default();
        *b.fail_set.lock().unwrap() = true;
        assert_eq!(
            save_credential(&b, &cred("https://a.example")),
            Err(SecretStoreError::Unavailable)
        );
        *b.fail_set.lock().unwrap() = false;
        *b.corrupt_reads.lock().unwrap() = true;
        assert_eq!(
            save_credential(&b, &cred("https://a.example")),
            Err(SecretStoreError::Corrupt)
        );
    }

    #[test]
    fn credential_debug_is_redacted() {
        let text = format!("{:?}", cred("https://a.example"));
        assert!(!text.contains("s3cr3t"));
    }

    #[test]
    fn install_id_is_generated_once() {
        let mut state = PersistedState::default();
        let first = state.ensure_install_id();
        assert_eq!(state.ensure_install_id(), first);
        assert_eq!(state.install_id.as_deref(), Some(first.as_str()));
    }

    #[test]
    fn sent_items_round_trip_through_keys() {
        let mut state = PersistedState::default();
        let rec = SentRecord {
            origin: "https://a.example".into(),
            project_id: "p1".into(),
            transcript_id: "t1".into(),
            url: "https://a.example/t/t1".into(),
            status: "stored".into(),
            project_knowledge: false,
            sent_at: 5,
        };
        state
            .sent
            .insert(sent_key(AgentSystemTranscriptKind::Meeting, 4), rec.clone());
        state.sent.insert("bogus".into(), rec.clone());
        let other = SentRecord {
            origin: "https://b.example".into(),
            ..rec
        };
        state
            .sent
            .insert(sent_key(AgentSystemTranscriptKind::Dictation, 9), other);
        assert!(state.sent_items("https://c.example").is_empty());
        assert_eq!(state.sent_items("https://b.example").len(), 1);
        let items = state.sent_items("https://a.example");
        assert_eq!(items.len(), 1);
        assert_eq!(state.sent.len(), 3);

        // Forgetting a device on a.example drops its records only.
        let mut forgotten = state.clone();
        forgotten.last_project_id = Some("p1".into());
        forgotten.device = Some(PairedDevice {
            device_id: "d".into(),
            origin: "https://a.example".into(),
            user: None,
            device_name: None,
            paired_at: 0,
        });
        forgotten.forget_device();
        assert!(forgotten.device.is_none());
        assert!(forgotten.last_project_id.is_none());
        assert!(forgotten.sent_items("https://a.example").is_empty());
        assert_eq!(forgotten.sent_items("https://b.example").len(), 1);
        assert_eq!(items[0].kind, AgentSystemTranscriptKind::Meeting);
        assert_eq!(items[0].local_id, 4);
        assert_eq!(items[0].transcript_id, "t1");
    }

    #[test]
    fn state_without_new_fields_still_parses() {
        let state: PersistedState = serde_json::from_str(r#"{"install_id":"x"}"#).unwrap();
        assert_eq!(state.install_id.as_deref(), Some("x"));
        assert!(state.sent.is_empty());
    }
}
