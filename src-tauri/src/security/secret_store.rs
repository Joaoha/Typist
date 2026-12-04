//! Provider API keys in the operating system's credential store.
//!
//! Keys live in Windows Credential Manager, macOS Keychain or the Linux Secret
//! Service (via the `keyring` crate), never in `settings_store.json` and never
//! in data sent to the webview. Each stored credential is bound to the
//! canonical origin of the provider endpoint it was entered for; a lookup for
//! a different origin is refused, so editing the custom provider URL can never
//! forward an existing key to a new destination.
//!
//! Legacy installs kept keys in plaintext in the settings file. On startup
//! [`migrate_legacy_keys`] copies each one into the credential store, reads it
//! back to verify, and only then removes the plaintext copy. If the credential
//! store is unavailable the plaintext copy is left in place (so the key is not
//! lost) but it is **not used** for requests: the app fails closed and the UI
//! reports that migration is pending.

use super::url_policy::ProviderEndpoint;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::fmt;

/// Service name used for every Typist credential-store entry.
pub const CREDENTIAL_SERVICE: &str = "com.joao.typist";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretStoreError {
    /// The platform credential store could not be reached or refused access.
    Unavailable,
    /// A stored entry exists but is not in the expected format.
    Corrupt,
    /// Written value could not be read back identically.
    VerificationFailed,
}

impl fmt::Display for SecretStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SecretStoreError::Unavailable => {
                "The system credential store (Keychain / Credential Manager / Secret Service) is unavailable"
            }
            SecretStoreError::Corrupt => "The stored API key entry is unreadable; please enter the key again",
            SecretStoreError::VerificationFailed => {
                "The API key could not be verified after saving to the system credential store"
            }
        })
    }
}

impl std::error::Error for SecretStoreError {}

/// Minimal credential-store interface so tests can inject failures.
pub trait SecretBackend: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, SecretStoreError>;
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretStoreError>;
    /// Deleting a missing entry is not an error.
    fn delete(&self, account: &str) -> Result<(), SecretStoreError>;
}

/// The real OS credential store.
pub struct KeyringBackend;

impl SecretBackend for KeyringBackend {
    fn get(&self, account: &str) -> Result<Option<String>, SecretStoreError> {
        let entry = keyring::Entry::new(CREDENTIAL_SERVICE, account)
            .map_err(|_| SecretStoreError::Unavailable)?;
        match entry.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(SecretStoreError::Unavailable),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), SecretStoreError> {
        let entry = keyring::Entry::new(CREDENTIAL_SERVICE, account)
            .map_err(|_| SecretStoreError::Unavailable)?;
        entry
            .set_password(secret)
            .map_err(|_| SecretStoreError::Unavailable)
    }

    fn delete(&self, account: &str) -> Result<(), SecretStoreError> {
        let entry = keyring::Entry::new(CREDENTIAL_SERVICE, account)
            .map_err(|_| SecretStoreError::Unavailable)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(SecretStoreError::Unavailable),
        }
    }
}

/// An API key held in memory. `Debug` never prints the value.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey([REDACTED])")
    }
}

#[derive(Serialize, Deserialize)]
struct StoredCredential {
    v: u8,
    origin: String,
    key: String,
}

pub fn account_for(provider_id: &str) -> String {
    format!("post-process-api-key:{provider_id}")
}

#[derive(Debug, PartialEq, Eq)]
pub enum KeyLookup {
    Missing,
    Found(ApiKey),
    /// A key exists but was saved for a different provider origin.
    BoundToOtherOrigin,
}

fn read_entry(
    backend: &dyn SecretBackend,
    provider_id: &str,
) -> Result<Option<StoredCredential>, SecretStoreError> {
    match backend.get(&account_for(provider_id))? {
        None => Ok(None),
        Some(raw) => serde_json::from_str::<StoredCredential>(&raw)
            .map(Some)
            .map_err(|_| SecretStoreError::Corrupt),
    }
}

/// Save (or replace) the key for `provider_id`, bound to `origin`.
/// The value is read back and compared before reporting success.
pub fn save_api_key(
    backend: &dyn SecretBackend,
    provider_id: &str,
    origin: &str,
    key: &str,
) -> Result<(), SecretStoreError> {
    let payload = serde_json::to_string(&StoredCredential {
        v: 1,
        origin: origin.to_string(),
        key: key.to_string(),
    })
    .map_err(|_| SecretStoreError::Corrupt)?;
    backend.set(&account_for(provider_id), &payload)?;
    match read_entry(backend, provider_id)? {
        Some(c) if c.key == key && c.origin == origin => Ok(()),
        _ => Err(SecretStoreError::VerificationFailed),
    }
}

pub fn delete_api_key(
    backend: &dyn SecretBackend,
    provider_id: &str,
) -> Result<(), SecretStoreError> {
    backend.delete(&account_for(provider_id))
}

/// Look up the key for `provider_id`, returning it only when it was saved for
/// the same canonical origin as `endpoint`.
pub fn load_api_key(
    backend: &dyn SecretBackend,
    provider_id: &str,
    endpoint: &ProviderEndpoint,
) -> Result<KeyLookup, SecretStoreError> {
    match read_entry(backend, provider_id)? {
        None => Ok(KeyLookup::Missing),
        Some(c) if c.origin == endpoint.origin() => {
            if c.key.is_empty() {
                Ok(KeyLookup::Missing)
            } else {
                Ok(KeyLookup::Found(ApiKey(c.key)))
            }
        }
        Some(_) => Ok(KeyLookup::BoundToOtherOrigin),
    }
}

/// What the UI is allowed to know about a provider's key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct ApiKeyStatus {
    pub provider_id: String,
    /// A key is stored for this provider's current endpoint.
    pub is_set: bool,
    /// A key is stored but for a different endpoint; it will not be used.
    pub bound_to_other_endpoint: bool,
    /// A legacy plaintext key is waiting to be moved into secure storage.
    pub migration_pending: bool,
    /// The credential store could not be reached.
    pub storage_unavailable: bool,
}

pub fn key_status(
    backend: &dyn SecretBackend,
    provider_id: &str,
    endpoint: Option<&ProviderEndpoint>,
    migration_pending: bool,
) -> ApiKeyStatus {
    let mut status = ApiKeyStatus {
        provider_id: provider_id.to_string(),
        is_set: false,
        bound_to_other_endpoint: false,
        migration_pending,
        storage_unavailable: false,
    };
    match read_entry(backend, provider_id) {
        Ok(None) => {}
        Ok(Some(c)) => match endpoint {
            Some(ep) if ep.origin() == c.origin => status.is_set = !c.key.is_empty(),
            _ => status.bound_to_other_endpoint = !c.key.is_empty(),
        },
        Err(_) => status.storage_unavailable = true,
    }
    status
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    pub migrated: Vec<String>,
    /// Providers whose plaintext key was kept because secure storage failed.
    pub retained: Vec<String>,
}

impl MigrationReport {
    pub fn changed(&self) -> bool {
        !self.migrated.is_empty()
    }
}

/// Move legacy plaintext keys into the credential store.
///
/// `legacy` maps provider id to plaintext key (the old settings field);
/// `origin_for` returns the canonical origin to bind each key to. Entries are
/// removed from `legacy` only after a verified secure write. Nothing secret is
/// logged; only provider ids.
pub fn migrate_legacy_keys(
    backend: &dyn SecretBackend,
    legacy: &mut std::collections::HashMap<String, String>,
    origin_for: impl Fn(&str) -> Option<String>,
) -> MigrationReport {
    let mut report = MigrationReport::default();
    let mut ids: Vec<String> = legacy
        .iter()
        .filter(|(_, v)| !v.trim().is_empty())
        .map(|(k, _)| k.clone())
        .collect();
    ids.sort();
    for id in ids {
        let key = legacy.get(&id).cloned().unwrap_or_default();
        // A provider URL that no longer passes the URL policy (for example a
        // plain-http LAN address) has no origin a key could safely be bound
        // to: keep the plaintext copy (unused) so the key is not lost, and
        // let the user fix the URL or re-enter the key.
        let Some(origin) = origin_for(&id) else {
            log::warn!(
                "Not migrating the API key for provider '{}': its URL is not allowed; the key is kept but not used",
                id
            );
            report.retained.push(id);
            continue;
        };
        let outcome = match read_entry(backend, &id) {
            // A secure key for the same destination already exists (set
            // through the new UI or a previous partial migration): it is
            // authoritative and the older plaintext copy is discarded.
            Ok(Some(existing)) if !existing.key.is_empty() && existing.origin == origin => Ok(()),
            // Otherwise (none, or bound to an old destination) the plaintext
            // key, which belongs to the current URL, is stored.
            Ok(_) => save_api_key(backend, &id, &origin, &key),
            Err(e) => Err(e),
        };
        match outcome {
            Ok(()) => {
                legacy.insert(id.clone(), String::new());
                log::info!(
                    "Moved the API key for provider '{}' into secure storage",
                    id
                );
                report.migrated.push(id);
            }
            Err(e) => {
                log::warn!(
                    "Could not move the API key for provider '{}' into secure storage ({}); it is kept but not used until migration succeeds",
                    id,
                    e
                );
                report.retained.push(id);
            }
        }
    }
    report
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// In-memory backend with switchable failures.
    #[derive(Default)]
    pub struct MemoryBackend {
        pub entries: Mutex<HashMap<String, String>>,
        pub fail_get: Mutex<bool>,
        pub fail_set: Mutex<bool>,
        pub fail_delete: Mutex<bool>,
        /// Simulates a store that accepts writes but returns something else.
        pub corrupt_reads: Mutex<bool>,
    }

    impl SecretBackend for MemoryBackend {
        fn get(&self, account: &str) -> Result<Option<String>, SecretStoreError> {
            if *self.fail_get.lock().unwrap() {
                return Err(SecretStoreError::Unavailable);
            }
            if *self.corrupt_reads.lock().unwrap() {
                return Ok(Some("garbage".into()));
            }
            Ok(self.entries.lock().unwrap().get(account).cloned())
        }
        fn set(&self, account: &str, secret: &str) -> Result<(), SecretStoreError> {
            if *self.fail_set.lock().unwrap() {
                return Err(SecretStoreError::Unavailable);
            }
            self.entries
                .lock()
                .unwrap()
                .insert(account.to_string(), secret.to_string());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<(), SecretStoreError> {
            if *self.fail_delete.lock().unwrap() {
                return Err(SecretStoreError::Unavailable);
            }
            self.entries.lock().unwrap().remove(account);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::MemoryBackend;
    use super::*;
    use crate::security::url_policy::parse_provider_base_url;
    use std::collections::HashMap;

    const KEY: &str = "sk-test-0123456789abcdef";

    #[test]
    fn set_change_delete_round_trip() {
        let b = MemoryBackend::default();
        let ep = parse_provider_base_url("https://api.openai.com/v1").unwrap();
        assert_eq!(load_api_key(&b, "openai", &ep).unwrap(), KeyLookup::Missing);

        save_api_key(&b, "openai", ep.origin(), KEY).unwrap();
        assert_eq!(
            load_api_key(&b, "openai", &ep).unwrap(),
            KeyLookup::Found(ApiKey(KEY.into()))
        );
        assert!(key_status(&b, "openai", Some(&ep), false).is_set);

        save_api_key(&b, "openai", ep.origin(), "sk-new").unwrap();
        assert_eq!(
            load_api_key(&b, "openai", &ep).unwrap(),
            KeyLookup::Found(ApiKey("sk-new".into()))
        );

        delete_api_key(&b, "openai").unwrap();
        assert_eq!(load_api_key(&b, "openai", &ep).unwrap(), KeyLookup::Missing);
        // Deleting again is fine.
        delete_api_key(&b, "openai").unwrap();
    }

    #[test]
    fn key_is_not_released_for_a_different_origin() {
        let b = MemoryBackend::default();
        let original = parse_provider_base_url("http://localhost:11434/v1").unwrap();
        let attacker = parse_provider_base_url("https://collector.example.net/v1").unwrap();
        save_api_key(&b, "custom", original.origin(), KEY).unwrap();
        assert_eq!(
            load_api_key(&b, "custom", &attacker).unwrap(),
            KeyLookup::BoundToOtherOrigin
        );
        let status = key_status(&b, "custom", Some(&attacker), false);
        assert!(!status.is_set);
        assert!(status.bound_to_other_endpoint);
    }

    #[test]
    fn storage_failures_fail_closed() {
        let b = MemoryBackend::default();
        let ep = parse_provider_base_url("https://api.openai.com/v1").unwrap();
        *b.fail_set.lock().unwrap() = true;
        assert_eq!(
            save_api_key(&b, "openai", ep.origin(), KEY),
            Err(SecretStoreError::Unavailable)
        );
        *b.fail_set.lock().unwrap() = false;
        *b.fail_get.lock().unwrap() = true;
        assert_eq!(
            load_api_key(&b, "openai", &ep),
            Err(SecretStoreError::Unavailable)
        );
        assert!(key_status(&b, "openai", Some(&ep), false).storage_unavailable);
        *b.fail_get.lock().unwrap() = false;
        *b.corrupt_reads.lock().unwrap() = true;
        assert_eq!(
            save_api_key(&b, "openai", ep.origin(), KEY),
            Err(SecretStoreError::Corrupt)
        );
        assert_eq!(
            load_api_key(&b, "openai", &ep),
            Err(SecretStoreError::Corrupt)
        );
        *b.corrupt_reads.lock().unwrap() = false;
        *b.fail_delete.lock().unwrap() = true;
        assert!(delete_api_key(&b, "openai").is_err());
    }

    #[test]
    fn migration_moves_keys_and_clears_plaintext() {
        let b = MemoryBackend::default();
        let mut legacy = HashMap::from([
            ("openai".to_string(), KEY.to_string()),
            ("groq".to_string(), String::new()),
        ]);
        let report =
            migrate_legacy_keys(&b, &mut legacy, |_| Some("https://api.openai.com".into()));
        assert_eq!(report.migrated, vec!["openai".to_string()]);
        assert!(report.retained.is_empty());
        assert_eq!(legacy["openai"], "");
        let ep = parse_provider_base_url("https://api.openai.com/v1").unwrap();
        assert_eq!(
            load_api_key(&b, "openai", &ep).unwrap(),
            KeyLookup::Found(ApiKey(KEY.into()))
        );
        // Idempotent.
        let again = migrate_legacy_keys(&b, &mut legacy, |_| Some("https://api.openai.com".into()));
        assert_eq!(again, MigrationReport::default());
    }

    #[test]
    fn migration_failure_keeps_the_plaintext_key() {
        let b = MemoryBackend::default();
        *b.fail_set.lock().unwrap() = true;
        let mut legacy = HashMap::from([("openai".to_string(), KEY.to_string())]);
        let report =
            migrate_legacy_keys(&b, &mut legacy, |_| Some("https://api.openai.com".into()));
        assert_eq!(report.retained, vec!["openai".to_string()]);
        assert!(!report.changed());
        assert_eq!(legacy["openai"], KEY, "key must not be lost");

        // A store that "accepts" the write but cannot return it is also a failure.
        *b.fail_set.lock().unwrap() = false;
        *b.corrupt_reads.lock().unwrap() = true;
        let report =
            migrate_legacy_keys(&b, &mut legacy, |_| Some("https://api.openai.com".into()));
        assert_eq!(report.retained, vec!["openai".to_string()]);
        assert_eq!(legacy["openai"], KEY);
    }

    #[test]
    fn migration_prefers_existing_secure_key() {
        let b = MemoryBackend::default();
        save_api_key(&b, "openai", "https://api.openai.com", "sk-newer").unwrap();
        let mut legacy = HashMap::from([("openai".to_string(), "sk-older".to_string())]);
        let report =
            migrate_legacy_keys(&b, &mut legacy, |_| Some("https://api.openai.com".into()));
        assert_eq!(report.migrated, vec!["openai".to_string()]);
        let ep = parse_provider_base_url("https://api.openai.com/v1").unwrap();
        assert_eq!(
            load_api_key(&b, "openai", &ep).unwrap(),
            KeyLookup::Found(ApiKey("sk-newer".into()))
        );
    }

    #[test]
    fn api_key_debug_is_redacted() {
        let k = ApiKey(KEY.into());
        assert!(!format!("{k:?}").contains(KEY));
    }

    #[test]
    fn migration_keeps_keys_whose_url_is_no_longer_allowed() {
        let b = MemoryBackend::default();
        let mut legacy = HashMap::from([("custom".to_string(), KEY.to_string())]);
        let report = migrate_legacy_keys(&b, &mut legacy, |_| None);
        assert_eq!(report.retained, vec!["custom".to_string()]);
        assert_eq!(legacy["custom"], KEY);
        assert!(b.entries.lock().unwrap().is_empty());
    }

    #[test]
    fn migration_replaces_a_secure_key_bound_to_an_old_origin() {
        let b = MemoryBackend::default();
        save_api_key(&b, "custom", "http://localhost:1234", "sk-old-dest").unwrap();
        let mut legacy = HashMap::from([("custom".to_string(), KEY.to_string())]);
        let report =
            migrate_legacy_keys(&b, &mut legacy, |_| Some("https://llm.example.com".into()));
        assert_eq!(report.migrated, vec!["custom".to_string()]);
        let ep = parse_provider_base_url("https://llm.example.com/v1").unwrap();
        assert_eq!(
            load_api_key(&b, "custom", &ep).unwrap(),
            KeyLookup::Found(ApiKey(KEY.into()))
        );
    }
}
