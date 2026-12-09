use log::{debug, warn};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::fmt;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use crate::text_pipeline::cleanup::CleanupLevel;
use crate::text_pipeline::snippets::Snippet;
use crate::text_pipeline::style::{default_app_category_rules, AppCategoryRule, StyleTones};

pub const APPLE_INTELLIGENCE_PROVIDER_ID: &str = "apple_intelligence";
pub const APPLE_INTELLIGENCE_DEFAULT_MODEL_ID: &str = "Apple Intelligence";

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

// Custom deserializer to handle both old numeric format (1-5) and new string format ("trace", "debug", etc.)
impl<'de> Deserialize<'de> for LogLevel {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct LogLevelVisitor;

        impl<'de> Visitor<'de> for LogLevelVisitor {
            type Value = LogLevel;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a string or integer representing log level")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<LogLevel, E> {
                match value.to_lowercase().as_str() {
                    "trace" => Ok(LogLevel::Trace),
                    "debug" => Ok(LogLevel::Debug),
                    "info" => Ok(LogLevel::Info),
                    "warn" => Ok(LogLevel::Warn),
                    "error" => Ok(LogLevel::Error),
                    _ => Err(E::unknown_variant(
                        value,
                        &["trace", "debug", "info", "warn", "error"],
                    )),
                }
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<LogLevel, E> {
                match value {
                    1 => Ok(LogLevel::Trace),
                    2 => Ok(LogLevel::Debug),
                    3 => Ok(LogLevel::Info),
                    4 => Ok(LogLevel::Warn),
                    5 => Ok(LogLevel::Error),
                    _ => Err(E::invalid_value(de::Unexpected::Unsigned(value), &"1-5")),
                }
            }
        }

        deserializer.deserialize_any(LogLevelVisitor)
    }
}

impl From<LogLevel> for tauri_plugin_log::LogLevel {
    fn from(level: LogLevel) -> Self {
        match level {
            LogLevel::Trace => tauri_plugin_log::LogLevel::Trace,
            LogLevel::Debug => tauri_plugin_log::LogLevel::Debug,
            LogLevel::Info => tauri_plugin_log::LogLevel::Info,
            LogLevel::Warn => tauri_plugin_log::LogLevel::Warn,
            LogLevel::Error => tauri_plugin_log::LogLevel::Error,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Type)]
pub struct ShortcutBinding {
    pub id: String,
    pub name: String,
    pub description: String,
    pub default_binding: String,
    pub current_binding: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Type)]
pub struct LLMPrompt {
    pub id: String,
    pub name: String,
    pub prompt: String,
}

/// A user-taught exact transcription fix. `from` is what the recognizer
/// produced (captured by recording the word); `to` is the intended text.
#[derive(Serialize, Deserialize, Debug, Clone, Type)]
pub struct PhraseCorrection {
    pub from: String,
    pub to: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Type)]
pub struct PostProcessProvider {
    pub id: String,
    pub label: String,
    pub base_url: String,
    #[serde(default)]
    pub allow_base_url_edit: bool,
    #[serde(default)]
    pub models_endpoint: Option<String>,
    #[serde(default)]
    pub supports_structured_output: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "lowercase")]
pub enum OverlayPosition {
    None,
    Top,
    Bottom,
}

// The colourway used by every window. Plain comment, not a doc comment, to
// keep bindings.ts stable.
#[derive(Serialize, Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum AccentTheme {
    #[default]
    Garnet,
    Lagoon,
    Periwinkle,
    Mulberry,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum ModelUnloadTimeout {
    Never,
    Immediately,
    Min2,
    Min5,
    Min10,
    Min15,
    Hour1,
    Sec15, // Debug mode only
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum PasteMethod {
    CtrlV,
    Direct,
    None,
    ShiftInsert,
    CtrlShiftV,
    ExternalScript,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardHandling {
    DontModify,
    CopyToClipboard,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum AutoSubmitKey {
    Enter,
    CtrlEnter,
    CmdEnter,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum RecordingRetentionPeriod {
    Never,
    PreserveLimit,
    Days3,
    Weeks2,
    Months3,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardImplementation {
    Tauri,
    HandyKeys,
}

impl Default for KeyboardImplementation {
    fn default() -> Self {
        #[cfg(target_os = "linux")]
        return KeyboardImplementation::Tauri;
        #[cfg(not(target_os = "linux"))]
        return KeyboardImplementation::HandyKeys;
    }
}

impl Default for ModelUnloadTimeout {
    fn default() -> Self {
        ModelUnloadTimeout::Min5
    }
}

impl Default for PasteMethod {
    fn default() -> Self {
        // Default to CtrlV for macOS and Windows, Direct for Linux
        #[cfg(target_os = "linux")]
        return PasteMethod::Direct;
        #[cfg(not(target_os = "linux"))]
        return PasteMethod::CtrlV;
    }
}

impl Default for ClipboardHandling {
    fn default() -> Self {
        ClipboardHandling::DontModify
    }
}

impl Default for AutoSubmitKey {
    fn default() -> Self {
        AutoSubmitKey::Enter
    }
}

impl ModelUnloadTimeout {
    pub fn to_minutes(self) -> Option<u64> {
        match self {
            ModelUnloadTimeout::Never => None,
            ModelUnloadTimeout::Immediately => Some(0), // Special case for immediate unloading
            ModelUnloadTimeout::Min2 => Some(2),
            ModelUnloadTimeout::Min5 => Some(5),
            ModelUnloadTimeout::Min10 => Some(10),
            ModelUnloadTimeout::Min15 => Some(15),
            ModelUnloadTimeout::Hour1 => Some(60),
            ModelUnloadTimeout::Sec15 => Some(0), // Special case for debug - handled separately
        }
    }

    pub fn to_seconds(self) -> Option<u64> {
        match self {
            ModelUnloadTimeout::Never => None,
            ModelUnloadTimeout::Immediately => Some(0), // Special case for immediate unloading
            ModelUnloadTimeout::Sec15 => Some(15),
            _ => self.to_minutes().map(|m| m * 60),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum SoundTheme {
    Marimba,
    Pop,
    Custom,
}

impl SoundTheme {
    fn as_str(&self) -> &'static str {
        match self {
            SoundTheme::Marimba => "marimba",
            SoundTheme::Pop => "pop",
            SoundTheme::Custom => "custom",
        }
    }

    pub fn to_start_path(&self) -> String {
        format!("resources/{}_start.wav", self.as_str())
    }

    pub fn to_stop_path(&self) -> String {
        format!("resources/{}_stop.wav", self.as_str())
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum TypingTool {
    Auto,
    Wtype,
    Kwtype,
    Dotool,
    Ydotool,
    Xdotool,
}

impl Default for TypingTool {
    fn default() -> Self {
        TypingTool::Auto
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum WhisperAcceleratorSetting {
    Auto,
    Cpu,
    Gpu,
}

impl Default for WhisperAcceleratorSetting {
    fn default() -> Self {
        WhisperAcceleratorSetting::Auto
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum OrtAcceleratorSetting {
    Auto,
    Cpu,
    Cuda,
    #[serde(rename = "directml")]
    DirectMl,
    Rocm,
}

impl Default for OrtAcceleratorSetting {
    fn default() -> Self {
        OrtAcceleratorSetting::Auto
    }
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(transparent)]
pub(crate) struct SecretMap(HashMap<String, String>);

impl fmt::Debug for SecretMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted: HashMap<&String, &str> = self
            .0
            .iter()
            .map(|(k, v)| (k, if v.is_empty() { "" } else { "[REDACTED]" }))
            .collect();
        redacted.fmt(f)
    }
}

impl std::ops::Deref for SecretMap {
    type Target = HashMap<String, String>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for SecretMap {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/* still handy for composing the initial JSON in the store ------------- */
#[derive(Serialize, Deserialize, Debug, Clone, Type)]
pub struct AppSettings {
    pub bindings: HashMap<String, ShortcutBinding>,
    pub push_to_talk: bool,
    pub audio_feedback: bool,
    #[serde(default = "default_audio_feedback_volume")]
    pub audio_feedback_volume: f32,
    #[serde(default = "default_sound_theme")]
    pub sound_theme: SoundTheme,
    #[serde(default = "default_start_hidden")]
    pub start_hidden: bool,
    #[serde(default = "default_autostart_enabled")]
    pub autostart_enabled: bool,
    #[serde(default = "default_update_checks_enabled")]
    pub update_checks_enabled: bool,
    #[serde(default = "default_model")]
    pub selected_model: String,
    #[serde(default = "default_always_on_microphone")]
    pub always_on_microphone: bool,
    #[serde(default)]
    pub selected_microphone: Option<String>,
    #[serde(default)]
    pub clamshell_microphone: Option<String>,
    #[serde(default)]
    pub selected_output_device: Option<String>,
    #[serde(default = "default_translate_to_english")]
    pub translate_to_english: bool,
    #[serde(default = "default_selected_language")]
    pub selected_language: String,
    #[serde(default = "default_overlay_position")]
    pub overlay_position: OverlayPosition,
    #[serde(default = "default_debug_mode")]
    pub debug_mode: bool,
    #[serde(default = "default_log_level")]
    pub log_level: LogLevel,
    #[serde(default)]
    pub custom_words: Vec<String>,
    /// Exact transcription corrections captured via the "record a correction"
    /// flow: when the recognizer produces `from`, it is replaced with `to`.
    /// Applied before the fuzzy `custom_words` pass.
    #[serde(default)]
    pub transcription_corrections: Vec<PhraseCorrection>,
    #[serde(default)]
    pub model_unload_timeout: ModelUnloadTimeout,
    #[serde(default = "default_word_correction_threshold")]
    pub word_correction_threshold: f64,
    #[serde(default = "default_history_limit")]
    pub history_limit: usize,
    #[serde(default = "default_recording_retention_period")]
    pub recording_retention_period: RecordingRetentionPeriod,
    #[serde(default)]
    pub paste_method: PasteMethod,
    #[serde(default)]
    pub clipboard_handling: ClipboardHandling,
    #[serde(default = "default_auto_submit")]
    pub auto_submit: bool,
    #[serde(default)]
    pub auto_submit_key: AutoSubmitKey,
    #[serde(default = "default_post_process_enabled")]
    pub post_process_enabled: bool,
    #[serde(default = "default_post_process_provider_id")]
    pub post_process_provider_id: String,
    #[serde(default = "default_post_process_providers")]
    pub post_process_providers: Vec<PostProcessProvider>,
    #[serde(default = "default_post_process_api_keys")]
    pub post_process_api_keys: SecretMap,
    #[serde(default = "default_post_process_models")]
    pub post_process_models: HashMap<String, String>,
    #[serde(default = "default_post_process_prompts")]
    pub post_process_prompts: Vec<LLMPrompt>,
    #[serde(default)]
    pub post_process_selected_prompt_id: Option<String>,
    #[serde(default)]
    pub mute_while_recording: bool,
    #[serde(default)]
    pub append_trailing_space: bool,
    #[serde(default = "default_app_language")]
    pub app_language: String,
    #[serde(default)]
    pub experimental_enabled: bool,
    #[serde(default)]
    pub lazy_stream_close: bool,
    #[serde(default)]
    pub keyboard_implementation: KeyboardImplementation,
    #[serde(default = "default_show_tray_icon")]
    pub show_tray_icon: bool,
    #[serde(default = "default_paste_delay_ms")]
    pub paste_delay_ms: u64,
    #[serde(default = "default_typing_tool")]
    pub typing_tool: TypingTool,
    pub external_script_path: Option<String>,
    #[serde(default)]
    pub custom_filler_words: Option<Vec<String>>,
    #[serde(default)]
    pub whisper_accelerator: WhisperAcceleratorSetting,
    #[serde(default)]
    pub ort_accelerator: OrtAcceleratorSetting,
    #[serde(default = "default_whisper_gpu_device")]
    pub whisper_gpu_device: i32,
    #[serde(default)]
    pub extra_recording_buffer_ms: u64,
    /// Bumped by one-time default migrations (see `migrate_defaults`).
    #[serde(default)]
    pub defaults_version: u32,
    // Snippets, dictionary learning, backtrack, cleanup and style (Wispr
    // parity). Plain comments, not doc comments, keep bindings.ts stable.
    #[serde(default)]
    pub snippets: Vec<Snippet>,
    // Dictionary terms (from `custom_words`) the user starred as priority.
    #[serde(default)]
    pub starred_words: Vec<String>,
    // How many dictations each dictionary term appeared in.
    #[serde(default)]
    pub word_use_counts: HashMap<String, u32>,
    // Add proper nouns learned from history edits without asking.
    #[serde(default)]
    pub dictionary_auto_add: bool,
    // Stores that predate these two default to off (false / None) so an
    // upgrade never changes output silently; fresh installs get the values
    // set in `get_default_settings`.
    #[serde(default)]
    pub backtrack_enabled: bool,
    #[serde(default)]
    pub cleanup_level: CleanupLevel,
    #[serde(default)]
    pub style_tones: StyleTones,
    #[serde(default = "default_app_category_rules")]
    pub app_category_rules: Vec<AppCategoryRule>,
    // Transforms (S6): user-defined transforms; built-ins live in code.
    #[serde(default)]
    pub custom_transforms: Vec<crate::transforms::Transform>,
    // Transform applied to every dictation before it is pasted.
    #[serde(default)]
    pub transform_after_dictation_id: Option<String>,
    // Command Mode is off by default; its shortcut is only registered when on.
    #[serde(default)]
    pub command_mode_enabled: bool,
    // Colourway for the app's windows; stores that predate it get Garnet.
    #[serde(default)]
    pub accent_theme: AccentTheme,
    // Meetings: auto-record on detected calls, and screenshots.
    #[serde(default)]
    pub meeting_auto_record: crate::managers::call_detect::MeetingAutoRecordMode,
    #[serde(default)]
    pub meeting_auto_record_apps: crate::managers::call_detect::MeetingAutoRecordApps,
    #[serde(default = "crate::managers::call_detect::default_auto_stop_grace_secs")]
    pub meeting_auto_stop_grace_secs: u32,
    #[serde(default)]
    pub meeting_screenshot_target: crate::managers::meeting::types::MeetingScreenshotTarget,
    // Open the annotation editor after each screenshot.
    #[serde(default = "default_meeting_screenshot_editor")]
    pub meeting_screenshot_editor: bool,
    // Tell the voices on a call's system audio apart (local speaker
    // embeddings; downloads the voice model when first turned on).
    #[serde(default)]
    pub meeting_voice_speakers: bool,
    // Name the people on a Teams call from its live captions (Windows, macOS).
    #[serde(default = "default_meeting_teams_captions")]
    pub meeting_teams_captions: bool,
    // Agent System: offer to send a meeting when its recording stops.
    #[serde(default)]
    pub agent_system_after_meeting: crate::agent_system::types::AgentSystemAfterMeeting,
}

fn default_model() -> String {
    "".to_string()
}

fn default_always_on_microphone() -> bool {
    false
}

fn default_translate_to_english() -> bool {
    false
}

fn default_start_hidden() -> bool {
    false
}

fn default_autostart_enabled() -> bool {
    false
}

fn default_update_checks_enabled() -> bool {
    true
}

fn default_meeting_screenshot_editor() -> bool {
    true
}

fn default_meeting_teams_captions() -> bool {
    true
}

fn default_selected_language() -> String {
    "auto".to_string()
}

fn default_overlay_position() -> OverlayPosition {
    #[cfg(target_os = "linux")]
    return OverlayPosition::None;
    #[cfg(not(target_os = "linux"))]
    return OverlayPosition::Bottom;
}

fn default_debug_mode() -> bool {
    false
}

/// Info by default: debug-level records are for troubleshooting and are only
/// written when the user (or `--debug`) asks for them, subject to managed
/// policy. No log level ever includes transcript, prompt or key content.
fn default_log_level() -> LogLevel {
    LogLevel::Info
}

fn default_word_correction_threshold() -> f64 {
    0.18
}

fn default_paste_delay_ms() -> u64 {
    60
}

fn default_auto_submit() -> bool {
    false
}

fn default_history_limit() -> usize {
    5
}

fn default_recording_retention_period() -> RecordingRetentionPeriod {
    RecordingRetentionPeriod::PreserveLimit
}

fn default_audio_feedback_volume() -> f32 {
    1.0
}

fn default_sound_theme() -> SoundTheme {
    SoundTheme::Marimba
}

fn default_post_process_enabled() -> bool {
    false
}

fn default_app_language() -> String {
    tauri_plugin_os::locale()
        .map(|l| l.replace('_', "-"))
        .unwrap_or_else(|| "en".to_string())
}

fn default_show_tray_icon() -> bool {
    true
}

fn default_post_process_provider_id() -> String {
    "openai".to_string()
}

fn default_post_process_providers() -> Vec<PostProcessProvider> {
    let mut providers = vec![
        PostProcessProvider {
            id: "openai".to_string(),
            label: "OpenAI".to_string(),
            base_url: "https://api.openai.com/v1".to_string(),
            allow_base_url_edit: false,
            models_endpoint: Some("/models".to_string()),
            supports_structured_output: true,
        },
        PostProcessProvider {
            id: "zai".to_string(),
            label: "Z.AI".to_string(),
            base_url: "https://api.z.ai/api/paas/v4".to_string(),
            allow_base_url_edit: false,
            models_endpoint: Some("/models".to_string()),
            supports_structured_output: true,
        },
        PostProcessProvider {
            id: "openrouter".to_string(),
            label: "OpenRouter".to_string(),
            base_url: "https://openrouter.ai/api/v1".to_string(),
            allow_base_url_edit: false,
            models_endpoint: Some("/models".to_string()),
            supports_structured_output: true,
        },
        PostProcessProvider {
            id: "anthropic".to_string(),
            label: "Anthropic".to_string(),
            base_url: "https://api.anthropic.com/v1".to_string(),
            allow_base_url_edit: false,
            models_endpoint: Some("/models".to_string()),
            supports_structured_output: false,
        },
        PostProcessProvider {
            id: "groq".to_string(),
            label: "Groq".to_string(),
            base_url: "https://api.groq.com/openai/v1".to_string(),
            allow_base_url_edit: false,
            models_endpoint: Some("/models".to_string()),
            supports_structured_output: false,
        },
        PostProcessProvider {
            id: "cerebras".to_string(),
            label: "Cerebras".to_string(),
            base_url: "https://api.cerebras.ai/v1".to_string(),
            allow_base_url_edit: false,
            models_endpoint: Some("/models".to_string()),
            supports_structured_output: true,
        },
    ];

    // Note: We always include Apple Intelligence on macOS ARM64 without checking availability
    // at startup. The availability check is deferred to when the user actually tries to use it
    // (in actions.rs). This prevents crashes on macOS 26.x beta where accessing
    // SystemLanguageModel.default during early app initialization causes SIGABRT.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        providers.push(PostProcessProvider {
            id: APPLE_INTELLIGENCE_PROVIDER_ID.to_string(),
            label: "Apple Intelligence".to_string(),
            base_url: "apple-intelligence://local".to_string(),
            allow_base_url_edit: false,
            models_endpoint: None,
            supports_structured_output: true,
        });
    }

    // AWS Bedrock via Mantle (OpenAI-compatible endpoint)
    providers.push(PostProcessProvider {
        id: "bedrock_mantle".to_string(),
        label: "AWS Bedrock (Mantle)".to_string(),
        base_url: "https://bedrock-mantle.us-east-1.api.aws/v1".to_string(),
        allow_base_url_edit: false,
        models_endpoint: Some("/models".to_string()),
        supports_structured_output: true,
    });

    // Custom provider always comes last
    providers.push(PostProcessProvider {
        id: "custom".to_string(),
        label: "Custom".to_string(),
        base_url: "http://localhost:11434/v1".to_string(),
        allow_base_url_edit: true,
        models_endpoint: Some("/models".to_string()),
        supports_structured_output: false,
    });

    providers
}

fn default_post_process_api_keys() -> SecretMap {
    let mut map = HashMap::new();
    for provider in default_post_process_providers() {
        map.insert(provider.id, String::new());
    }
    SecretMap(map)
}

fn default_model_for_provider(provider_id: &str) -> String {
    if provider_id == APPLE_INTELLIGENCE_PROVIDER_ID {
        return APPLE_INTELLIGENCE_DEFAULT_MODEL_ID.to_string();
    }
    String::new()
}

fn default_post_process_models() -> HashMap<String, String> {
    let mut map = HashMap::new();
    for provider in default_post_process_providers() {
        map.insert(
            provider.id.clone(),
            default_model_for_provider(&provider.id),
        );
    }
    map
}

fn default_post_process_prompts() -> Vec<LLMPrompt> {
    vec![LLMPrompt {
        id: "default_improve_transcriptions".to_string(),
        name: "Improve Transcriptions".to_string(),
        prompt: "Clean this transcript:\n1. Fix spelling, capitalization, and punctuation errors\n2. Convert number words to digits (twenty-five → 25, ten percent → 10%, five dollars → $5)\n3. Replace spoken punctuation with symbols (period → ., comma → ,, question mark → ?)\n4. Remove filler words (um, uh, like as filler)\n5. Keep the language in the original version (if it was french, keep it in french for example)\n\nPreserve exact meaning and word order. Do not paraphrase or reorder content.\n\nReturn only the cleaned transcript.\n\nTranscript:\n${output}".to_string(),
    }]
}

fn default_whisper_gpu_device() -> i32 {
    -1 // auto
}

fn default_typing_tool() -> TypingTool {
    TypingTool::Auto
}

fn ensure_post_process_defaults(settings: &mut AppSettings) -> bool {
    let mut changed = false;
    for provider in default_post_process_providers() {
        // Use match to do a single lookup - either sync existing or add new
        match settings
            .post_process_providers
            .iter_mut()
            .find(|p| p.id == provider.id)
        {
            Some(existing) => {
                // Sync supports_structured_output field for existing providers (migration)
                if existing.supports_structured_output != provider.supports_structured_output {
                    debug!(
                        "Updating supports_structured_output for provider '{}' from {} to {}",
                        provider.id,
                        existing.supports_structured_output,
                        provider.supports_structured_output
                    );
                    existing.supports_structured_output = provider.supports_structured_output;
                    changed = true;
                }
            }
            None => {
                // Provider doesn't exist, add it
                settings.post_process_providers.push(provider.clone());
                changed = true;
            }
        }

        if !settings.post_process_api_keys.contains_key(&provider.id) {
            settings
                .post_process_api_keys
                .insert(provider.id.clone(), String::new());
            changed = true;
        }

        let default_model = default_model_for_provider(&provider.id);
        match settings.post_process_models.get_mut(&provider.id) {
            Some(existing) => {
                if existing.is_empty() && !default_model.is_empty() {
                    *existing = default_model.clone();
                    changed = true;
                }
            }
            None => {
                settings
                    .post_process_models
                    .insert(provider.id.clone(), default_model);
                changed = true;
            }
        }
    }

    changed
}

pub const SETTINGS_STORE_PATH: &str = "settings_store.json";

/// Version of the one-time default migrations applied by [`migrate_defaults`].
pub const CURRENT_DEFAULTS_VERSION: u32 = 2;

/// One-time migrations of defaults on existing installs.
///
/// v1: the file log level used to default to Debug. Installs still on that old
/// default move to Info; anything else is treated as a deliberate choice.
///
/// v2: meeting screenshots default to a dragged region. Installs still on the
/// old default (the whole screen) move to it once. The store cannot tell an
/// untouched default from "whole screen" picked on purpose, so those move
/// too; "active window" can only have been chosen and is kept.
fn migrate_defaults(settings: &mut AppSettings) -> bool {
    use crate::managers::meeting::types::MeetingScreenshotTarget;

    if settings.defaults_version >= CURRENT_DEFAULTS_VERSION {
        return false;
    }
    if settings.defaults_version < 1 && settings.log_level == LogLevel::Debug {
        settings.log_level = LogLevel::Info;
    }
    if settings.defaults_version < 2
        && settings.meeting_screenshot_target == MeetingScreenshotTarget::Screen
    {
        settings.meeting_screenshot_target = MeetingScreenshotTarget::Region;
    }
    settings.defaults_version = CURRENT_DEFAULTS_VERSION;
    true
}

/// When the stored settings cannot be parsed they are replaced by defaults.
/// Before that happens, carry over any legacy plaintext API keys so they are
/// not silently lost; they are then migrated to secure storage as usual.
fn rescue_legacy_keys(raw: &serde_json::Value, into: &mut AppSettings) {
    if let Some(map) = raw.get("post_process_api_keys").and_then(|v| v.as_object()) {
        for (provider_id, value) in map {
            if let Some(key) = value.as_str().filter(|k| !k.trim().is_empty()) {
                into.post_process_api_keys
                    .insert(provider_id.clone(), key.to_string());
            }
        }
    }
}

impl AppSettings {
    /// Copy safe to hand to the webview: API keys are never included.
    /// (Use the `get_post_process_api_key_status` command for set/unset state.)
    pub fn for_frontend(&self) -> AppSettings {
        let mut copy = self.clone();
        for value in copy.post_process_api_keys.values_mut() {
            value.clear();
        }
        copy
    }
}

/// Adopt changed built-in shortcut defaults on existing installs.
///
/// Only bindings the user never customized are moved (`current == stored
/// default`), so a deliberate choice is never overwritten; the recorded
/// default is refreshed either way so "reset" restores the current one.
/// Returns true when anything changed.
fn migrate_default_bindings(settings: &mut AppSettings) -> bool {
    let mut changed = false;
    for (id, fresh) in get_default_settings().bindings {
        let Some(existing) = settings.bindings.get_mut(&id) else {
            continue;
        };
        if existing.default_binding == fresh.default_binding {
            continue;
        }
        if existing.current_binding == existing.default_binding {
            existing.current_binding = fresh.default_binding.clone();
        }
        existing.default_binding = fresh.default_binding;
        changed = true;
    }
    changed
}

pub fn get_default_settings() -> AppSettings {
    #[cfg(target_os = "windows")]
    let default_shortcut = "ctrl+space";
    // The fn/globe key: unused for typing, reachable without a chord, and only
    // detectable by the handy-keys backend (the macOS default — see
    // KeyboardImplementation::default). Set macOS Settings > Keyboard >
    // "Press globe key to" to "Do Nothing" so the system doesn't also claim it.
    #[cfg(target_os = "macos")]
    let default_shortcut = "fn";
    #[cfg(target_os = "linux")]
    let default_shortcut = "ctrl+space";
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    let default_shortcut = "alt+space";

    let mut bindings = HashMap::new();
    bindings.insert(
        "transcribe".to_string(),
        ShortcutBinding {
            id: "transcribe".to_string(),
            name: "Transcribe".to_string(),
            description: "Converts your speech into text.".to_string(),
            default_binding: default_shortcut.to_string(),
            current_binding: default_shortcut.to_string(),
        },
    );
    #[cfg(target_os = "windows")]
    let default_post_process_shortcut = "ctrl+shift+space";
    #[cfg(target_os = "macos")]
    let default_post_process_shortcut = "option+shift+space";
    #[cfg(target_os = "linux")]
    let default_post_process_shortcut = "ctrl+shift+space";
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    let default_post_process_shortcut = "alt+shift+space";

    bindings.insert(
        "transcribe_with_post_process".to_string(),
        ShortcutBinding {
            id: "transcribe_with_post_process".to_string(),
            name: "Transcribe with Post-Processing".to_string(),
            description: "Converts your speech into text and applies AI post-processing."
                .to_string(),
            default_binding: default_post_process_shortcut.to_string(),
            current_binding: default_post_process_shortcut.to_string(),
        },
    );
    bindings.insert(
        "cancel".to_string(),
        ShortcutBinding {
            id: "cancel".to_string(),
            name: "Cancel".to_string(),
            description: "Cancels the current recording.".to_string(),
            default_binding: "escape".to_string(),
            current_binding: "escape".to_string(),
        },
    );

    // Transforms, Command Mode and Scratchpad (S6).
    #[cfg(target_os = "macos")]
    let (transform_picker_shortcut, command_mode_shortcut, scratchpad_shortcut) =
        ("ctrl+option+t", "ctrl+option+space", "ctrl+option+s");
    #[cfg(not(target_os = "macos"))]
    let (transform_picker_shortcut, command_mode_shortcut, scratchpad_shortcut) =
        ("ctrl+alt+shift+t", "ctrl+alt+space", "ctrl+alt+shift+s");
    bindings.insert(
        "transform_picker".to_string(),
        ShortcutBinding {
            id: "transform_picker".to_string(),
            name: "Transform Selection".to_string(),
            description: "Choose a transform to rewrite the selected text.".to_string(),
            default_binding: transform_picker_shortcut.to_string(),
            current_binding: transform_picker_shortcut.to_string(),
        },
    );
    bindings.insert(
        "command_mode".to_string(),
        ShortcutBinding {
            id: "command_mode".to_string(),
            name: "Command Mode".to_string(),
            description: "Hold to speak an instruction for the selected text.".to_string(),
            default_binding: command_mode_shortcut.to_string(),
            current_binding: command_mode_shortcut.to_string(),
        },
    );
    bindings.insert(
        "scratchpad_toggle".to_string(),
        ShortcutBinding {
            id: "scratchpad_toggle".to_string(),
            name: "Scratchpad".to_string(),
            description: "Shows or hides the floating scratchpad.".to_string(),
            default_binding: scratchpad_shortcut.to_string(),
            current_binding: scratchpad_shortcut.to_string(),
        },
    );
    // Meetings. Not ctrl+alt+shift+s off macOS: the scratchpad owns it.
    #[cfg(target_os = "macos")]
    let (default_meeting_shortcut, default_screenshot_shortcut) =
        ("option+shift+command+m", "option+shift+command+s");
    #[cfg(not(target_os = "macos"))]
    let (default_meeting_shortcut, default_screenshot_shortcut) =
        ("ctrl+alt+shift+m", "ctrl+alt+shift+p");
    bindings.insert(
        "toggle_meeting".to_string(),
        ShortcutBinding {
            id: "toggle_meeting".to_string(),
            name: "Toggle Meeting Recording".to_string(),
            description: "Starts or stops recording a meeting.".to_string(),
            default_binding: default_meeting_shortcut.to_string(),
            current_binding: default_meeting_shortcut.to_string(),
        },
    );
    bindings.insert(
        "meeting_screenshot".to_string(),
        ShortcutBinding {
            id: "meeting_screenshot".to_string(),
            name: "Meeting Screenshot".to_string(),
            description: "Adds a screenshot to the meeting being recorded.".to_string(),
            default_binding: default_screenshot_shortcut.to_string(),
            current_binding: default_screenshot_shortcut.to_string(),
        },
    );

    AppSettings {
        bindings,
        push_to_talk: true,
        audio_feedback: false,
        audio_feedback_volume: default_audio_feedback_volume(),
        sound_theme: default_sound_theme(),
        start_hidden: default_start_hidden(),
        autostart_enabled: default_autostart_enabled(),
        update_checks_enabled: default_update_checks_enabled(),
        selected_model: "".to_string(),
        always_on_microphone: false,
        selected_microphone: None,
        clamshell_microphone: None,
        selected_output_device: None,
        translate_to_english: false,
        selected_language: "auto".to_string(),
        overlay_position: default_overlay_position(),
        debug_mode: false,
        log_level: default_log_level(),
        custom_words: Vec::new(),
        transcription_corrections: Vec::new(),
        model_unload_timeout: ModelUnloadTimeout::default(),
        word_correction_threshold: default_word_correction_threshold(),
        history_limit: default_history_limit(),
        recording_retention_period: default_recording_retention_period(),
        paste_method: PasteMethod::default(),
        clipboard_handling: ClipboardHandling::default(),
        auto_submit: default_auto_submit(),
        auto_submit_key: AutoSubmitKey::default(),
        post_process_enabled: default_post_process_enabled(),
        post_process_provider_id: default_post_process_provider_id(),
        post_process_providers: default_post_process_providers(),
        post_process_api_keys: default_post_process_api_keys(),
        post_process_models: default_post_process_models(),
        post_process_prompts: default_post_process_prompts(),
        post_process_selected_prompt_id: None,
        mute_while_recording: false,
        append_trailing_space: false,
        app_language: default_app_language(),
        experimental_enabled: false,
        lazy_stream_close: false,
        keyboard_implementation: KeyboardImplementation::default(),
        show_tray_icon: default_show_tray_icon(),
        paste_delay_ms: default_paste_delay_ms(),
        typing_tool: default_typing_tool(),
        external_script_path: None,
        custom_filler_words: None,
        whisper_accelerator: WhisperAcceleratorSetting::default(),
        ort_accelerator: OrtAcceleratorSetting::default(),
        whisper_gpu_device: default_whisper_gpu_device(),
        extra_recording_buffer_ms: 0,
        defaults_version: CURRENT_DEFAULTS_VERSION,
        snippets: Vec::new(),
        starred_words: Vec::new(),
        word_use_counts: HashMap::new(),
        dictionary_auto_add: false,
        backtrack_enabled: true,
        cleanup_level: CleanupLevel::Light,
        style_tones: StyleTones::default(),
        app_category_rules: default_app_category_rules(),
        custom_transforms: Vec::new(),
        transform_after_dictation_id: None,
        command_mode_enabled: false,
        accent_theme: AccentTheme::default(),
        meeting_auto_record: Default::default(),
        meeting_auto_record_apps: Default::default(),
        meeting_auto_stop_grace_secs: crate::managers::call_detect::default_auto_stop_grace_secs(),
        meeting_screenshot_target: Default::default(),
        meeting_screenshot_editor: true,
        meeting_voice_speakers: false,
        meeting_teams_captions: true,
        agent_system_after_meeting: Default::default(),
    }
}

impl AppSettings {
    pub fn active_post_process_provider(&self) -> Option<&PostProcessProvider> {
        self.post_process_providers
            .iter()
            .find(|provider| provider.id == self.post_process_provider_id)
    }

    pub fn post_process_provider(&self, provider_id: &str) -> Option<&PostProcessProvider> {
        self.post_process_providers
            .iter()
            .find(|provider| provider.id == provider_id)
    }

    pub fn post_process_provider_mut(
        &mut self,
        provider_id: &str,
    ) -> Option<&mut PostProcessProvider> {
        self.post_process_providers
            .iter_mut()
            .find(|provider| provider.id == provider_id)
    }
}

pub fn load_or_create_app_settings(app: &AppHandle) -> AppSettings {
    // Initialize store
    let store = app
        .store(crate::portable::store_path(SETTINGS_STORE_PATH))
        .expect("Failed to initialize store");

    let mut settings = if let Some(settings_value) = store.get("settings") {
        // Parse the entire settings object
        match serde_json::from_value::<AppSettings>(settings_value) {
            Ok(mut settings) => {
                // Settings hold prompts, vocabulary and corrections: log
                // their shape, never their content.
                debug!(
                    "Found existing settings ({} prompts, {} custom words, {} corrections)",
                    settings.post_process_prompts.len(),
                    settings.custom_words.len(),
                    settings.transcription_corrections.len()
                );
                let default_settings = get_default_settings();
                let mut updated = false;

                // Merge default bindings into existing settings
                for (key, value) in default_settings.bindings {
                    if !settings.bindings.contains_key(&key) {
                        debug!("Adding missing binding: {}", key);
                        settings.bindings.insert(key, value);
                        updated = true;
                    }
                }

                if updated {
                    debug!("Settings updated with new bindings");
                    store.set("settings", serde_json::to_value(&settings).unwrap());
                }

                settings
            }
            Err(e) => {
                // serde errors can quote the offending value; log the category only.
                warn!(
                    "Failed to parse settings ({:?} error); using defaults",
                    e.classify()
                );
                // Fall back to default settings if parsing fails
                let mut default_settings = get_default_settings();
                if let Some(raw) = store.get("settings") {
                    rescue_legacy_keys(&raw, &mut default_settings);
                }
                store.set("settings", serde_json::to_value(&default_settings).unwrap());
                default_settings
            }
        }
    } else {
        let default_settings = get_default_settings();
        store.set("settings", serde_json::to_value(&default_settings).unwrap());
        default_settings
    };

    let mut dirty = ensure_post_process_defaults(&mut settings);
    dirty |= migrate_default_bindings(&mut settings);
    dirty |= migrate_defaults(&mut settings);
    if dirty {
        store.set("settings", serde_json::to_value(&settings).unwrap());
    }

    settings
}

pub fn get_settings(app: &AppHandle) -> AppSettings {
    let store = app
        .store(crate::portable::store_path(SETTINGS_STORE_PATH))
        .expect("Failed to initialize store");

    let mut settings = if let Some(settings_value) = store.get("settings") {
        serde_json::from_value::<AppSettings>(settings_value.clone()).unwrap_or_else(|_| {
            let mut default_settings = get_default_settings();
            rescue_legacy_keys(&settings_value, &mut default_settings);
            store.set("settings", serde_json::to_value(&default_settings).unwrap());
            default_settings
        })
    } else {
        let default_settings = get_default_settings();
        store.set("settings", serde_json::to_value(&default_settings).unwrap());
        default_settings
    };

    let mut dirty = ensure_post_process_defaults(&mut settings);
    dirty |= migrate_default_bindings(&mut settings);
    dirty |= migrate_defaults(&mut settings);
    if dirty {
        store.set("settings", serde_json::to_value(&settings).unwrap());
    }

    settings
}

pub fn write_settings(app: &AppHandle, settings: AppSettings) {
    let store = app
        .store(crate::portable::store_path(SETTINGS_STORE_PATH))
        .expect("Failed to initialize store");

    store.set("settings", serde_json::to_value(&settings).unwrap());
}

pub fn get_bindings(app: &AppHandle) -> HashMap<String, ShortcutBinding> {
    let settings = get_settings(app);

    settings.bindings
}

pub fn get_stored_binding(app: &AppHandle, id: &str) -> ShortcutBinding {
    let bindings = get_bindings(app);

    let binding = bindings.get(id).unwrap().clone();

    binding
}

/// Retention actually in force: user settings, overridden or capped by
/// managed policy.
pub fn get_effective_retention(app: &AppHandle) -> (RecordingRetentionPeriod, usize) {
    let settings = get_settings(app);
    crate::security::managed_policy::current()
        .effective_retention(settings.recording_retention_period, settings.history_limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_activation_key_defaults_to_fn() {
        let settings = get_default_settings();
        let transcribe = settings.bindings.get("transcribe").unwrap();
        assert_eq!(transcribe.default_binding, "fn");
        assert_eq!(transcribe.current_binding, "fn");
        // handy-keys is the backend that can actually see the fn key.
        assert_eq!(
            KeyboardImplementation::default(),
            KeyboardImplementation::HandyKeys
        );
    }

    #[test]
    fn migration_moves_untouched_bindings_only() {
        let mut settings = get_default_settings();
        let fresh = get_default_settings();
        let new_default = fresh.bindings["transcribe"].default_binding.clone();

        // An install created before the default changed.
        {
            let b = settings.bindings.get_mut("transcribe").unwrap();
            b.default_binding = "option+space".to_string();
            b.current_binding = "option+space".to_string();
        }
        assert!(migrate_default_bindings(&mut settings));
        let b = &settings.bindings["transcribe"];
        assert_eq!(b.current_binding, new_default);
        assert_eq!(b.default_binding, new_default);

        // Already current: nothing to do.
        assert!(!migrate_default_bindings(&mut settings));
    }

    #[test]
    fn migration_preserves_a_customized_binding() {
        let mut settings = get_default_settings();
        {
            let b = settings.bindings.get_mut("transcribe").unwrap();
            b.default_binding = "option+space".to_string();
            b.current_binding = "cmd+shift+d".to_string(); // user's own choice
        }
        migrate_default_bindings(&mut settings);
        let b = &settings.bindings["transcribe"];
        // Their choice survives; only the recorded default is refreshed.
        assert_eq!(b.current_binding, "cmd+shift+d");
        assert_eq!(
            b.default_binding,
            get_default_settings().bindings["transcribe"].default_binding
        );
    }

    #[test]
    fn default_settings_disable_auto_submit() {
        let settings = get_default_settings();
        assert!(!settings.auto_submit);
        assert_eq!(settings.auto_submit_key, AutoSubmitKey::Enter);
    }

    #[test]
    fn debug_output_redacts_api_keys() {
        let mut settings = get_default_settings();
        settings
            .post_process_api_keys
            .insert("openai".to_string(), "sk-proj-secret-key-12345".to_string());
        settings.post_process_api_keys.insert(
            "anthropic".to_string(),
            "sk-ant-secret-key-67890".to_string(),
        );
        settings
            .post_process_api_keys
            .insert("empty_provider".to_string(), "".to_string());

        let debug_output = format!("{:?}", settings);

        assert!(!debug_output.contains("sk-proj-secret-key-12345"));
        assert!(!debug_output.contains("sk-ant-secret-key-67890"));
        assert!(debug_output.contains("[REDACTED]"));
    }

    #[test]
    fn default_log_level_is_info_and_old_debug_default_migrates() {
        let defaults = get_default_settings();
        assert_eq!(defaults.log_level, LogLevel::Info);
        assert!(!defaults.post_process_enabled);

        let mut old = get_default_settings();
        old.defaults_version = 0;
        old.log_level = LogLevel::Debug;
        assert!(migrate_defaults(&mut old));
        assert_eq!(old.log_level, LogLevel::Info);
        assert!(!migrate_defaults(&mut old));

        // A deliberate non-default choice is kept.
        let mut chosen = get_default_settings();
        chosen.defaults_version = 0;
        chosen.log_level = LogLevel::Trace;
        migrate_defaults(&mut chosen);
        assert_eq!(chosen.log_level, LogLevel::Trace);
    }

    #[test]
    fn screenshots_default_to_a_region_and_the_old_default_migrates() {
        use crate::managers::meeting::types::MeetingScreenshotTarget as Target;

        let defaults = get_default_settings();
        assert_eq!(defaults.meeting_screenshot_target, Target::Region);
        assert!(defaults.meeting_screenshot_editor);
        assert!(defaults.meeting_teams_captions);

        // A store written before these settings existed gets the new defaults.
        let mut value = serde_json::to_value(&defaults).unwrap();
        let map = value.as_object_mut().unwrap();
        map.remove("meeting_screenshot_target");
        map.remove("meeting_screenshot_editor");
        map.remove("meeting_teams_captions");
        let parsed: AppSettings = serde_json::from_value(value).unwrap();
        assert!(parsed.meeting_teams_captions);
        assert_eq!(parsed.meeting_screenshot_target, Target::Region);
        assert!(parsed.meeting_screenshot_editor);

        // The old default moves to the region once...
        let mut old = get_default_settings();
        old.defaults_version = 1;
        old.meeting_screenshot_target = Target::Screen;
        assert!(migrate_defaults(&mut old));
        assert_eq!(old.meeting_screenshot_target, Target::Region);
        // ...and choosing the whole screen afterwards sticks.
        old.meeting_screenshot_target = Target::Screen;
        assert!(!migrate_defaults(&mut old));
        assert_eq!(old.meeting_screenshot_target, Target::Screen);

        // "Active window" was never a default, so it was chosen: keep it.
        let mut chosen = get_default_settings();
        chosen.defaults_version = 0;
        chosen.meeting_screenshot_target = Target::ActiveWindow;
        migrate_defaults(&mut chosen);
        assert_eq!(chosen.meeting_screenshot_target, Target::ActiveWindow);
    }

    #[test]
    fn frontend_copy_never_contains_api_keys() {
        let mut settings = get_default_settings();
        settings
            .post_process_api_keys
            .insert("openai".into(), "sk-proj-frontend-leak".into());
        let json = serde_json::to_string(&settings.for_frontend()).unwrap();
        assert!(!json.contains("sk-proj-frontend-leak"));
    }

    #[test]
    fn settings_debug_output_has_no_user_content() {
        let mut settings = get_default_settings();
        settings.custom_words = vec!["ProjectNightjar".into()];
        // Only shape is logged at load time; the Debug impl itself is not used
        // for logging any more, but keys must stay redacted regardless.
        settings
            .post_process_api_keys
            .insert("openai".into(), "sk-should-not-print".into());
        assert!(!format!("{:?}", settings).contains("sk-should-not-print"));
    }

    #[test]
    fn unparseable_settings_keep_legacy_keys() {
        let raw = serde_json::json!({
            "bindings": "corrupt",
            "post_process_api_keys": {"openai": "sk-legacy-rescue", "groq": ""}
        });
        assert!(serde_json::from_value::<AppSettings>(raw.clone()).is_err());
        let mut defaults = get_default_settings();
        rescue_legacy_keys(&raw, &mut defaults);
        assert_eq!(defaults.post_process_api_keys["openai"], "sk-legacy-rescue");
        assert_eq!(defaults.post_process_api_keys["groq"], "");
    }

    #[test]
    fn accent_theme_defaults_to_garnet_for_old_stores() {
        assert_eq!(get_default_settings().accent_theme, AccentTheme::Garnet);
        let mut value = serde_json::to_value(get_default_settings()).unwrap();
        value.as_object_mut().unwrap().remove("accent_theme");
        let settings: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(settings.accent_theme, AccentTheme::Garnet);
        assert_eq!(
            serde_json::to_value(AccentTheme::Periwinkle).unwrap(),
            serde_json::json!("periwinkle")
        );
    }

    #[test]
    fn fresh_installs_get_backtrack_and_light_cleanup() {
        let settings = get_default_settings();
        assert!(settings.backtrack_enabled);
        assert_eq!(settings.cleanup_level, CleanupLevel::Light);
    }

    #[test]
    fn dictation_tool_settings_default_for_old_stores() {
        // A store written before these fields existed still parses. Text
        // changing features stay off so an upgrade keeps the old output; the
        // editable app-category defaults are filled in.
        let mut value = serde_json::to_value(get_default_settings()).unwrap();
        let object = value.as_object_mut().unwrap();
        for key in [
            "snippets",
            "starred_words",
            "word_use_counts",
            "dictionary_auto_add",
            "backtrack_enabled",
            "cleanup_level",
            "style_tones",
            "app_category_rules",
        ] {
            object.remove(key);
        }
        let settings: AppSettings = serde_json::from_value(value).unwrap();
        assert!(!settings.backtrack_enabled);
        assert!(!settings.dictionary_auto_add);
        assert!(settings.snippets.is_empty());
        assert_eq!(settings.cleanup_level, CleanupLevel::None);
        assert_eq!(settings.style_tones, StyleTones::default());
        assert_eq!(settings.app_category_rules, default_app_category_rules());
    }

    #[test]
    fn after_meeting_setting_defaults_to_ask_for_old_stores() {
        use crate::agent_system::types::AgentSystemAfterMeeting;

        assert_eq!(
            get_default_settings().agent_system_after_meeting,
            AgentSystemAfterMeeting::Ask
        );

        // A store written before the field existed still loads, and asks.
        let mut value = serde_json::to_value(get_default_settings()).unwrap();
        let object = value.as_object_mut().unwrap();
        assert!(object.remove("agent_system_after_meeting").is_some());
        let settings: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(
            settings.agent_system_after_meeting,
            AgentSystemAfterMeeting::Ask
        );

        // The user's choice survives a round trip.
        let mut chosen = get_default_settings();
        chosen.agent_system_after_meeting = AgentSystemAfterMeeting::Never;
        let value = serde_json::to_value(chosen).unwrap();
        assert_eq!(value["agent_system_after_meeting"], "never");
        let settings: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(
            settings.agent_system_after_meeting,
            AgentSystemAfterMeeting::Never
        );
    }

    #[test]
    fn secret_map_debug_redacts_values() {
        let map = SecretMap(HashMap::from([("key".into(), "secret".into())]));
        let out = format!("{:?}", map);
        assert!(!out.contains("secret"));
        assert!(out.contains("[REDACTED]"));
    }
}
