//! Webview navigation boundary.
//!
//! The app's windows only ever display the bundled frontend. Navigation to any
//! other origin is refused so a stray link or injected content cannot load a
//! remote page inside a window that has IPC access. External links are opened
//! in the user's browser through the opener plugin instead.
//!
//! This complements, rather than replaces, the content security policy and
//! capability scoping in `tauri.conf.json` / `capabilities/`.

use url::Url;

/// Development server used by `bun run tauri dev` (see `tauri.conf.json`).
const DEV_ORIGIN: &str = "http://localhost:1420";

/// Whether a webview may navigate to `url`.
///
/// Allowed: the app's own custom protocol (`tauri://localhost` on macOS and
/// Linux, `http(s)://tauri.localhost` on Windows/Android, with the exact host,
/// not a prefix match), `about:blank`, and the Vite dev server in debug
/// builds only.
pub fn is_allowed_navigation(url: &Url, dev_build: bool) -> bool {
    match url.scheme() {
        "tauri" => url.host_str() == Some("localhost"),
        "about" => url.as_str() == "about:blank",
        "http" | "https" => {
            if url.host_str() == Some("tauri.localhost") && url.port().is_none() {
                return true;
            }
            dev_build && url.origin().ascii_serialization() == DEV_ORIGIN
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn app_origins_are_allowed() {
        for s in [
            "tauri://localhost/",
            "tauri://localhost/index.html#/settings",
            "http://tauri.localhost/",
            "https://tauri.localhost/history",
            "about:blank",
        ] {
            assert!(is_allowed_navigation(&u(s), false), "{s}");
        }
        assert!(is_allowed_navigation(&u("http://localhost:1420/"), true));
    }

    #[test]
    fn remote_and_lookalike_origins_are_refused() {
        for s in [
            "https://example.com/",
            "http://tauri.localhost.evil.com/",
            "http://tauri.evil.com/",
            "https://evil.com/tauri.localhost",
            "tauri://evil/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
            "http://localhost:1420/",
            "http://tauri.localhost:8080/",
        ] {
            assert!(!is_allowed_navigation(&u(s), false), "{s}");
        }
        // Even in dev builds only the exact dev server origin is allowed.
        assert!(!is_allowed_navigation(&u("http://localhost:1421/"), true));
    }

    const TAURI_CONF: &str = include_str!("../../tauri.conf.json");
    const DEFAULT_CAPABILITY: &str = include_str!("../../capabilities/default.json");

    #[test]
    fn csp_is_enabled_and_restrictive() {
        let conf: serde_json::Value = serde_json::from_str(TAURI_CONF).unwrap();
        let security = &conf["app"]["security"];
        let csp_value = &security["csp"];
        assert!(
            !csp_value.is_null(),
            "app.security.csp must be set (not null)"
        );
        let csp = match csp_value {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Object(map) => map
                .iter()
                .map(|(k, v)| format!("{k} {}", v.as_str().unwrap_or_default()))
                .collect::<Vec<_>>()
                .join("; "),
            _ => panic!("unexpected csp format"),
        };
        // Only style-src may opt out of Tauri's nonce injection.
        assert_eq!(
            security["dangerousDisableAssetCspModification"],
            serde_json::json!(["style-src"])
        );
        for directive in [
            "default-src 'self'",
            "script-src 'self'",
            "object-src 'none'",
            "base-uri 'none'",
            "frame-ancestors 'none'",
            "form-action 'none'",
        ] {
            assert!(csp.contains(directive), "CSP is missing `{directive}`");
        }
        assert!(!csp.contains("'unsafe-eval'"));
        assert!(!csp.contains("script-src 'self' 'unsafe-inline'"));
        // No remote origins anywhere in the policy.
        assert!(!csp.contains("https:") && !csp.contains("http://*"));
    }

    #[test]
    fn asset_protocol_scope_is_not_global() {
        let conf: serde_json::Value = serde_json::from_str(TAURI_CONF).unwrap();
        let scope = &conf["app"]["security"]["assetProtocol"]["scope"];
        let allow = scope["allow"].as_array().cloned().unwrap_or_default();
        for entry in &allow {
            let s = entry.as_str().unwrap_or_default();
            assert!(
                s != "**" && s != "*" && !s.ends_with("/**"),
                "asset scope too broad: {s}"
            );
        }
        assert_eq!(
            scope["requireLiteralLeadingDot"],
            serde_json::Value::Bool(true)
        );
    }

    #[test]
    fn fs_capability_is_limited_to_recordings() {
        let cap: serde_json::Value = serde_json::from_str(DEFAULT_CAPABILITY).unwrap();
        let perms = cap["permissions"].as_array().unwrap();
        for p in perms {
            if let Some(s) = p.as_str() {
                assert_ne!(s, "fs:allow-resource-read-recursive");
                // The store plugin would give the webview raw read/write of
                // settings_store.json, bypassing the settings commands' checks.
                assert!(
                    !s.starts_with("store:"),
                    "webview must not access the store: {s}"
                );
                assert!(
                    !s.starts_with("fs:allow-write") && !s.starts_with("fs:write"),
                    "webview must not get fs write access: {s}"
                );
            }
            if p["identifier"] == "fs:scope" {
                for entry in p["allow"].as_array().unwrap() {
                    let path = entry["path"].as_str().unwrap();
                    assert!(
                        path.starts_with("$APPDATA/recordings/"),
                        "fs scope too broad: {path}"
                    );
                    assert!(!path.contains("**"));
                }
            }
        }
    }
}
