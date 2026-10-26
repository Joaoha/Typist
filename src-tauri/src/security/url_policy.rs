//! Validation of post-processing provider endpoints.
//!
//! Every outbound request to a provider goes through a [`ProviderEndpoint`],
//! which can only be built from a URL that passes [`parse_provider_base_url`]:
//!
//! - `https://` is required, except plain `http://` to an explicit loopback
//!   host (`localhost`, `127.0.0.0/8`, `::1`) for local servers such as Ollama.
//! - No embedded credentials (`user:pass@`), query string or fragment.
//! - Request URLs are derived with [`ProviderEndpoint::endpoint_url`], which
//!   refuses any path that would leave the configured origin.
//!
//! The canonical origin (`scheme://host[:port]`) is what API keys are bound to
//! in [`super::secret_store`], so a key saved for one destination is never
//! sent to another.

use std::fmt;
use std::net::IpAddr;
use url::{Host, Url};

const MAX_URL_LEN: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlPolicyError {
    Empty,
    TooLong,
    Unparseable,
    UnsupportedScheme,
    MissingHost,
    EmbeddedCredentials,
    QueryOrFragment,
    InsecureNonLoopback,
    InvalidEndpointPath,
    OriginChanged,
}

impl fmt::Display for UrlPolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Messages intentionally never echo the URL: a pasted value can carry
        // credentials (`https://user:key@host`).
        let msg = match self {
            UrlPolicyError::Empty => "The provider URL is empty.",
            UrlPolicyError::TooLong => "The provider URL is too long.",
            UrlPolicyError::Unparseable => "The provider URL is not a valid URL.",
            UrlPolicyError::UnsupportedScheme => "The provider URL must start with https://.",
            UrlPolicyError::MissingHost => "The provider URL has no host name.",
            UrlPolicyError::EmbeddedCredentials => {
                "The provider URL must not contain a user name or password; enter the API key separately."
            }
            UrlPolicyError::QueryOrFragment => {
                "The provider URL must not contain a query string or fragment."
            }
            UrlPolicyError::InsecureNonLoopback => {
                "Plain http:// is only allowed for this computer (localhost, 127.0.0.1 or ::1). Use https:// for other hosts."
            }
            UrlPolicyError::InvalidEndpointPath => "Invalid provider endpoint path.",
            UrlPolicyError::OriginChanged => {
                "The request would leave the configured provider origin."
            }
        };
        f.write_str(msg)
    }
}

impl std::error::Error for UrlPolicyError {}

/// A validated provider base URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderEndpoint {
    base: Url,
    origin: String,
}

impl ProviderEndpoint {
    /// Canonical origin, e.g. `https://api.openai.com` or `http://localhost:11434`.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Canonical base URL without a trailing slash.
    pub fn base_url(&self) -> String {
        self.base.as_str().trim_end_matches('/').to_string()
    }

    /// True for plain loopback endpoints (`localhost`, `127.0.0.0/8`, `::1`).
    pub fn is_loopback(&self) -> bool {
        self.base
            .host()
            .map(|h| is_loopback_host(&h))
            .unwrap_or(false)
    }

    /// Build the URL for a fixed API path such as `/chat/completions` or
    /// `/models`. The path must be a plain absolute path; the result is
    /// re-checked so it can never point at a different origin.
    pub fn endpoint_url(&self, path: &str) -> Result<Url, UrlPolicyError> {
        if !path.starts_with('/')
            || path.starts_with("//")
            || path.contains('?')
            || path.contains('#')
            || path.contains('\\')
            || path.contains("://")
            || path.split('/').any(|seg| seg == ".." || seg == ".")
        {
            return Err(UrlPolicyError::InvalidEndpointPath);
        }
        let joined = format!("{}{}", self.base_url(), path);
        let url = Url::parse(&joined).map_err(|_| UrlPolicyError::InvalidEndpointPath)?;
        if url.origin().ascii_serialization() != self.origin {
            return Err(UrlPolicyError::OriginChanged);
        }
        Ok(url)
    }
}

/// True for `localhost`, any `127.0.0.0/8` address and `::1`.
///
/// Sub-domains of `localhost` are deliberately not treated as loopback: their
/// resolution depends on the system resolver.
pub fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(d) => d.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => IpAddr::V4(*ip).is_loopback(),
        Host::Ipv6(ip) => IpAddr::V6(*ip).is_loopback(),
    }
}

/// Validate and canonicalise a provider base URL.
pub fn parse_provider_base_url(raw: &str) -> Result<ProviderEndpoint, UrlPolicyError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(UrlPolicyError::Empty);
    }
    if raw.len() > MAX_URL_LEN {
        return Err(UrlPolicyError::TooLong);
    }
    let url = Url::parse(raw).map_err(|_| UrlPolicyError::Unparseable)?;

    match url.scheme() {
        "https" | "http" => {}
        _ => return Err(UrlPolicyError::UnsupportedScheme),
    }
    if url.cannot_be_a_base() {
        return Err(UrlPolicyError::Unparseable);
    }
    let host = url.host().ok_or(UrlPolicyError::MissingHost)?;
    if let Host::Domain(d) = &host {
        if d.is_empty() {
            return Err(UrlPolicyError::MissingHost);
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(UrlPolicyError::EmbeddedCredentials);
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(UrlPolicyError::QueryOrFragment);
    }
    if url.scheme() == "http" && !is_loopback_host(&host) {
        return Err(UrlPolicyError::InsecureNonLoopback);
    }

    let origin = url.origin().ascii_serialization();
    // Re-parse the canonical form with the trailing slash removed so the
    // stored value and the comparison key are stable.
    let mut base = url.clone();
    let trimmed_path = base.path().trim_end_matches('/').to_string();
    base.set_path(if trimmed_path.is_empty() {
        "/"
    } else {
        &trimmed_path
    });
    Ok(ProviderEndpoint { base, origin })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_https_and_canonicalises() {
        let ep = parse_provider_base_url("  HTTPS://API.OpenAI.com:443/v1/  ").unwrap();
        assert_eq!(ep.origin(), "https://api.openai.com");
        assert_eq!(ep.base_url(), "https://api.openai.com/v1");
        assert!(!ep.is_loopback());
    }

    #[test]
    fn accepts_loopback_http() {
        for raw in [
            "http://localhost:11434/v1",
            "http://LOCALHOST:8080",
            "http://127.0.0.1:1234/v1",
            "http://127.10.0.1/v1",
            "http://[::1]:11434/v1",
        ] {
            let ep = parse_provider_base_url(raw).unwrap_or_else(|e| panic!("{raw}: {e}"));
            assert!(ep.is_loopback(), "{raw}");
        }
    }

    #[test]
    fn rejects_insecure_and_malformed_urls() {
        let cases = [
            ("", UrlPolicyError::Empty),
            ("not a url", UrlPolicyError::Unparseable),
            ("ftp://example.com", UrlPolicyError::UnsupportedScheme),
            ("file:///etc/passwd", UrlPolicyError::UnsupportedScheme),
            ("javascript:alert(1)", UrlPolicyError::UnsupportedScheme),
            ("http://example.com/v1", UrlPolicyError::InsecureNonLoopback),
            (
                "http://192.168.1.10:11434/v1",
                UrlPolicyError::InsecureNonLoopback,
            ),
            ("http://10.0.0.1/v1", UrlPolicyError::InsecureNonLoopback),
            ("http://0.0.0.0:11434", UrlPolicyError::InsecureNonLoopback),
            (
                "http://localhost.evil.com/v1",
                UrlPolicyError::InsecureNonLoopback,
            ),
            (
                "http://app.localhost/v1",
                UrlPolicyError::InsecureNonLoopback,
            ),
            (
                "http://[::ffff:8.8.8.8]/",
                UrlPolicyError::InsecureNonLoopback,
            ),
            (
                "https://user:pw@example.com/v1",
                UrlPolicyError::EmbeddedCredentials,
            ),
            (
                "https://key@example.com/v1",
                UrlPolicyError::EmbeddedCredentials,
            ),
            (
                "https://example.com/v1?key=abc",
                UrlPolicyError::QueryOrFragment,
            ),
            ("https://example.com/v1#x", UrlPolicyError::QueryOrFragment),
        ];
        for (raw, expected) in cases {
            assert_eq!(parse_provider_base_url(raw), Err(expected), "{raw}");
        }
        assert_eq!(
            parse_provider_base_url(&format!("https://example.com/{}", "a".repeat(3000))),
            Err(UrlPolicyError::TooLong)
        );
    }

    #[test]
    fn error_messages_never_echo_the_url() {
        let err = parse_provider_base_url("https://alice:sk-secret@example.com").unwrap_err();
        let msg = err.to_string();
        assert!(!msg.contains("sk-secret"));
        assert!(!msg.contains("alice"));
    }

    #[test]
    fn endpoint_url_stays_on_origin() {
        let ep = parse_provider_base_url("https://api.example.com/v1").unwrap();
        assert_eq!(
            ep.endpoint_url("/chat/completions").unwrap().as_str(),
            "https://api.example.com/v1/chat/completions"
        );
        assert_eq!(
            ep.endpoint_url("/models").unwrap().as_str(),
            "https://api.example.com/v1/models"
        );
        for bad in [
            "models",
            "//evil.com/models",
            "/../../x",
            "/./models",
            "/models?x=1",
            "/models#f",
            "/https://evil.com",
            "/a\\b",
        ] {
            assert!(ep.endpoint_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn different_ports_and_schemes_are_different_origins() {
        let a = parse_provider_base_url("http://localhost:11434/v1").unwrap();
        let b = parse_provider_base_url("http://localhost:8080/v1").unwrap();
        let c = parse_provider_base_url("https://localhost:11434/v1").unwrap();
        assert_ne!(a.origin(), b.origin());
        assert_ne!(a.origin(), c.origin());
    }
}
