//! Sends a transform or Command Mode prompt to the configured
//! post-processing provider. Requests pass the same gate as dictation
//! post-processing (enabled, managed policy, URL policy, origin-bound key).

use super::prompt::PromptParts;
use crate::llm_client::ReasoningConfig;
use crate::security::external_gate::{
    authorize_external_request, check_processing_allowed, Purpose,
};
use crate::security::managed_policy;
use crate::security::secret_store::KeyringBackend;
use crate::settings::{AppSettings, APPLE_INTELLIGENCE_PROVIDER_ID};
use log::debug;

/// Why a completion produced no text. Messages never contain user content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionError {
    /// Post-processing is off or not set up (provider, model, key, policy).
    NotConfigured(String),
    /// The provider was reached but the request failed.
    RequestFailed(String),
    /// The provider answered with nothing usable.
    Empty,
}

impl CompletionError {
    /// Stable identifier the frontend maps to a translated message.
    pub fn kind(&self) -> &'static str {
        match self {
            CompletionError::NotConfigured(_) => "not_configured",
            CompletionError::RequestFailed(_) => "request_failed",
            CompletionError::Empty => "empty_response",
        }
    }

    pub fn detail(&self) -> Option<String> {
        match self {
            CompletionError::NotConfigured(detail) => Some(detail.clone()),
            CompletionError::RequestFailed(detail) => Some(detail.clone()),
            CompletionError::Empty => None,
        }
    }
}

/// Same reasoning overrides as dictation post-processing: rewrites do not
/// benefit from reasoning, and OpenRouter must keep it out of the reply.
fn reasoning_overrides(provider_id: &str) -> (Option<String>, Option<ReasoningConfig>) {
    match provider_id {
        "custom" => (Some("none".to_string()), None),
        "openrouter" => (
            None,
            Some(ReasoningConfig {
                effort: Some("none".to_string()),
                exclude: Some(true),
            }),
        ),
        _ => (None, None),
    }
}

fn not_configured(reason: &str) -> CompletionError {
    CompletionError::NotConfigured(reason.to_string())
}

/// Run the prompt and return the model's raw reply.
pub async fn complete(
    settings: &AppSettings,
    parts: PromptParts,
) -> Result<String, CompletionError> {
    let policy = managed_policy::current();
    let provider = settings
        .active_post_process_provider()
        .cloned()
        .ok_or_else(|| not_configured("No provider is selected"))?;
    check_processing_allowed(settings, policy, &provider.id)
        .map_err(|reason| CompletionError::NotConfigured(reason.to_string()))?;
    let model = settings
        .post_process_models
        .get(&provider.id)
        .cloned()
        .unwrap_or_default();
    if model.trim().is_empty() {
        return Err(not_configured("No model is selected for the provider"));
    }

    debug!(
        "Running a transform with provider '{}' (model: {})",
        provider.id, model
    );

    let reply = if provider.id == APPLE_INTELLIGENCE_PROVIDER_ID {
        complete_with_apple_intelligence(&model, &parts)?
    } else {
        let request = authorize_external_request(
            settings,
            policy,
            &provider,
            Purpose::Inference,
            &KeyringBackend,
        )
        .map_err(|reason| CompletionError::NotConfigured(reason.to_string()))?;
        let (reasoning_effort, reasoning) = reasoning_overrides(&provider.id);
        crate::llm_client::send_chat_completion_with_schema(
            &request,
            &model,
            parts.user,
            Some(parts.system),
            None,
            reasoning_effort,
            reasoning,
        )
        .await
        .map_err(|e| CompletionError::RequestFailed(e.to_string()))?
        .unwrap_or_default()
    };

    if reply.trim().is_empty() {
        return Err(CompletionError::Empty);
    }
    Ok(reply)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn complete_with_apple_intelligence(
    model: &str,
    parts: &PromptParts,
) -> Result<String, CompletionError> {
    if !crate::apple_intelligence::check_apple_intelligence_availability() {
        let reason = "Apple Intelligence is not available on this device";
        return Err(not_configured(reason));
    }
    let token_limit = model.trim().parse::<i32>().unwrap_or(0);
    crate::apple_intelligence::process_text_with_system_prompt(
        &parts.system,
        &parts.user,
        token_limit,
    )
    .map_err(|e| CompletionError::RequestFailed(e.to_string()))
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn complete_with_apple_intelligence(
    _model: &str,
    _parts: &PromptParts,
) -> Result<String, CompletionError> {
    let reason = "Apple Intelligence is not available on this platform";
    Err(not_configured(reason))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::get_default_settings;

    fn parts() -> PromptParts {
        PromptParts {
            system: "system".to_string(),
            user: "user".to_string(),
        }
    }

    #[test]
    fn nothing_is_sent_while_post_processing_is_off() {
        let settings = get_default_settings();
        assert!(!settings.post_process_enabled);
        let result = tauri::async_runtime::block_on(complete(&settings, parts()));
        let error = result.unwrap_err();
        assert_eq!(error.kind(), "not_configured");
    }

    #[test]
    fn a_missing_model_is_reported_as_not_configured() {
        let mut settings = get_default_settings();
        settings.post_process_enabled = true;
        settings.post_process_provider_id = "custom".to_string();
        let models = &mut settings.post_process_models;
        models.insert("custom".into(), String::new());
        let result = tauri::async_runtime::block_on(complete(&settings, parts()));
        assert_eq!(result.unwrap_err().kind(), "not_configured");
    }

    #[test]
    fn error_kinds_are_stable() {
        let failed = CompletionError::RequestFailed("HTTP 500".to_string());
        assert_eq!(failed.kind(), "request_failed");
        assert_eq!(failed.detail().as_deref(), Some("HTTP 500"));
        assert_eq!(CompletionError::Empty.kind(), "empty_response");
        assert_eq!(CompletionError::Empty.detail(), None);
    }
}
