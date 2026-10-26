use crate::security::external_gate::ExternalRequest;
use crate::security::redact::{classify_reqwest_error, ProviderError};
use crate::security::secret_store::ApiKey;
use crate::settings::PostProcessProvider;
use log::debug;
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE, REFERER, USER_AGENT};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Serialize)]
struct ChatMessage {
    role: String,
    content: String,
}

#[derive(Debug, Serialize)]
struct JsonSchema {
    name: String,
    strict: bool,
    schema: Value,
}

#[derive(Debug, Serialize)]
struct ResponseFormat {
    #[serde(rename = "type")]
    format_type: String,
    json_schema: JsonSchema,
}

#[derive(Debug, Serialize, Clone, Default)]
pub struct ReasoningConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude: Option<bool>,
}

#[derive(Debug, Serialize)]
struct ChatCompletionRequest {
    model: String,
    messages: Vec<ChatMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ResponseFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<ReasoningConfig>,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessageResponse,
}

#[derive(Debug, Deserialize)]
struct ChatMessageResponse {
    content: Option<String>,
}

/// Build headers for API requests based on provider type
fn build_headers(
    provider: &PostProcessProvider,
    api_key: Option<&ApiKey>,
) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();

    // Common headers
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(
        REFERER,
        HeaderValue::from_static("https://github.com/joaoha/Typist"),
    );
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static("Typist/1.0 (+https://github.com/joaoha/Typist)"),
    );
    headers.insert("X-Title", HeaderValue::from_static("Typist"));

    // Provider-specific auth headers. Header construction errors never
    // include the key value.
    if let Some(key) = api_key.filter(|k| !k.expose().is_empty()) {
        if provider.id == "anthropic" {
            let mut value = HeaderValue::from_str(key.expose())
                .map_err(|_| "The API key contains characters that are not allowed".to_string())?;
            value.set_sensitive(true);
            headers.insert("x-api-key", value);
            headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        } else {
            let mut value = HeaderValue::from_str(&format!("Bearer {}", key.expose()))
                .map_err(|_| "The API key contains characters that are not allowed".to_string())?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
    }

    Ok(headers)
}

/// Create an HTTP client for an authorised request.
///
/// Redirects are never followed: a redirect could forward the API key and the
/// transcript to an origin other than the one the key is bound to.
fn create_client(request: &ExternalRequest) -> Result<reqwest::Client, String> {
    let headers = build_headers(request.provider(), request.api_key())?;
    let mut builder = reqwest::Client::builder();
    // Plain-HTTP loopback traffic must stay on this machine: a configured
    // HTTP(S)_PROXY or system proxy would otherwise receive the key and the
    // transcript in cleartext.
    if request.endpoint().is_loopback() {
        builder = builder.no_proxy();
    }
    builder
        .default_headers(headers)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| "Failed to build HTTP client".to_string())
}

/// Turn a non-success response into a content-free error. The body is
/// discarded unread: providers often echo the prompt or transcript in it.
fn status_error(status: reqwest::StatusCode) -> ProviderError {
    if status.is_redirection() {
        ProviderError::Redirect(status.as_u16())
    } else {
        ProviderError::Status(status.as_u16())
    }
}

/// Send a chat completion request to an OpenAI-compatible API
/// Returns Ok(Some(content)) on success, Ok(None) if response has no content,
/// or Err on actual errors (HTTP, parsing, etc.)
pub async fn send_chat_completion(
    request: &ExternalRequest,
    model: &str,
    prompt: String,
    reasoning_effort: Option<String>,
    reasoning: Option<ReasoningConfig>,
) -> Result<Option<String>, ProviderError> {
    send_chat_completion_with_schema(
        request,
        model,
        prompt,
        None,
        None,
        reasoning_effort,
        reasoning,
    )
    .await
}

/// Send a chat completion request with structured output support
/// When json_schema is provided, uses structured outputs mode
/// system_prompt is used as the system message when provided
/// reasoning_effort sets the OpenAI-style top-level field (e.g., "none", "low", "medium", "high")
/// reasoning sets the OpenRouter-style nested object (effort + exclude)
pub async fn send_chat_completion_with_schema(
    request: &ExternalRequest,
    model: &str,
    user_content: String,
    system_prompt: Option<String>,
    json_schema: Option<Value>,
    reasoning_effort: Option<String>,
    reasoning: Option<ReasoningConfig>,
) -> Result<Option<String>, ProviderError> {
    let url = request
        .endpoint()
        .endpoint_url("/chat/completions")
        .map_err(|e| ProviderError::Refused(e.to_string()))?;

    debug!(
        "Sending chat completion request to provider '{}' at {}",
        request.provider().id,
        request.endpoint().origin()
    );

    let client = create_client(request).map_err(ProviderError::Refused)?;

    // Build messages vector
    let mut messages = Vec::new();

    // Add system prompt if provided
    if let Some(system) = system_prompt {
        messages.push(ChatMessage {
            role: "system".to_string(),
            content: system,
        });
    }

    // Add user message
    messages.push(ChatMessage {
        role: "user".to_string(),
        content: user_content,
    });

    // Build response_format if schema is provided
    let response_format = json_schema.map(|schema| ResponseFormat {
        format_type: "json_schema".to_string(),
        json_schema: JsonSchema {
            name: "transcription_output".to_string(),
            strict: true,
            schema,
        },
    });

    let request_body = ChatCompletionRequest {
        model: model.to_string(),
        messages,
        response_format,
        reasoning_effort,
        reasoning,
    };

    let response = client
        .post(url)
        .json(&request_body)
        .send()
        .await
        .map_err(|e| classify_reqwest_error(&e))?;

    let status = response.status();
    if !status.is_success() {
        return Err(status_error(status));
    }

    let completion: ChatCompletionResponse = response
        .json()
        .await
        .map_err(|_| ProviderError::InvalidResponse)?;

    Ok(completion
        .choices
        .first()
        .and_then(|choice| choice.message.content.clone()))
}

/// Fetch available models from an OpenAI-compatible API
/// Returns a list of model IDs
pub async fn fetch_models(request: &ExternalRequest) -> Result<Vec<String>, ProviderError> {
    let url = request
        .endpoint()
        .endpoint_url("/models")
        .map_err(|e| ProviderError::Refused(e.to_string()))?;

    debug!(
        "Fetching models from provider '{}' at {}",
        request.provider().id,
        request.endpoint().origin()
    );

    let client = create_client(request).map_err(ProviderError::Refused)?;

    let response = client
        .get(url)
        .send()
        .await
        .map_err(|e| classify_reqwest_error(&e))?;

    let status = response.status();
    if !status.is_success() {
        return Err(status_error(status));
    }

    let parsed: serde_json::Value = response
        .json()
        .await
        .map_err(|_| ProviderError::InvalidResponse)?;

    let mut models = Vec::new();

    // Handle OpenAI format: { data: [ { id: "..." }, ... ] }
    if let Some(data) = parsed.get("data").and_then(|d| d.as_array()) {
        for entry in data {
            if let Some(id) = entry.get("id").and_then(|i| i.as_str()) {
                models.push(id.to_string());
            } else if let Some(name) = entry.get("name").and_then(|n| n.as_str()) {
                models.push(name.to_string());
            }
        }
    }
    // Handle array format: [ "model1", "model2", ... ]
    else if let Some(array) = parsed.as_array() {
        for entry in array {
            if let Some(model) = entry.as_str() {
                models.push(model.to_string());
            }
        }
    }

    Ok(models)
}
