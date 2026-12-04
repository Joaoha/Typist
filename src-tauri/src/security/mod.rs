//! Security boundaries shared by the rest of the backend.
//!
//! - [`url_policy`]: validation and canonicalisation of post-processing
//!   provider endpoints (HTTPS, loopback-only HTTP, origin binding).
//! - [`redact`]: helpers that keep transcripts, prompts, vocabulary, API keys
//!   and provider response bodies out of logs and error strings.
//! - [`managed_policy`]: administrator-enforced settings (Windows HKLM policy,
//!   macOS managed preferences, Linux `/etc/typist/policy.json`) that ordinary
//!   user settings, the UI and the CLI cannot override.
//! - [`external_gate`]: the single authorisation check every outbound
//!   post-processing request (inference and model discovery) must pass.
//! - [`secret_store`]: OS credential storage for provider API keys, with
//!   migration from legacy plaintext settings.
//! - [`recording_paths`]: app-owned recording file name and path validation.

pub mod external_gate;
pub mod managed_policy;
pub mod recording_paths;
pub mod redact;
pub mod secret_store;
pub mod url_policy;
pub mod webview;

#[cfg(test)]
mod leak_tests;
