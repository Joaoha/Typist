//! The single authorisation point for outbound post-processing requests.
//!
//! [`crate::llm_client`] only accepts an [`ExternalRequest`], and the only way
//! to obtain one is [`authorize_external_request`]. Every entry point that can
//! reach a provider (recording shortcut, `--toggle-post-process` CLI flag,
//! `SIGUSR1`, history retry, meeting summaries, model discovery) therefore
//! passes the same checks:
//!
//! 1. Post-processing is enabled in user settings (defaults to off).
//! 2. Managed policy does not force offline-only operation.
//! 3. Managed policy allows this provider (allow-list, custom endpoint).
//! 4. The provider URL passes [`super::url_policy`] (HTTPS or loopback HTTP).
//! 5. The API key, if any, comes from secure storage *and* was saved for this
//!    exact origin. A pending (unmigrated) plaintext key is never used.

use super::managed_policy::ManagedPolicy;
use super::secret_store::{self, ApiKey, KeyLookup, SecretBackend};
use super::url_policy::{parse_provider_base_url, ProviderEndpoint, UrlPolicyError};
use crate::settings::{AppSettings, PostProcessProvider, APPLE_INTELLIGENCE_PROVIDER_ID};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Sending a transcript for cleanup.
    Inference,
    /// Listing the provider's models (sends the API key).
    ModelDiscovery,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateDenied {
    ProcessingDisabled,
    OfflineOnlyPolicy,
    ProviderNotAllowed,
    InvalidEndpoint(UrlPolicyError),
    /// Apple Intelligence runs on-device and is not an HTTP provider.
    NotAnHttpProvider,
    CredentialBoundToOtherEndpoint,
    LegacyCredentialPendingMigration,
    CredentialStoreUnavailable,
    MissingApiKey,
}

impl fmt::Display for GateDenied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GateDenied::ProcessingDisabled => f.write_str("AI post-processing is turned off"),
            GateDenied::OfflineOnlyPolicy => f.write_str(
                "External AI processing is disabled by your administrator (offline-only policy)",
            ),
            GateDenied::ProviderNotAllowed => {
                f.write_str("This provider is not allowed by your administrator's policy")
            }
            GateDenied::InvalidEndpoint(e) => write!(f, "{e}"),
            GateDenied::NotAnHttpProvider => f.write_str("This provider runs on-device"),
            GateDenied::CredentialBoundToOtherEndpoint => f.write_str(
                "The saved API key belongs to a different provider URL; enter the key again for this URL",
            ),
            GateDenied::LegacyCredentialPendingMigration => f.write_str(
                "The API key is waiting to be moved into the system credential store; it will not be used until that succeeds",
            ),
            GateDenied::CredentialStoreUnavailable => f.write_str(
                "The system credential store is unavailable, so the API key cannot be read",
            ),
            GateDenied::MissingApiKey => f.write_str("An API key is required for this provider"),
        }
    }
}

impl std::error::Error for GateDenied {}

/// Proof that a request passed the gate. Fields are private so it can only be
/// built here.
#[derive(Debug)]
pub struct ExternalRequest {
    provider: PostProcessProvider,
    endpoint: ProviderEndpoint,
    api_key: Option<ApiKey>,
}

impl ExternalRequest {
    pub fn provider(&self) -> &PostProcessProvider {
        &self.provider
    }
    pub fn endpoint(&self) -> &ProviderEndpoint {
        &self.endpoint
    }
    pub fn api_key(&self) -> Option<&ApiKey> {
        self.api_key.as_ref()
    }
}

/// Checks shared by HTTP and on-device providers.
pub fn check_processing_allowed(
    settings: &AppSettings,
    policy: &ManagedPolicy,
    provider_id: &str,
) -> Result<(), GateDenied> {
    if !settings.post_process_enabled {
        return Err(GateDenied::ProcessingDisabled);
    }
    if !policy.provider_allowed(provider_id) {
        return Err(GateDenied::ProviderNotAllowed);
    }
    Ok(())
}

/// True when the provider must be treated as leaving the device. Loopback
/// servers count: a local proxy can forward anywhere, so offline-only means no
/// HTTP provider at all.
fn is_network_provider(provider: &PostProcessProvider) -> bool {
    provider.id != APPLE_INTELLIGENCE_PROVIDER_ID
}

pub fn authorize_external_request(
    settings: &AppSettings,
    policy: &ManagedPolicy,
    provider: &PostProcessProvider,
    purpose: Purpose,
    secrets: &dyn SecretBackend,
) -> Result<ExternalRequest, GateDenied> {
    if !is_network_provider(provider) {
        return Err(GateDenied::NotAnHttpProvider);
    }
    check_processing_allowed(settings, policy, &provider.id)?;
    if policy.disable_external_processing {
        return Err(GateDenied::OfflineOnlyPolicy);
    }
    let endpoint =
        parse_provider_base_url(&provider.base_url).map_err(GateDenied::InvalidEndpoint)?;

    if settings
        .post_process_api_keys
        .get(&provider.id)
        .is_some_and(|k| !k.trim().is_empty())
    {
        return Err(GateDenied::LegacyCredentialPendingMigration);
    }

    let api_key = match secret_store::load_api_key(secrets, &provider.id, &endpoint) {
        Ok(KeyLookup::Found(k)) => Some(k),
        Ok(KeyLookup::Missing) => None,
        Ok(KeyLookup::BoundToOtherOrigin) => {
            return Err(GateDenied::CredentialBoundToOtherEndpoint)
        }
        Err(_) => return Err(GateDenied::CredentialStoreUnavailable),
    };

    // Hosted providers need a key; only the custom provider (typically a local
    // server) may be used without one.
    if api_key.is_none() && provider.id != "custom" {
        return Err(GateDenied::MissingApiKey);
    }

    log::debug!(
        "External request authorised: provider '{}', purpose {:?}, origin {}",
        provider.id,
        purpose,
        endpoint.origin()
    );
    Ok(ExternalRequest {
        provider: provider.clone(),
        endpoint,
        api_key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::managed_policy::{ManagedPolicy, PolicySource};
    use crate::security::secret_store::testing::MemoryBackend;
    use crate::settings::get_default_settings;

    fn enabled_settings() -> AppSettings {
        let mut s = get_default_settings();
        s.post_process_enabled = true;
        s
    }

    fn provider(s: &AppSettings, id: &str) -> PostProcessProvider {
        s.post_process_provider(id).cloned().unwrap()
    }

    #[test]
    fn external_processing_is_off_by_default() {
        let s = get_default_settings();
        assert!(!s.post_process_enabled);
        let b = MemoryBackend::default();
        let p = provider(&s, "custom");
        for purpose in [Purpose::Inference, Purpose::ModelDiscovery] {
            assert_eq!(
                authorize_external_request(&s, &ManagedPolicy::none(), &p, purpose, &b)
                    .unwrap_err(),
                GateDenied::ProcessingDisabled
            );
        }
    }

    #[test]
    fn enabled_custom_loopback_without_key_is_allowed() {
        let s = enabled_settings();
        let b = MemoryBackend::default();
        let req = authorize_external_request(
            &s,
            &ManagedPolicy::none(),
            &provider(&s, "custom"),
            Purpose::Inference,
            &b,
        )
        .unwrap();
        assert_eq!(req.endpoint().origin(), "http://localhost:11434");
        assert!(req.api_key().is_none());
    }

    #[test]
    fn offline_policy_blocks_every_http_provider_and_cannot_be_overridden() {
        let s = enabled_settings();
        let b = MemoryBackend::default();
        let mut policy = ManagedPolicy::none();
        policy.source = PolicySource::WindowsRegistry;
        policy.disable_external_processing = true;
        for p in &s.post_process_providers {
            if p.id == APPLE_INTELLIGENCE_PROVIDER_ID {
                continue;
            }
            for purpose in [Purpose::Inference, Purpose::ModelDiscovery] {
                let err = authorize_external_request(&s, &policy, p, purpose, &b).unwrap_err();
                assert_eq!(err, GateDenied::OfflineOnlyPolicy, "{}", p.id);
            }
        }
    }

    #[test]
    fn invalid_policy_fails_closed_at_the_gate() {
        let s = enabled_settings();
        let b = MemoryBackend::default();
        let policy = ManagedPolicy::fail_closed(PolicySource::LinuxPolicyFile, "bad");
        let err = authorize_external_request(
            &s,
            &policy,
            &provider(&s, "custom"),
            Purpose::Inference,
            &b,
        )
        .unwrap_err();
        assert!(matches!(
            err,
            GateDenied::ProviderNotAllowed | GateDenied::OfflineOnlyPolicy
        ));
    }

    #[test]
    fn allow_list_and_custom_endpoint_policy_are_enforced() {
        let s = enabled_settings();
        let b = MemoryBackend::default();
        let mut policy = ManagedPolicy::none();
        policy.allowed_post_process_providers = Some(vec!["openai".into()]);
        assert_eq!(
            authorize_external_request(&s, &policy, &provider(&s, "groq"), Purpose::Inference, &b)
                .unwrap_err(),
            GateDenied::ProviderNotAllowed
        );
        let mut policy = ManagedPolicy::none();
        policy.allow_custom_provider_endpoint = false;
        assert_eq!(
            authorize_external_request(
                &s,
                &policy,
                &provider(&s, "custom"),
                Purpose::ModelDiscovery,
                &b
            )
            .unwrap_err(),
            GateDenied::ProviderNotAllowed
        );
    }

    #[test]
    fn insecure_custom_url_is_refused_for_inference_and_discovery() {
        let mut s = enabled_settings();
        s.post_process_provider_mut("custom").unwrap().base_url =
            "http://203.0.113.7:8080/v1".into();
        let b = MemoryBackend::default();
        for purpose in [Purpose::Inference, Purpose::ModelDiscovery] {
            assert_eq!(
                authorize_external_request(
                    &s,
                    &ManagedPolicy::none(),
                    &provider(&s, "custom"),
                    purpose,
                    &b
                )
                .unwrap_err(),
                GateDenied::InvalidEndpoint(UrlPolicyError::InsecureNonLoopback)
            );
        }
    }

    #[test]
    fn key_is_not_forwarded_after_url_change() {
        let mut s = enabled_settings();
        let b = MemoryBackend::default();
        secret_store::save_api_key(&b, "custom", "http://localhost:11434", "sk-local").unwrap();
        s.post_process_provider_mut("custom").unwrap().base_url =
            "https://attacker.example.com/v1".into();
        for purpose in [Purpose::Inference, Purpose::ModelDiscovery] {
            assert_eq!(
                authorize_external_request(
                    &s,
                    &ManagedPolicy::none(),
                    &provider(&s, "custom"),
                    purpose,
                    &b
                )
                .unwrap_err(),
                GateDenied::CredentialBoundToOtherEndpoint
            );
        }
    }

    #[test]
    fn hosted_provider_requires_a_secure_key() {
        let mut s = enabled_settings();
        let b = MemoryBackend::default();
        let p = provider(&s, "openai");
        assert_eq!(
            authorize_external_request(&s, &ManagedPolicy::none(), &p, Purpose::ModelDiscovery, &b)
                .unwrap_err(),
            GateDenied::MissingApiKey
        );
        secret_store::save_api_key(&b, "openai", "https://api.openai.com", "sk-ok").unwrap();
        let req =
            authorize_external_request(&s, &ManagedPolicy::none(), &p, Purpose::Inference, &b)
                .unwrap();
        assert_eq!(req.api_key().unwrap().expose(), "sk-ok");

        // Unmigrated plaintext key in settings: fail closed.
        s.post_process_api_keys
            .insert("openai".into(), "sk-plaintext".into());
        assert_eq!(
            authorize_external_request(&s, &ManagedPolicy::none(), &p, Purpose::Inference, &b)
                .unwrap_err(),
            GateDenied::LegacyCredentialPendingMigration
        );
    }

    #[test]
    fn credential_store_failure_fails_closed() {
        let s = enabled_settings();
        let b = MemoryBackend::default();
        *b.fail_get.lock().unwrap() = true;
        assert_eq!(
            authorize_external_request(
                &s,
                &ManagedPolicy::none(),
                &provider(&s, "custom"),
                Purpose::Inference,
                &b
            )
            .unwrap_err(),
            GateDenied::CredentialStoreUnavailable
        );
    }

    #[test]
    fn denial_messages_contain_no_secrets() {
        let msg = GateDenied::CredentialBoundToOtherEndpoint.to_string();
        assert!(!msg.contains("sk-"));
    }
}
