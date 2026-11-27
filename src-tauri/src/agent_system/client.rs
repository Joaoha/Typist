//! HTTP client for the `/typist/v1` connector API.
//!
//! The server URL goes through the same URL policy as post-processing
//! providers (HTTPS, or plain HTTP to loopback only; no credentials, query or
//! fragment). Redirects are never followed, so a signed request or the
//! pairing poll secret can never be forwarded to another origin. Response
//! bodies are parsed but never logged; errors are content-free codes.

use super::contract::{
    ErrorBody, IngestFailedResponse, PairCompleteRequest, PairCompleteResponse, PairStartRequest,
    PairStartResponse, TranscriptResponse, WireUser,
};
use super::signature::{signed_headers, HEADER_DEVICE, HEADER_SIGNATURE, HEADER_TIMESTAMP};
use super::state::DeviceCredential;
use super::types::AgentSystemError;
use crate::security::url_policy::{parse_provider_base_url, ProviderEndpoint};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::Method;
use serde::de::DeserializeOwned;
use std::time::Duration;
use url::Url;

/// Every route lives under this prefix. It is also the start of the signed
/// `pathWithQuery`, even when the server is mounted under a prefix.
pub const API_PREFIX: &str = "/typist/v1";

/// Server-side JSON limit for `POST /transcripts`.
pub const MAX_TRANSCRIPT_BODY_BYTES: usize = 30 * 1024 * 1024;
/// Every other `/typist` route caps request bodies at 64 KB.
pub const MAX_SMALL_BODY_BYTES: usize = 64 * 1024;
/// The only route allowed the large body limit.
const TRANSCRIPTS_ROUTE: &str = "/transcripts";

/// Body size limit the server applies to `route`.
pub fn max_body_bytes(route: &str) -> usize {
    if route == TRANSCRIPTS_ROUTE {
        MAX_TRANSCRIPT_BODY_BYTES
    } else {
        MAX_SMALL_BODY_BYTES
    }
}

pub const SHORT_TIMEOUT: Duration = Duration::from_secs(30);
pub const UPLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Validate a server URL (the deployment's API origin, optionally with a
/// path prefix such as `/api`).
pub fn parse_server_url(raw: &str) -> Result<ProviderEndpoint, AgentSystemError> {
    parse_provider_base_url(raw).map_err(|_| AgentSystemError::InvalidServerUrl)
}

/// Request URL and signed `pathWithQuery` for `route` (e.g. `/projects`).
pub fn request_target(
    endpoint: &ProviderEndpoint,
    route: &str,
    query: Option<&str>,
) -> Result<(Url, String), AgentSystemError> {
    let path = format!("{}{}", API_PREFIX, route);
    let mut url = endpoint
        .endpoint_url(&path)
        .map_err(|_| AgentSystemError::InvalidServerUrl)?;
    let mut signed = path;
    if let Some(q) = query.filter(|q| !q.is_empty()) {
        url.set_query(Some(q));
        if let Some(sent) = url.query() {
            signed.push('?');
            signed.push_str(sent);
        }
    }
    Ok((url, signed))
}

/// Map a non-success status (and the body's `error` code) to an error.
pub fn status_error(status: u16, error_code: Option<&str>) -> AgentSystemError {
    match status {
        401 if error_code == Some("device_revoked") => AgentSystemError::DeviceRevoked,
        // Bad signature, clock skew or replay: the pairing is still valid.
        401 if error_code == Some("invalid_signature") => AgentSystemError::InvalidSignature,
        401 | 403 => AgentSystemError::Unauthorized,
        // Screenshot storage failed and nothing was stored: safe to retry.
        502 if error_code == Some("image_store_failed") => AgentSystemError::ImageStoreFailed,
        404 if error_code == Some("project_not_found") => AgentSystemError::ProjectNotFound,
        400 | 422 if error_code == Some("invalid_transcript") => {
            AgentSystemError::InvalidTranscript
        }
        404 | 410 => AgentSystemError::Rejected,
        413 => AgentSystemError::PayloadTooLarge,
        429 => AgentSystemError::RateLimited,
        400..=499 => AgentSystemError::Rejected,
        _ => AgentSystemError::ServerError,
    }
}

fn transport_error(e: &reqwest::Error) -> AgentSystemError {
    if e.is_timeout() {
        AgentSystemError::Timeout
    } else {
        AgentSystemError::Network
    }
}

fn http_client(
    endpoint: &ProviderEndpoint,
    timeout: Duration,
) -> Result<reqwest::Client, AgentSystemError> {
    let mut builder = reqwest::Client::builder();
    // Plain-HTTP loopback traffic must not pass through a configured proxy.
    if endpoint.is_loopback() {
        builder = builder.no_proxy();
    }
    builder
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(timeout)
        .user_agent(format!("Typist/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| AgentSystemError::Internal)
}

struct RawResponse {
    status: u16,
    body: Vec<u8>,
}

impl RawResponse {
    fn error_code(&self) -> Option<String> {
        serde_json::from_slice::<ErrorBody>(&self.body)
            .ok()
            .and_then(|b| b.error.or(b.status))
    }

    fn parse<T: DeserializeOwned>(&self) -> Result<T, AgentSystemError> {
        serde_json::from_slice::<T>(&self.body).map_err(|_| AgentSystemError::InvalidResponse)
    }

    fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    fn into_error(self) -> AgentSystemError {
        status_error(self.status, self.error_code().as_deref())
    }
}

async fn execute(
    endpoint: &ProviderEndpoint,
    method: Method,
    route: &str,
    query: Option<&str>,
    body: Option<Vec<u8>>,
    credential: Option<&DeviceCredential>,
    timeout: Duration,
) -> Result<RawResponse, AgentSystemError> {
    let body = body.unwrap_or_default();
    if body.len() > max_body_bytes(route) {
        return Err(AgentSystemError::PayloadTooLarge);
    }
    let (url, signed_path) = request_target(endpoint, route, query)?;
    let client = http_client(endpoint, timeout)?;

    let mut request = client
        .request(method.clone(), url)
        .header(ACCEPT, "application/json");
    if !body.is_empty() {
        request = request.header(CONTENT_TYPE, "application/json");
    }
    if let Some(cred) = credential {
        let timestamp_ms = chrono::Utc::now().timestamp_millis();
        let headers = signed_headers(
            &cred.device_id,
            cred.secret(),
            timestamp_ms,
            method.as_str(),
            &signed_path,
            &body,
        );
        request = request
            .header(HEADER_DEVICE, headers.device)
            .header(HEADER_TIMESTAMP, headers.timestamp)
            .header(HEADER_SIGNATURE, headers.signature);
    }
    if !body.is_empty() {
        request = request.body(body);
    }

    let response = request.send().await.map_err(|e| transport_error(&e))?;
    let status = response.status().as_u16();
    let body = response.bytes().await.map_err(|e| transport_error(&e))?;
    if !(200..300).contains(&status) {
        log::warn!(
            "Agent System {} {} returned HTTP {}",
            method.as_str(),
            route,
            status
        );
    }
    Ok(RawResponse {
        status,
        body: body.to_vec(),
    })
}

fn to_json(value: &impl serde::Serialize) -> Result<Vec<u8>, AgentSystemError> {
    serde_json::to_vec(value).map_err(|_| AgentSystemError::Internal)
}

// ---- pairing (unsigned) --------------------------------------------------

pub async fn pair_start(
    endpoint: &ProviderEndpoint,
    request: &PairStartRequest,
) -> Result<PairStartResponse, AgentSystemError> {
    let body = to_json(request)?;
    let raw = execute(
        endpoint,
        Method::POST,
        "/pair/start",
        None,
        Some(body),
        None,
        SHORT_TIMEOUT,
    )
    .await?;
    if !raw.is_success() {
        return Err(raw.into_error());
    }
    raw.parse()
}

pub enum PairOutcome {
    Pending,
    Approved {
        device_id: String,
        device_secret: String,
        user: WireUser,
    },
    Expired,
    Denied,
}

/// Classify a `POST /pair/complete` response.
fn pair_outcome(raw: &RawResponse) -> Result<PairOutcome, AgentSystemError> {
    match raw.status {
        202 => Ok(PairOutcome::Pending),
        200 => {
            let parsed: PairCompleteResponse = raw.parse()?;
            match parsed.status.as_str() {
                "pending" => Ok(PairOutcome::Pending),
                "approved" => {
                    let device_id = match parsed.device_id {
                        Some(serde_json::Value::String(s)) => s,
                        Some(serde_json::Value::Number(n)) => n.to_string(),
                        _ => return Err(AgentSystemError::InvalidResponse),
                    };
                    let device_secret = parsed
                        .device_secret
                        .filter(|s| !s.is_empty())
                        .ok_or(AgentSystemError::InvalidResponse)?;
                    if device_id.is_empty() {
                        return Err(AgentSystemError::InvalidResponse);
                    }
                    Ok(PairOutcome::Approved {
                        device_id,
                        device_secret,
                        user: parsed.user.unwrap_or_default(),
                    })
                }
                "denied" => Ok(PairOutcome::Denied),
                "expired" => Ok(PairOutcome::Expired),
                _ => Err(AgentSystemError::InvalidResponse),
            }
        }
        410 => match raw.error_code().as_deref() {
            Some("denied") => Ok(PairOutcome::Denied),
            _ => Ok(PairOutcome::Expired),
        },
        // An unknown or already-used pairing cannot complete any more.
        404 => Ok(PairOutcome::Expired),
        status => Err(status_error(status, raw.error_code().as_deref())),
    }
}

pub async fn pair_complete(
    endpoint: &ProviderEndpoint,
    pairing_id: &str,
    poll_secret: &str,
) -> Result<PairOutcome, AgentSystemError> {
    let body = to_json(&PairCompleteRequest {
        pairing_id: pairing_id.to_string(),
        poll_secret: poll_secret.to_string(),
    })?;
    let raw = execute(
        endpoint,
        Method::POST,
        "/pair/complete",
        None,
        Some(body),
        None,
        SHORT_TIMEOUT,
    )
    .await?;
    pair_outcome(&raw)
}

// ---- signed routes -------------------------------------------------------

/// Server status recorded when the transcript was saved but could not be
/// added to Project Knowledge.
pub const STATUS_INGEST_FAILED: &str = "ingest_failed";

/// Classify a `POST /transcripts` response. A `502 ingest_failed` still
/// stored the record, so it counts as sent (with that status).
fn transcript_outcome(raw: &RawResponse) -> Result<TranscriptResponse, AgentSystemError> {
    if raw.is_success() {
        return raw.parse();
    }
    if raw.status == 502 {
        if let Ok(failed) = serde_json::from_slice::<IngestFailedResponse>(&raw.body) {
            if failed.error == STATUS_INGEST_FAILED && !failed.transcript_id.is_empty() {
                return Ok(TranscriptResponse {
                    transcript_id: failed.transcript_id,
                    status: STATUS_INGEST_FAILED.to_string(),
                    project_knowledge: false,
                    url: failed.url,
                });
            }
        }
    }
    Err(status_error(raw.status, raw.error_code().as_deref()))
}

/// Signed `POST /transcripts` with an already serialised body.
pub async fn post_transcript(
    endpoint: &ProviderEndpoint,
    credential: &DeviceCredential,
    body: Vec<u8>,
    timeout: Duration,
) -> Result<TranscriptResponse, AgentSystemError> {
    let raw = execute(
        endpoint,
        Method::POST,
        TRANSCRIPTS_ROUTE,
        None,
        Some(body),
        Some(credential),
        timeout,
    )
    .await?;
    transcript_outcome(&raw)
}

/// A signed request whose success body is parsed as `T`.
pub async fn signed_json<T: DeserializeOwned>(
    endpoint: &ProviderEndpoint,
    credential: &DeviceCredential,
    method: Method,
    route: &str,
    query: Option<&str>,
    body: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<T, AgentSystemError> {
    let raw = execute(
        endpoint,
        method,
        route,
        query,
        body,
        Some(credential),
        timeout,
    )
    .await?;
    if !raw.is_success() {
        return Err(raw.into_error());
    }
    raw.parse()
}

/// A signed request whose success body is ignored.
pub async fn signed_empty(
    endpoint: &ProviderEndpoint,
    credential: &DeviceCredential,
    method: Method,
    route: &str,
) -> Result<(), AgentSystemError> {
    let raw = execute(
        endpoint,
        method,
        route,
        None,
        None,
        Some(credential),
        SHORT_TIMEOUT,
    )
    .await?;
    if !raw.is_success() {
        return Err(raw.into_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(status: u16, body: &str) -> RawResponse {
        RawResponse {
            status,
            body: body.as_bytes().to_vec(),
        }
    }

    #[test]
    fn targets_sign_the_typist_path_even_under_a_prefix() {
        let ep = parse_server_url("https://agent.example.com/api/").unwrap();
        let (url, signed) = request_target(&ep, "/projects", None).unwrap();
        assert_eq!(
            url.as_str(),
            "https://agent.example.com/api/typist/v1/projects"
        );
        assert_eq!(signed, "/typist/v1/projects");

        let ep = parse_server_url("https://agent.example.com").unwrap();
        let (url, signed) = request_target(&ep, "/calendar/upcoming", Some("hours=12")).unwrap();
        assert_eq!(
            url.as_str(),
            "https://agent.example.com/typist/v1/calendar/upcoming?hours=12"
        );
        assert_eq!(signed, "/typist/v1/calendar/upcoming?hours=12");
    }

    #[test]
    fn server_urls_follow_the_url_policy() {
        assert!(parse_server_url("http://localhost:4000").is_ok());
        for bad in [
            "",
            "http://agent.example.com",
            "https://user:pw@agent.example.com",
            "https://agent.example.com/?x=1",
            "ftp://agent.example.com",
        ] {
            assert_eq!(
                parse_server_url(bad).err(),
                Some(AgentSystemError::InvalidServerUrl),
                "{bad}"
            );
        }
    }

    #[test]
    fn statuses_map_to_codes() {
        assert_eq!(
            status_error(401, Some("device_revoked")),
            AgentSystemError::DeviceRevoked
        );
        assert_eq!(status_error(401, None), AgentSystemError::Unauthorized);
        assert_eq!(status_error(413, None), AgentSystemError::PayloadTooLarge);
        assert_eq!(status_error(429, None), AgentSystemError::RateLimited);
        assert_eq!(status_error(422, None), AgentSystemError::Rejected);
        assert_eq!(status_error(503, None), AgentSystemError::ServerError);
        assert_eq!(status_error(302, None), AgentSystemError::ServerError);
    }

    #[test]
    fn only_transcripts_get_the_large_body_limit() {
        assert_eq!(max_body_bytes("/transcripts"), MAX_TRANSCRIPT_BODY_BYTES);
        assert_eq!(max_body_bytes("/pair/start"), MAX_SMALL_BODY_BYTES);
        assert_eq!(max_body_bytes("/device"), MAX_SMALL_BODY_BYTES);
    }

    #[test]
    fn server_error_codes_have_their_own_errors() {
        assert_eq!(
            status_error(404, Some("project_not_found")),
            AgentSystemError::ProjectNotFound
        );
        assert_eq!(
            status_error(400, Some("invalid_transcript")),
            AgentSystemError::InvalidTranscript
        );
        assert_eq!(status_error(404, None), AgentSystemError::Rejected);
        assert_eq!(
            status_error(401, Some("invalid_signature")),
            AgentSystemError::InvalidSignature
        );
        assert_eq!(status_error(401, None), AgentSystemError::Unauthorized);
    }

    #[test]
    fn ingest_failed_counts_as_sent() {
        let r = raw(
            502,
            r#"{"error":"ingest_failed","transcriptId":"t9","url":"https://a.example/t9"}"#,
        );
        let sent = transcript_outcome(&r).unwrap();
        assert_eq!(sent.transcript_id, "t9");
        assert_eq!(sent.status, STATUS_INGEST_FAILED);
        assert_eq!(sent.url, "https://a.example/t9");
        assert!(!sent.project_knowledge);

        let ok = raw(
            200,
            r#"{"transcriptId":"t1","status":"stored","projectKnowledge":false,"url":"u"}"#,
        );
        assert_eq!(transcript_outcome(&ok).unwrap().status, "stored");

        assert!(matches!(
            transcript_outcome(&raw(502, "bad gateway")),
            Err(AgentSystemError::ServerError)
        ));
        // Nothing was stored, so it is a retryable failure, not a send.
        assert!(matches!(
            transcript_outcome(&raw(502, r#"{"error":"image_store_failed"}"#)),
            Err(AgentSystemError::ImageStoreFailed)
        ));
        assert!(matches!(
            transcript_outcome(&raw(401, r#"{"error":"device_revoked"}"#)),
            Err(AgentSystemError::DeviceRevoked)
        ));
        assert!(matches!(
            transcript_outcome(&raw(404, r#"{"error":"project_not_found"}"#)),
            Err(AgentSystemError::ProjectNotFound)
        ));
    }

    #[test]
    fn revoked_devices_are_detected_from_the_body() {
        let r = raw(401, r#"{"error":"device_revoked"}"#);
        assert_eq!(r.into_error(), AgentSystemError::DeviceRevoked);
        let r = raw(401, "not json");
        assert_eq!(r.into_error(), AgentSystemError::Unauthorized);
    }

    #[test]
    fn pairing_outcomes() {
        assert!(matches!(
            pair_outcome(&raw(202, r#"{"status":"pending"}"#)),
            Ok(PairOutcome::Pending)
        ));
        let approved = raw(
            200,
            r#"{"status":"approved","deviceId":"d1","deviceSecret":"s",
                "user":{"displayName":"Ada","email":"ada@example.com"}}"#,
        );
        match pair_outcome(&approved) {
            Ok(PairOutcome::Approved {
                device_id,
                device_secret,
                user,
            }) => {
                assert_eq!(device_id, "d1");
                assert_eq!(device_secret, "s");
                assert_eq!(user.display_name.as_deref(), Some("Ada"));
            }
            _ => panic!("expected approval"),
        }
        assert!(matches!(
            pair_outcome(&raw(200, r#"{"status":"approved","deviceId":"d1"}"#)),
            Err(AgentSystemError::InvalidResponse)
        ));
        assert!(matches!(
            pair_outcome(&raw(410, r#"{"status":"denied"}"#)),
            Ok(PairOutcome::Denied)
        ));
        assert!(matches!(
            pair_outcome(&raw(410, r#"{"status":"expired"}"#)),
            Ok(PairOutcome::Expired)
        ));
        assert!(matches!(
            pair_outcome(&raw(429, "")),
            Err(AgentSystemError::RateLimited)
        ));
    }
}
