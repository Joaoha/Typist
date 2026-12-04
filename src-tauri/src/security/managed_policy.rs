//! Administrator-enforced ("managed") policy.
//!
//! Managed policy is read once at startup from a location that ordinary users
//! cannot write, and always wins over user settings (`settings_store.json`),
//! the UI and CLI flags. Precedence, highest first:
//!
//! 1. Managed policy (this module)
//! 2. CLI flags (runtime-only, e.g. `--debug`), capped by policy
//! 3. User settings (UI / `settings_store.json`)
//! 4. Built-in defaults
//!
//! Sources, by platform (see `docs/enterprise/managed-policy.md`):
//!
//! - Windows: registry values under `HKLM\SOFTWARE\Policies\Typist`, then
//!   `HKCU\SOFTWARE\Policies\Typist` (both ACL-protected policy hives; a value
//!   in HKLM overrides the same value in HKCU).
//! - macOS: managed preferences for domain `com.joao.typist`, delivered by an
//!   MDM configuration profile to `/Library/Managed Preferences/` (computer
//!   level, overrides the per-user `/Library/Managed Preferences/<user>/`).
//! - Linux: `/etc/typist/policy.json` (must be owned by root).
//!
//! Failure semantics:
//! - No policy present: user settings apply unchanged.
//! - Policy present but unreadable or invalid (unknown value type, malformed
//!   file): the app **fails closed** — external processing, model downloads
//!   and update checks are disabled and logging is capped at `info` — and the
//!   UI reports that the policy is invalid. Unknown keys are ignored (logged)
//!   so newer policy templates do not break older app versions.
//!
//! Policy changes take effect the next time Typist starts.

use crate::settings::{LogLevel, RecordingRetentionPeriod};
use serde::Serialize;
use specta::Type;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Registry key / plist keys / JSON keys. Shared by every platform so one
/// document describes them all.
pub mod keys {
    pub const DISABLE_EXTERNAL_PROCESSING: &str = "DisableExternalProcessing";
    pub const ALLOWED_POST_PROCESS_PROVIDERS: &str = "AllowedPostProcessProviders";
    pub const ALLOW_CUSTOM_PROVIDER_ENDPOINT: &str = "AllowCustomProviderEndpoint";
    pub const DISABLE_UPDATE_CHECKS: &str = "DisableUpdateChecks";
    pub const DISABLE_MODEL_DOWNLOADS: &str = "DisableModelDownloads";
    pub const RECORDING_RETENTION: &str = "RecordingRetention";
    pub const MAX_HISTORY_ENTRIES: &str = "MaxHistoryEntries";
    pub const MAX_LOG_LEVEL: &str = "MaxLogLevel";
    pub const DISABLE_DEBUG_MODE: &str = "DisableDebugMode";
    pub const FORCE_LAUNCH_AT_LOGIN: &str = "ForceLaunchAtLogin";
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub const WINDOWS_POLICY_KEY: &str = r"SOFTWARE\Policies\Typist";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const MACOS_PREFERENCE_DOMAIN: &str = "com.joao.typist";
#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
pub const LINUX_POLICY_PATH: &str = "/etc/typist/policy.json";

/// A raw value read from a policy source, before validation.
#[derive(Debug, Clone, PartialEq)]
// Not every platform source produces every variant.
#[allow(dead_code)]
pub enum PolicyValue {
    Bool(bool),
    Int(i64),
    Str(String),
    List(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
// Each platform constructs only its own variant.
#[allow(dead_code)]
pub enum PolicySource {
    None,
    WindowsRegistry,
    MacosManagedPreferences,
    LinuxPolicyFile,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ManagedPolicy {
    pub source: PolicySource,
    /// Offline-only: no post-processing request may leave the device.
    pub disable_external_processing: bool,
    /// When set, only these provider ids may be used for post-processing.
    pub allowed_post_process_providers: Option<Vec<String>>,
    /// When false, the user-editable "custom" provider cannot be used.
    pub allow_custom_provider_endpoint: bool,
    pub disable_update_checks: bool,
    pub disable_model_downloads: bool,
    /// Forces the recording retention period.
    pub recording_retention: Option<RecordingRetentionPeriod>,
    /// Caps the number of unsaved history entries kept.
    pub max_history_entries: Option<u32>,
    /// Caps the file/webview log level.
    pub max_log_level: Option<LogLevel>,
    pub disable_debug_mode: bool,
    /// Registers Typist to start (hidden, in the tray) at every login and
    /// stops the user turning that off, so the shortcut always works.
    pub force_launch_at_login: bool,
    /// Set when a policy source exists but could not be used; the policy then
    /// holds fail-closed values. Contains a content-free reason.
    pub invalid_reason: Option<String>,
}

impl Default for ManagedPolicy {
    fn default() -> Self {
        Self::none()
    }
}

impl ManagedPolicy {
    /// No managed policy: user settings apply.
    pub fn none() -> Self {
        ManagedPolicy {
            source: PolicySource::None,
            disable_external_processing: false,
            allowed_post_process_providers: None,
            allow_custom_provider_endpoint: true,
            disable_update_checks: false,
            disable_model_downloads: false,
            recording_retention: None,
            max_history_entries: None,
            max_log_level: None,
            disable_debug_mode: false,
            force_launch_at_login: false,
            invalid_reason: None,
        }
    }

    /// Used when a policy source exists but is unusable.
    pub fn fail_closed(source: PolicySource, reason: impl Into<String>) -> Self {
        ManagedPolicy {
            source,
            disable_external_processing: true,
            allowed_post_process_providers: Some(Vec::new()),
            allow_custom_provider_endpoint: false,
            disable_update_checks: true,
            disable_model_downloads: true,
            recording_retention: None,
            max_history_entries: None,
            max_log_level: Some(LogLevel::Info),
            disable_debug_mode: true,
            // Not a security control: an unreadable policy should not start
            // registering login items on its own.
            force_launch_at_login: false,
            invalid_reason: Some(reason.into()),
        }
    }

    pub fn is_managed(&self) -> bool {
        self.source != PolicySource::None
    }

    /// Whether `provider_id` may be used at all under this policy.
    pub fn provider_allowed(&self, provider_id: &str) -> bool {
        if provider_id == "custom" && !self.allow_custom_provider_endpoint {
            return false;
        }
        match &self.allowed_post_process_providers {
            Some(list) => list.iter().any(|p| p == provider_id),
            None => true,
        }
    }

    /// Effective file log level: the user's choice (or Trace for `--debug`),
    /// never more verbose than the policy cap.
    pub fn effective_log_level(&self, user: LogLevel, cli_debug: bool) -> LogLevel {
        let requested = if cli_debug && !self.disable_debug_mode {
            LogLevel::Trace
        } else {
            user
        };
        match self.max_log_level {
            Some(cap) if verbosity(requested) > verbosity(cap) => cap,
            _ => requested,
        }
    }

    pub fn effective_debug_mode(&self, user: bool, cli_debug: bool) -> bool {
        !self.disable_debug_mode && (user || cli_debug)
    }

    pub fn effective_retention(
        &self,
        user_period: RecordingRetentionPeriod,
        user_limit: usize,
    ) -> (RecordingRetentionPeriod, usize) {
        let period = self.recording_retention.unwrap_or(user_period);
        let limit = match self.max_history_entries {
            Some(max) => user_limit.min(max as usize),
            None => user_limit,
        };
        (period, limit)
    }

    /// Whether Typist should be registered to launch at login.
    pub fn effective_autostart(&self, user_enabled: bool) -> bool {
        self.force_launch_at_login || user_enabled
    }

    pub fn update_checks_allowed(&self, user_enabled: bool) -> bool {
        user_enabled && !self.disable_update_checks
    }
}

fn verbosity(level: LogLevel) -> u8 {
    match level {
        LogLevel::Error => 1,
        LogLevel::Warn => 2,
        LogLevel::Info => 3,
        LogLevel::Debug => 4,
        LogLevel::Trace => 5,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyError(pub String);

fn as_bool(key: &str, v: &PolicyValue) -> Result<bool, PolicyError> {
    match v {
        PolicyValue::Bool(b) => Ok(*b),
        PolicyValue::Int(0) => Ok(false),
        PolicyValue::Int(1) => Ok(true),
        PolicyValue::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
            "1" | "true" => Ok(true),
            "0" | "false" => Ok(false),
            _ => Err(PolicyError(format!("{key} must be a boolean (0/1)"))),
        },
        _ => Err(PolicyError(format!("{key} must be a boolean (0/1)"))),
    }
}

fn as_list(key: &str, v: &PolicyValue) -> Result<Vec<String>, PolicyError> {
    let raw: Vec<String> = match v {
        PolicyValue::List(l) => l.clone(),
        // A REG_SZ / string with comma separators is accepted for tools that
        // cannot write REG_MULTI_SZ.
        PolicyValue::Str(s) => s.split(',').map(|p| p.to_string()).collect(),
        _ => return Err(PolicyError(format!("{key} must be a list of provider ids"))),
    };
    let ids: Vec<String> = raw
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if ids.iter().any(|id| {
        !id.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }) {
        return Err(PolicyError(format!(
            "{key} contains an invalid provider id"
        )));
    }
    Ok(ids)
}

fn as_retention(key: &str, v: &PolicyValue) -> Result<RecordingRetentionPeriod, PolicyError> {
    let PolicyValue::Str(s) = v else {
        return Err(PolicyError(format!("{key} must be a string")));
    };
    match s.trim().to_ascii_lowercase().as_str() {
        "never" => Ok(RecordingRetentionPeriod::Never),
        "preserve_limit" => Ok(RecordingRetentionPeriod::PreserveLimit),
        "days3" => Ok(RecordingRetentionPeriod::Days3),
        "weeks2" => Ok(RecordingRetentionPeriod::Weeks2),
        "months3" => Ok(RecordingRetentionPeriod::Months3),
        _ => Err(PolicyError(format!(
            "{key} must be one of never, preserve_limit, days3, weeks2, months3"
        ))),
    }
}

fn as_log_level(key: &str, v: &PolicyValue) -> Result<LogLevel, PolicyError> {
    let PolicyValue::Str(s) = v else {
        return Err(PolicyError(format!("{key} must be a string")));
    };
    match s.trim().to_ascii_lowercase().as_str() {
        "error" => Ok(LogLevel::Error),
        "warn" => Ok(LogLevel::Warn),
        "info" => Ok(LogLevel::Info),
        "debug" => Ok(LogLevel::Debug),
        "trace" => Ok(LogLevel::Trace),
        _ => Err(PolicyError(format!(
            "{key} must be one of error, warn, info, debug, trace"
        ))),
    }
}

fn as_count(key: &str, v: &PolicyValue) -> Result<u32, PolicyError> {
    let n = match v {
        PolicyValue::Int(n) => *n,
        PolicyValue::Str(s) => s
            .trim()
            .parse::<i64>()
            .map_err(|_| PolicyError(format!("{key} must be a number")))?,
        _ => return Err(PolicyError(format!("{key} must be a number"))),
    };
    if !(0..=100_000).contains(&n) {
        return Err(PolicyError(format!("{key} must be between 0 and 100000")));
    }
    Ok(n as u32)
}

/// Validate raw policy values. Keys are matched case-insensitively (registry
/// value names are case-insensitive on Windows).
pub fn parse_policy(
    source: PolicySource,
    values: &BTreeMap<String, PolicyValue>,
) -> Result<ManagedPolicy, PolicyError> {
    let mut p = ManagedPolicy::none();
    p.source = source;
    for (raw_key, v) in values {
        let k = raw_key.as_str();
        let is = |name: &str| k.eq_ignore_ascii_case(name);
        if is(keys::DISABLE_EXTERNAL_PROCESSING) {
            p.disable_external_processing = as_bool(keys::DISABLE_EXTERNAL_PROCESSING, v)?;
        } else if is(keys::ALLOWED_POST_PROCESS_PROVIDERS) {
            p.allowed_post_process_providers =
                Some(as_list(keys::ALLOWED_POST_PROCESS_PROVIDERS, v)?);
        } else if is(keys::ALLOW_CUSTOM_PROVIDER_ENDPOINT) {
            p.allow_custom_provider_endpoint = as_bool(keys::ALLOW_CUSTOM_PROVIDER_ENDPOINT, v)?;
        } else if is(keys::DISABLE_UPDATE_CHECKS) {
            p.disable_update_checks = as_bool(keys::DISABLE_UPDATE_CHECKS, v)?;
        } else if is(keys::DISABLE_MODEL_DOWNLOADS) {
            p.disable_model_downloads = as_bool(keys::DISABLE_MODEL_DOWNLOADS, v)?;
        } else if is(keys::RECORDING_RETENTION) {
            p.recording_retention = Some(as_retention(keys::RECORDING_RETENTION, v)?);
        } else if is(keys::MAX_HISTORY_ENTRIES) {
            p.max_history_entries = Some(as_count(keys::MAX_HISTORY_ENTRIES, v)?);
        } else if is(keys::MAX_LOG_LEVEL) {
            p.max_log_level = Some(as_log_level(keys::MAX_LOG_LEVEL, v)?);
        } else if is(keys::DISABLE_DEBUG_MODE) {
            p.disable_debug_mode = as_bool(keys::DISABLE_DEBUG_MODE, v)?;
        } else if is(keys::FORCE_LAUNCH_AT_LOGIN) {
            p.force_launch_at_login = as_bool(keys::FORCE_LAUNCH_AT_LOGIN, v)?;
        } else {
            log::warn!("Ignoring unknown managed policy key '{}'", raw_key);
        }
    }
    Ok(p)
}

/// Resolve a policy from an optional raw source read. `Ok(None)` means no
/// policy is configured; `Err` means a source exists but could not be read.
pub fn resolve(
    source: PolicySource,
    read: Result<Option<BTreeMap<String, PolicyValue>>, PolicyError>,
) -> ManagedPolicy {
    match read {
        Ok(None) => ManagedPolicy::none(),
        Ok(Some(values)) => match parse_policy(source, &values) {
            Ok(p) => p,
            Err(e) => {
                log::error!("Managed policy is invalid ({}); failing closed", e.0);
                ManagedPolicy::fail_closed(source, e.0)
            }
        },
        Err(e) => {
            log::error!("Managed policy could not be read ({}); failing closed", e.0);
            ManagedPolicy::fail_closed(source, e.0)
        }
    }
}

/// Parse the JSON form used by the Linux policy file (and by tests).
#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
pub fn values_from_json(text: &str) -> Result<BTreeMap<String, PolicyValue>, PolicyError> {
    let json: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| PolicyError("policy file is not valid JSON".into()))?;
    let obj = json
        .as_object()
        .ok_or_else(|| PolicyError("policy file must contain a JSON object".into()))?;
    let mut out = BTreeMap::new();
    for (k, v) in obj {
        let value = match v {
            serde_json::Value::Bool(b) => PolicyValue::Bool(*b),
            serde_json::Value::Number(n) => PolicyValue::Int(
                n.as_i64()
                    .ok_or_else(|| PolicyError(format!("{k} must be an integer")))?,
            ),
            serde_json::Value::String(s) => PolicyValue::Str(s.clone()),
            serde_json::Value::Array(items) => PolicyValue::List(
                items
                    .iter()
                    .map(|i| {
                        i.as_str()
                            .map(|s| s.to_string())
                            .ok_or_else(|| PolicyError(format!("{k} must contain strings")))
                    })
                    .collect::<Result<_, _>>()?,
            ),
            _ => return Err(PolicyError(format!("{k} has an unsupported value type"))),
        };
        out.insert(k.clone(), value);
    }
    Ok(out)
}

#[cfg(target_os = "windows")]
fn read_platform() -> (
    PolicySource,
    Result<Option<BTreeMap<String, PolicyValue>>, PolicyError>,
) {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
    use winreg::types::FromRegValue;
    use winreg::RegKey;

    fn read_hive(
        hive: winreg::HKEY,
        out: &mut BTreeMap<String, PolicyValue>,
    ) -> Result<bool, PolicyError> {
        let key = match RegKey::predef(hive).open_subkey_with_flags(WINDOWS_POLICY_KEY, KEY_READ) {
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(_) => {
                return Err(PolicyError(
                    "policy registry key could not be opened".into(),
                ))
            }
        };
        for item in key.enum_values() {
            let (name, value) =
                item.map_err(|_| PolicyError("policy registry value could not be read".into()))?;
            let parsed = match value.vtype {
                winreg::enums::RegType::REG_DWORD => PolicyValue::Int(
                    u32::from_reg_value(&value)
                        .map_err(|_| PolicyError(format!("{name} is not a valid DWORD")))?
                        as i64,
                ),
                winreg::enums::RegType::REG_QWORD => PolicyValue::Int(
                    u64::from_reg_value(&value)
                        .map_err(|_| PolicyError(format!("{name} is not a valid QWORD")))?
                        as i64,
                ),
                winreg::enums::RegType::REG_SZ | winreg::enums::RegType::REG_EXPAND_SZ => {
                    PolicyValue::Str(
                        String::from_reg_value(&value)
                            .map_err(|_| PolicyError(format!("{name} is not a valid string")))?,
                    )
                }
                winreg::enums::RegType::REG_MULTI_SZ => PolicyValue::List(
                    Vec::<String>::from_reg_value(&value)
                        .map_err(|_| PolicyError(format!("{name} is not a valid multi-string")))?,
                ),
                _ => {
                    return Err(PolicyError(format!(
                        "{name} has an unsupported registry type"
                    )))
                }
            };
            // HKLM is read last and overwrites HKCU values of the same name;
            // registry names are case-insensitive so normalise the key.
            out.retain(|k, _| !k.eq_ignore_ascii_case(&name));
            out.insert(name, parsed);
        }
        Ok(true)
    }

    let mut values = BTreeMap::new();
    let user = read_hive(HKEY_CURRENT_USER, &mut values);
    let machine = read_hive(HKEY_LOCAL_MACHINE, &mut values);
    let result = match (user, machine) {
        (Err(e), _) | (_, Err(e)) => Err(e),
        (Ok(false), Ok(false)) => Ok(None),
        _ => Ok(Some(values)),
    };
    (PolicySource::WindowsRegistry, result)
}

#[cfg(target_os = "macos")]
fn current_username() -> Option<String> {
    // SAFETY: getpwuid returns a pointer into static storage or null; the
    // name is copied out immediately and this runs once at start-up.
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() || (*pw).pw_name.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr((*pw).pw_name)
            .to_str()
            .ok()
            .map(|s| s.to_string())
    }
}

#[cfg(target_os = "macos")]
fn read_platform() -> (
    PolicySource,
    Result<Option<BTreeMap<String, PolicyValue>>, PolicyError>,
) {
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;

    fn read_plist(
        path: &std::path::Path,
    ) -> Result<Option<BTreeMap<String, PolicyValue>>, PolicyError> {
        let meta = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(PolicyError("managed preferences could not be read".into())),
        };
        if meta.uid() != 0 {
            // Only MDM (root) writes Managed Preferences; ignore anything else.
            log::warn!("Ignoring managed preferences file not owned by root");
            return Ok(None);
        }
        let value = plist::Value::from_file(path)
            .map_err(|_| PolicyError("managed preferences file is not a valid plist".into()))?;
        let dict = value
            .as_dictionary()
            .ok_or_else(|| PolicyError("managed preferences must be a dictionary".into()))?;
        let mut out = BTreeMap::new();
        for (k, v) in dict {
            let parsed = match v {
                plist::Value::Boolean(b) => PolicyValue::Bool(*b),
                plist::Value::Integer(i) => PolicyValue::Int(
                    i.as_signed()
                        .ok_or_else(|| PolicyError(format!("{k} is out of range")))?,
                ),
                plist::Value::String(s) => PolicyValue::Str(s.clone()),
                plist::Value::Array(items) => PolicyValue::List(
                    items
                        .iter()
                        .map(|i| {
                            i.as_string()
                                .map(|s| s.to_string())
                                .ok_or_else(|| PolicyError(format!("{k} must contain strings")))
                        })
                        .collect::<Result<_, _>>()?,
                ),
                // MDM adds bookkeeping keys such as PayloadUUID; skip dates/data.
                _ => continue,
            };
            out.insert(k.clone(), parsed);
        }
        Ok(Some(out))
    }

    let base = PathBuf::from("/Library/Managed Preferences");
    let file = format!("{}.plist", MACOS_PREFERENCE_DOMAIN);
    let mut merged: Option<BTreeMap<String, PolicyValue>> = None;
    // The account name comes from the password database, not $USER, which the
    // user could change to skip a user-scoped policy.
    if let Some(user) = current_username() {
        if !user.is_empty() && !user.contains('/') && user != ".." {
            match read_plist(&base.join(&user).join(&file)) {
                Ok(Some(v)) => merged = Some(v),
                Ok(None) => {}
                Err(e) => return (PolicySource::MacosManagedPreferences, Err(e)),
            }
        }
    }
    match read_plist(&base.join(&file)) {
        Ok(Some(v)) => {
            let m = merged.get_or_insert_with(BTreeMap::new);
            for (k, val) in v {
                m.insert(k, val);
            }
        }
        Ok(None) => {}
        Err(e) => return (PolicySource::MacosManagedPreferences, Err(e)),
    }
    (PolicySource::MacosManagedPreferences, Ok(merged))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn read_platform() -> (
    PolicySource,
    Result<Option<BTreeMap<String, PolicyValue>>, PolicyError>,
) {
    (
        PolicySource::LinuxPolicyFile,
        read_linux_policy_file(std::path::Path::new(LINUX_POLICY_PATH)),
    )
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn read_linux_policy_file(
    path: &std::path::Path,
) -> Result<Option<BTreeMap<String, PolicyValue>>, PolicyError> {
    use std::os::unix::fs::MetadataExt;
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(PolicyError("policy file could not be read".into())),
    };
    if meta.uid() != 0 || meta.mode() & 0o022 != 0 {
        return Err(PolicyError(
            "policy file must be owned by root and not group/world writable".into(),
        ));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|_| PolicyError("policy file could not be read".into()))?;
    values_from_json(&text).map(Some)
}

static POLICY: OnceLock<ManagedPolicy> = OnceLock::new();

/// The process-wide managed policy (read on first use, then cached).
pub fn current() -> &'static ManagedPolicy {
    POLICY.get_or_init(|| {
        let (source, read) = read_platform();
        let policy = resolve(source, read);
        if policy.is_managed() {
            log::info!(
                "Managed policy active (source: {:?}, offline-only: {}, invalid: {})",
                policy.source,
                policy.disable_external_processing,
                policy.invalid_reason.is_some()
            );
        }
        policy
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, PolicyValue)]) -> BTreeMap<String, PolicyValue> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn missing_policy_leaves_user_settings_in_charge() {
        let p = resolve(PolicySource::WindowsRegistry, Ok(None));
        assert_eq!(p, ManagedPolicy::none());
        assert!(!p.disable_external_processing);
        assert!(p.provider_allowed("openai"));
        assert!(p.provider_allowed("custom"));
        assert!(p.update_checks_allowed(true));
    }

    #[test]
    fn offline_only_policy_parses_from_registry_style_values() {
        let p = resolve(
            PolicySource::WindowsRegistry,
            Ok(Some(map(&[
                ("disableexternalprocessing", PolicyValue::Int(1)),
                ("DisableUpdateChecks", PolicyValue::Int(1)),
                ("DisableModelDownloads", PolicyValue::Int(0)),
                ("RecordingRetention", PolicyValue::Str("days3".into())),
                ("MaxHistoryEntries", PolicyValue::Int(10)),
                ("MaxLogLevel", PolicyValue::Str("warn".into())),
                (
                    "AllowedPostProcessProviders",
                    PolicyValue::List(vec!["apple_intelligence".into()]),
                ),
            ]))),
        );
        assert!(p.invalid_reason.is_none());
        assert!(p.disable_external_processing);
        assert!(p.disable_update_checks);
        assert!(!p.disable_model_downloads);
        assert_eq!(p.recording_retention, Some(RecordingRetentionPeriod::Days3));
        assert!(p.provider_allowed("apple_intelligence"));
        assert!(!p.provider_allowed("openai"));
        assert!(!p.update_checks_allowed(true));
        assert_eq!(
            p.effective_retention(RecordingRetentionPeriod::Never, 50),
            (RecordingRetentionPeriod::Days3, 10)
        );
    }

    #[test]
    fn force_launch_at_login_overrides_user_opt_out() {
        let p = resolve(
            PolicySource::WindowsRegistry,
            Ok(Some(map(&[("forcelaunchatlogin", PolicyValue::Int(1))]))),
        );
        assert!(p.invalid_reason.is_none());
        assert!(p.force_launch_at_login);
        assert!(p.effective_autostart(false));

        let none = ManagedPolicy::none();
        assert!(!none.effective_autostart(false));
        assert!(none.effective_autostart(true));
        assert!(
            !ManagedPolicy::fail_closed(PolicySource::WindowsRegistry, "x").force_launch_at_login
        );
    }

    #[test]
    fn invalid_policy_fails_closed() {
        for bad in [
            map(&[("DisableExternalProcessing", PolicyValue::Int(7))]),
            map(&[(
                "DisableExternalProcessing",
                PolicyValue::Str("maybe".into()),
            )]),
            map(&[("RecordingRetention", PolicyValue::Str("forever".into()))]),
            map(&[("MaxLogLevel", PolicyValue::Int(3))]),
            map(&[("MaxHistoryEntries", PolicyValue::Int(-1))]),
            map(&[(
                "AllowedPostProcessProviders",
                PolicyValue::List(vec!["../evil".into()]),
            )]),
        ] {
            let p = resolve(PolicySource::LinuxPolicyFile, Ok(Some(bad.clone())));
            assert!(p.invalid_reason.is_some(), "{bad:?}");
            assert!(p.disable_external_processing, "{bad:?}");
            assert!(p.disable_model_downloads);
            assert!(p.disable_update_checks);
            assert!(!p.provider_allowed("openai"));
            assert!(!p.provider_allowed("custom"));
            assert_eq!(p.effective_log_level(LogLevel::Trace, true), LogLevel::Info);
        }
        let unreadable = resolve(
            PolicySource::WindowsRegistry,
            Err(PolicyError("unreadable".into())),
        );
        assert!(unreadable.disable_external_processing);
        assert!(unreadable.invalid_reason.is_some());
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let p = resolve(
            PolicySource::LinuxPolicyFile,
            Ok(Some(map(&[("SomeFutureKey", PolicyValue::Int(1))]))),
        );
        assert!(p.invalid_reason.is_none());
        assert!(p.is_managed());
        assert!(!p.disable_external_processing);
    }

    #[test]
    fn cli_debug_cannot_exceed_policy() {
        let mut p = ManagedPolicy::none();
        assert_eq!(p.effective_log_level(LogLevel::Info, true), LogLevel::Trace);
        p.max_log_level = Some(LogLevel::Info);
        assert_eq!(p.effective_log_level(LogLevel::Info, true), LogLevel::Info);
        assert_eq!(p.effective_log_level(LogLevel::Warn, false), LogLevel::Warn);
        p.disable_debug_mode = true;
        assert!(!p.effective_debug_mode(true, true));
    }

    #[test]
    fn custom_provider_can_be_disabled() {
        let p = resolve(
            PolicySource::MacosManagedPreferences,
            Ok(Some(map(&[(
                "AllowCustomProviderEndpoint",
                PolicyValue::Bool(false),
            )]))),
        );
        assert!(!p.provider_allowed("custom"));
        assert!(p.provider_allowed("openai"));
    }

    #[test]
    fn json_policy_file_parses_and_rejects_bad_types() {
        let v = values_from_json(
            r#"{"DisableExternalProcessing": true, "AllowedPostProcessProviders": ["openai"], "MaxHistoryEntries": 5}"#,
        )
        .unwrap();
        let p = parse_policy(PolicySource::LinuxPolicyFile, &v).unwrap();
        assert!(p.disable_external_processing);
        assert_eq!(p.max_history_entries, Some(5));
        assert!(values_from_json("not json").is_err());
        assert!(values_from_json("[1,2]").is_err());
        assert!(values_from_json(r#"{"A": {"nested": 1}}"#).is_err());
        assert!(values_from_json(r#"{"A": [1]}"#).is_err());
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    #[test]
    fn linux_policy_file_must_be_root_owned() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.json");
        assert_eq!(read_linux_policy_file(&missing), Ok(None));
        let file = dir.path().join("policy.json");
        std::fs::write(&file, r#"{"DisableExternalProcessing": false}"#).unwrap();
        // The test runner is not root, so a user-owned file must be refused
        // (and therefore fail closed) rather than trusted.
        let is_root = std::fs::metadata(&file)
            .map(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0)
            .unwrap_or(false);
        if !is_root {
            let p = resolve(PolicySource::LinuxPolicyFile, read_linux_policy_file(&file));
            assert!(p.invalid_reason.is_some());
            assert!(p.disable_external_processing);
        }
    }

    /// The policy templates shipped in deploy/ must only use keys and values
    /// this module accepts, so an administrator never deploys a policy that
    /// silently fails closed.
    #[test]
    fn shipped_policy_templates_are_valid() {
        const ALL_KEYS: &[&str] = &[
            keys::DISABLE_EXTERNAL_PROCESSING,
            keys::ALLOWED_POST_PROCESS_PROVIDERS,
            keys::ALLOW_CUSTOM_PROVIDER_ENDPOINT,
            keys::DISABLE_UPDATE_CHECKS,
            keys::DISABLE_MODEL_DOWNLOADS,
            keys::RECORDING_RETENTION,
            keys::MAX_HISTORY_ENTRIES,
            keys::MAX_LOG_LEVEL,
            keys::DISABLE_DEBUG_MODE,
            keys::FORCE_LAUNCH_AT_LOGIN,
        ];

        // Linux JSON example.
        let json = include_str!("../../../deploy/linux/policy.example.json");
        let p = parse_policy(
            PolicySource::LinuxPolicyFile,
            &values_from_json(json).unwrap(),
        )
        .expect("linux example policy must parse");
        assert!(p.disable_external_processing);

        // Windows .reg: parse the dword/string values it writes.
        let reg = include_str!("../../../deploy/windows/policy/typist-offline-only.reg");
        let mut values = BTreeMap::new();
        for line in reg.lines().map(str::trim) {
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let name = name.trim_matches('"');
            let value = if let Some(hex) = value.strip_prefix("dword:") {
                PolicyValue::Int(i64::from_str_radix(hex, 16).unwrap())
            } else {
                PolicyValue::Str(value.trim_matches('"').to_string())
            };
            assert!(ALL_KEYS.contains(&name), "unknown key in .reg: {name}");
            values.insert(name.to_string(), value);
        }
        let p = parse_policy(PolicySource::WindowsRegistry, &values).expect(".reg must parse");
        assert!(p.disable_external_processing && p.disable_update_checks);
        assert_eq!(p.recording_retention, Some(RecordingRetentionPeriod::Days3));

        // ADMX: every valueName is a known key, and enum values are accepted.
        let admx = include_str!("../../../deploy/windows/policy/Typist.admx");
        for chunk in admx.split("valueName=\"").skip(1) {
            let name = chunk.split('"').next().unwrap();
            assert!(ALL_KEYS.contains(&name), "unknown key in ADMX: {name}");
        }
        for chunk in admx.split("<string>").skip(1) {
            let value = chunk.split('<').next().unwrap();
            let ok = as_retention("x", &PolicyValue::Str(value.into())).is_ok()
                || as_log_level("x", &PolicyValue::Str(value.into())).is_ok();
            assert!(ok, "ADMX enum value not accepted: {value}");
        }

        // macOS preference file: every key is known (values checked on macOS
        // where the plist reader is compiled).
        let plist = include_str!("../../../deploy/macos/com.joao.typist.plist");
        for chunk in plist.split("<key>").skip(1) {
            let name = chunk.split('<').next().unwrap();
            assert!(ALL_KEYS.contains(&name), "unknown key in plist: {name}");
        }
    }
}
