//! The transform registry: built-in transforms, the user's custom ones, and
//! the shortcut bindings that run them. Everything here is pure so it can be
//! unit-tested without an app handle.

use crate::settings::{AppSettings, ShortcutBinding};
use serde::{Deserialize, Serialize};
use specta::Type;

// A named rewrite instruction applied to selected text.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Type)]
pub struct Transform {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub built_in: bool,
}

pub const POLISH_ID: &str = "polish";
pub const PROMPT_ENGINEER_ID: &str = "prompt_engineer";

/// Opens the picker so the user can choose a transform for the selection.
pub const TRANSFORM_PICKER_BINDING_ID: &str = "transform_picker";
/// Hold to speak an instruction that is applied to the selection.
pub const COMMAND_MODE_BINDING_ID: &str = "command_mode";
/// Prefix of the per-transform shortcut bindings (`transform_run_<id>`).
pub const TRANSFORM_BINDING_PREFIX: &str = "transform_run_";

pub const MAX_NAME_CHARS: usize = 60;
pub const MAX_PROMPT_CHARS: usize = 8000;

const POLISH_PROMPT: &str = "Polish the text: fix grammar, spelling and punctuation, and improve clarity and flow. Keep the original meaning, tone, language and formatting (paragraphs, lists, line breaks). Do not add new content and do not remove information.";

const PROMPT_ENGINEER_PROMPT: &str = "Rewrite the text as a clear, well-structured prompt for an AI assistant. Keep the author's intent and every specific requirement. State the goal explicitly, include the context and constraints the text implies, say what output format is wanted, and organise it with short sections or bullet points. Write the prompt only; do not answer it.";

pub fn builtin_transforms() -> Vec<Transform> {
    vec![
        Transform {
            id: POLISH_ID.to_string(),
            name: "Polish".to_string(),
            prompt: POLISH_PROMPT.to_string(),
            built_in: true,
        },
        Transform {
            id: PROMPT_ENGINEER_ID.to_string(),
            name: "Prompt Engineer".to_string(),
            prompt: PROMPT_ENGINEER_PROMPT.to_string(),
            built_in: true,
        },
    ]
}

pub fn is_builtin_id(id: &str) -> bool {
    builtin_transforms().iter().any(|t| t.id == id)
}

/// Built-ins first, then the user's transforms in creation order. A custom
/// transform can never shadow a built-in id or an earlier custom one.
pub fn all_transforms(custom: &[Transform]) -> Vec<Transform> {
    let mut all = builtin_transforms();
    for transform in custom {
        if all.iter().any(|t| t.id == transform.id) {
            continue;
        }
        let mut transform = transform.clone();
        transform.built_in = false;
        all.push(transform);
    }
    all
}

pub fn find_transform(custom: &[Transform], id: &str) -> Option<Transform> {
    all_transforms(custom).into_iter().find(|t| t.id == id)
}

/// Trimmed name and prompt, or a user-facing reason they cannot be saved.
pub fn validate_transform_fields(name: &str, prompt: &str) -> Result<(String, String), String> {
    let name = name.trim();
    let prompt = prompt.trim();
    if name.is_empty() {
        return Err("A transform needs a name".to_string());
    }
    if prompt.is_empty() {
        return Err("A transform needs instructions".to_string());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        let limit = MAX_NAME_CHARS;
        return Err(format!("Names can be at most {limit} characters"));
    }
    if prompt.chars().count() > MAX_PROMPT_CHARS {
        let limit = MAX_PROMPT_CHARS;
        return Err(format!("Instructions can be at most {limit} characters"));
    }
    Ok((name.to_string(), prompt.to_string()))
}

fn id_taken(custom: &[Transform], candidate: &str) -> bool {
    is_builtin_id(candidate) || custom.iter().any(|t| t.id == candidate)
}

/// An id for a new custom transform that collides with nothing existing.
pub fn new_custom_id(custom: &[Transform], now_millis: i64) -> String {
    let base = format!("custom_{now_millis}");
    if !id_taken(custom, &base) {
        return base;
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base}_{n}");
        if !id_taken(custom, &candidate) {
            return candidate;
        }
        n += 1;
    }
}

pub fn transform_binding_id(transform_id: &str) -> String {
    format!("{TRANSFORM_BINDING_PREFIX}{transform_id}")
}

pub fn transform_id_from_binding(binding_id: &str) -> Option<&str> {
    binding_id
        .strip_prefix(TRANSFORM_BINDING_PREFIX)
        .filter(|id| !id.is_empty())
}

/// Whether a default binding should be registered with the current settings.
/// Command Mode is off by default, so its shortcut is only claimed once the
/// user turns it on.
pub fn should_register_default_binding(id: &str, settings: &AppSettings) -> bool {
    !(id == COMMAND_MODE_BINDING_ID && !settings.command_mode_enabled)
}

fn is_live_transform_binding(binding: &ShortcutBinding, transforms: &[Transform]) -> bool {
    match transform_id_from_binding(&binding.id) {
        Some(id) => transforms.iter().any(|t| t.id == id),
        None => false,
    }
}

/// Per-transform shortcuts to register alongside the default bindings: every
/// stored `transform_run_*` binding whose transform still exists.
pub fn extra_bindings(settings: &AppSettings) -> Vec<ShortcutBinding> {
    let transforms = all_transforms(&settings.custom_transforms);
    let mut bindings: Vec<ShortcutBinding> = settings
        .bindings
        .values()
        .filter(|binding| is_live_transform_binding(binding, &transforms))
        .cloned()
        .collect();
    bindings.sort_by(|a, b| a.id.cmp(&b.id));
    bindings
}

/// Shortcuts offered, in order, when the user adds a shortcut to a transform.
pub fn transform_shortcut_candidates() -> Vec<String> {
    #[cfg(target_os = "macos")]
    let prefix = "ctrl+option+";
    #[cfg(not(target_os = "macos"))]
    let prefix = "ctrl+alt+shift+";
    (1..=9).map(|n| format!("{prefix}{n}")).collect()
}

/// The candidate shortcuts that no existing binding uses, in preference order.
pub fn free_transform_shortcuts(used: &[String]) -> Vec<String> {
    transform_shortcut_candidates()
        .into_iter()
        .filter(|candidate| !used.iter().any(|u| u.eq_ignore_ascii_case(candidate)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::get_default_settings;

    fn custom(id: &str, name: &str) -> Transform {
        Transform {
            id: id.to_string(),
            name: name.to_string(),
            prompt: "Do it".to_string(),
            built_in: false,
        }
    }

    fn binding(id: &str) -> ShortcutBinding {
        ShortcutBinding {
            id: id.to_string(),
            name: id.to_string(),
            description: String::new(),
            default_binding: "ctrl+alt+shift+1".to_string(),
            current_binding: "ctrl+alt+shift+1".to_string(),
        }
    }

    fn ids(transforms: &[Transform]) -> Vec<&str> {
        transforms.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn builtins_are_polish_and_prompt_engineer() {
        let builtins = builtin_transforms();
        assert_eq!(ids(&builtins), vec![POLISH_ID, PROMPT_ENGINEER_ID]);
        assert!(builtins.iter().all(|t| t.built_in));
    }

    #[test]
    fn all_transforms_lists_builtins_then_custom() {
        let customs = vec![custom("c1", "A"), custom("c2", "B")];
        let all = all_transforms(&customs);
        assert_eq!(ids(&all), vec![POLISH_ID, PROMPT_ENGINEER_ID, "c1", "c2"]);
    }

    #[test]
    fn custom_transforms_cannot_shadow_builtins_or_each_other() {
        let mut fake = custom(POLISH_ID, "Fake");
        fake.built_in = true;
        let customs = vec![fake, custom("c1", "A"), custom("c1", "B")];
        let all = all_transforms(&customs);
        assert_eq!(all.len(), 3);
        let polish = all.iter().find(|t| t.id == POLISH_ID).unwrap();
        assert_eq!(polish.name, "Polish");
        let first = all.iter().find(|t| t.id == "c1").unwrap();
        assert_eq!(first.name, "A");
        assert!(!first.built_in);
    }

    #[test]
    fn find_transform_covers_both_kinds() {
        let customs = vec![custom("c1", "Shorter")];
        assert!(find_transform(&customs, POLISH_ID).unwrap().built_in);
        assert_eq!(find_transform(&customs, "c1").unwrap().name, "Shorter");
        assert!(find_transform(&customs, "missing").is_none());
    }

    #[test]
    fn validation_trims_and_rejects_bad_fields() {
        let ok = validate_transform_fields(" Short ", "Brief.").unwrap();
        assert_eq!(ok, ("Short".to_string(), "Brief.".to_string()));
        assert!(validate_transform_fields("  ", "prompt").is_err());
        assert!(validate_transform_fields("name", "\n").is_err());
        let long_name = "n".repeat(MAX_NAME_CHARS + 1);
        assert!(validate_transform_fields(&long_name, "prompt").is_err());
        let long_prompt = "p".repeat(MAX_PROMPT_CHARS + 1);
        assert!(validate_transform_fields("name", &long_prompt).is_err());
    }

    #[test]
    fn new_ids_never_collide() {
        assert_eq!(new_custom_id(&[], 42), "custom_42");
        let existing = vec![custom("custom_42", "A"), custom("custom_42_2", "B")];
        assert_eq!(new_custom_id(&existing, 42), "custom_42_3");
    }

    #[test]
    fn binding_ids_round_trip() {
        let id = transform_binding_id("c7");
        assert_eq!(id, "transform_run_c7");
        assert_eq!(transform_id_from_binding(&id), Some("c7"));
        assert_eq!(transform_id_from_binding("transform_run_"), None);
        assert_eq!(transform_id_from_binding("transform_picker"), None);
        assert_eq!(transform_id_from_binding("transcribe"), None);
    }

    #[test]
    fn command_mode_binding_waits_for_the_feature() {
        let mut settings = get_default_settings();
        assert!(!settings.command_mode_enabled);
        let command = COMMAND_MODE_BINDING_ID;
        let picker = TRANSFORM_PICKER_BINDING_ID;
        assert!(!should_register_default_binding(command, &settings));
        assert!(should_register_default_binding(picker, &settings));
        settings.command_mode_enabled = true;
        assert!(should_register_default_binding(command, &settings));
    }

    #[test]
    fn default_settings_include_the_new_bindings() {
        let settings = get_default_settings();
        for id in [TRANSFORM_PICKER_BINDING_ID, COMMAND_MODE_BINDING_ID] {
            let binding = settings.bindings.get(id).expect("binding present");
            assert!(!binding.current_binding.is_empty());
        }
    }

    #[test]
    fn extra_bindings_only_cover_existing_transforms() {
        let mut settings = get_default_settings();
        settings.custom_transforms = vec![custom("c1", "Shorter")];
        for transform_id in [POLISH_ID, "c1", "deleted"] {
            let id = transform_binding_id(transform_id);
            settings.bindings.insert(id.clone(), binding(&id));
        }
        let extra = extra_bindings(&settings);
        let got: Vec<&str> = extra.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(got, vec!["transform_run_c1", "transform_run_polish"]);
    }

    #[test]
    fn shortcut_suggestions_skip_used_combinations() {
        let candidates = transform_shortcut_candidates();
        assert_eq!(candidates.len(), 9);
        let used = vec![candidates[0].to_uppercase(), candidates[1].clone()];
        let free = free_transform_shortcuts(&used);
        assert_eq!(free.first(), Some(&candidates[2]));
        assert_eq!(free.len(), 7);
    }
}
