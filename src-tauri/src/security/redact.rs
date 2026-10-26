//! Keep sensitive content out of logs and error strings.
//!
//! Dictation transcripts, post-processing prompts, custom vocabulary, API keys
//! and provider response bodies must never reach the log files (which default
//! to the user's log directory and can be collected by support tooling) or
//! error strings that are logged or shown in the UI. Callers log *metadata*
//! instead: lengths, counts, provider ids and HTTP status codes.

use std::fmt;

/// Length-only description of a piece of user content, for logs.
pub fn describe_text(text: &str) -> String {
    format!("<{} chars>", text.chars().count())
}

/// Safe, content-free description of a failed provider request.
///
/// Response bodies are never captured: providers commonly echo the request
/// (including the transcript) or partial credentials in error bodies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// The provider answered with a non-success HTTP status.
    Status(u16),
    /// The provider tried to redirect; redirects are never followed because
    /// they could forward the API key and transcript to another origin.
    Redirect(u16),
    Timeout,
    Connect,
    /// Other transport-level failure (TLS, DNS, reset connection).
    Transport,
    /// The response could not be parsed as the expected JSON.
    InvalidResponse,
    /// The request was refused before being sent (policy, URL, credentials).
    Refused(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::Status(code) => {
                let hint = match code {
                    401 | 403 => " (check the API key)",
                    404 => " (check the base URL and model)",
                    429 => " (rate limited)",
                    500..=599 => " (provider error)",
                    _ => "",
                };
                write!(f, "Provider request failed with HTTP status {code}{hint}")
            }
            ProviderError::Redirect(code) => write!(
                f,
                "Provider responded with a redirect (HTTP {code}); redirects are not followed. Use the final https:// URL as the base URL."
            ),
            ProviderError::Timeout => f.write_str("Provider request timed out"),
            ProviderError::Connect => f.write_str("Could not connect to the provider"),
            ProviderError::Transport => f.write_str("Provider request failed (network or TLS error)"),
            ProviderError::InvalidResponse => f.write_str("Provider returned an unexpected response"),
            ProviderError::Refused(reason) => write!(f, "Request not sent: {reason}"),
        }
    }
}

impl std::error::Error for ProviderError {}

impl From<ProviderError> for String {
    fn from(e: ProviderError) -> Self {
        e.to_string()
    }
}

/// Map a `reqwest` error to a [`ProviderError`] without carrying its text.
/// (`reqwest::Error`'s `Display` includes the request URL and, for decode
/// errors, fragments of the body.)
pub fn classify_reqwest_error(e: &reqwest::Error) -> ProviderError {
    if e.is_timeout() {
        ProviderError::Timeout
    } else if e.is_connect() {
        ProviderError::Connect
    } else if e.is_decode() || e.is_body() {
        ProviderError::InvalidResponse
    } else if let Some(status) = e.status() {
        ProviderError::Status(status.as_u16())
    } else {
        ProviderError::Transport
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_text_reports_length_only() {
        let s = describe_text("my secret dictation");
        assert_eq!(s, "<19 chars>");
        assert!(!s.contains("secret"));
    }

    #[test]
    fn provider_errors_carry_no_content() {
        for e in [
            ProviderError::Status(401),
            ProviderError::Status(500),
            ProviderError::Redirect(302),
            ProviderError::Timeout,
            ProviderError::Connect,
            ProviderError::Transport,
            ProviderError::InvalidResponse,
        ] {
            let s = e.to_string();
            assert!(!s.is_empty());
            assert!(!s.contains("sk-"));
        }
    }
}
