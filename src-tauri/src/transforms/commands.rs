//! Tauri commands for managing transforms and Command Mode.

use super::registry::{self, Transform, COMMAND_MODE_BINDING_ID};
use crate::settings::{self, ShortcutBinding};
use crate::shortcut;
use log::debug;
use tauri::AppHandle;

// Built-in transforms followed by the user's custom ones.
#[tauri::command]
#[specta::specta]
pub fn get_transforms(app: AppHandle) -> Vec<Transform> {
    let settings = settings::get_settings(&app);
    registry::all_transforms(&settings.custom_transforms)
}

#[tauri::command]
#[specta::specta]
pub fn add_custom_transform(
    app: AppHandle,
    name: String,
    prompt: String,
) -> Result<Transform, String> {
    let (name, prompt) = registry::validate_transform_fields(&name, &prompt)?;
    let mut settings = settings::get_settings(&app);
    let now = chrono::Utc::now().timestamp_millis();
    let transform = Transform {
        id: registry::new_custom_id(&settings.custom_transforms, now),
        name,
        prompt,
        built_in: false,
    };
    settings.custom_transforms.push(transform.clone());
    settings::write_settings(&app, settings);
    Ok(transform)
}

#[tauri::command]
#[specta::specta]
pub fn update_custom_transform(
    app: AppHandle,
    id: String,
    name: String,
    prompt: String,
) -> Result<(), String> {
    if registry::is_builtin_id(&id) {
        return Err("Built-in transforms cannot be changed".to_string());
    }
    let (name, prompt) = registry::validate_transform_fields(&name, &prompt)?;
    let mut settings = settings::get_settings(&app);
    let Some(existing) = settings.custom_transforms.iter_mut().find(|t| t.id == id) else {
        return Err(format!("Transform '{id}' not found"));
    };
    existing.name = name.clone();
    existing.prompt = prompt;
    // Keep a per-transform shortcut's label in step with the transform.
    let binding_id = registry::transform_binding_id(&id);
    if let Some(binding) = settings.bindings.get_mut(&binding_id) {
        binding.name = name;
    }
    settings::write_settings(&app, settings);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn delete_custom_transform(app: AppHandle, id: String) -> Result<(), String> {
    if registry::is_builtin_id(&id) {
        return Err("Built-in transforms cannot be deleted".to_string());
    }
    let mut settings = settings::get_settings(&app);
    let before = settings.custom_transforms.len();
    settings.custom_transforms.retain(|t| t.id != id);
    if settings.custom_transforms.len() == before {
        return Err(format!("Transform '{id}' not found"));
    }
    let binding_id = registry::transform_binding_id(&id);
    if let Some(binding) = settings.bindings.remove(&binding_id) {
        if let Err(e) = shortcut::unregister_shortcut(&app, binding) {
            debug!("Transform shortcut was not registered: {e}");
        }
    }
    if settings.transform_after_dictation_id.as_deref() == Some(id.as_str()) {
        settings.transform_after_dictation_id = None;
    }
    settings::write_settings(&app, settings);
    Ok(())
}

// Give a transform its own shortcut (`enabled`) or remove it. A new shortcut
// starts on the first free suggestion; the user can then re-record it like
// any other binding.
#[tauri::command]
#[specta::specta]
pub fn set_transform_shortcut(
    app: AppHandle,
    id: String,
    enabled: bool,
) -> Result<Option<ShortcutBinding>, String> {
    let mut settings = settings::get_settings(&app);
    let found = registry::find_transform(&settings.custom_transforms, &id);
    let Some(transform) = found else {
        return Err(format!("Transform '{id}' not found"));
    };
    let binding_id = registry::transform_binding_id(&id);
    if let Some(existing) = settings.bindings.remove(&binding_id) {
        if let Err(e) = shortcut::unregister_shortcut(&app, existing) {
            debug!("Transform shortcut was not registered: {e}");
        }
    }
    if !enabled {
        settings::write_settings(&app, settings);
        return Ok(None);
    }

    let used: Vec<String> = settings
        .bindings
        .values()
        .map(|b| b.current_binding.clone())
        .collect();
    let name = transform.name;
    let description = format!("Runs the {name} transform on the selected text.");
    let mut last_error = "Every suggested shortcut is already in use".to_string();
    for key in registry::free_transform_shortcuts(&used) {
        let binding = ShortcutBinding {
            id: binding_id.clone(),
            name: name.clone(),
            description: description.clone(),
            default_binding: key.clone(),
            current_binding: key,
        };
        match shortcut::register_shortcut(&app, binding.clone()) {
            Ok(()) => {
                settings.bindings.insert(binding_id, binding.clone());
                settings::write_settings(&app, settings);
                return Ok(Some(binding));
            }
            Err(e) => last_error = e,
        }
    }
    settings::write_settings(&app, settings);
    Err(last_error)
}

// Choose the transform applied to every dictation, or `None` for none.
#[tauri::command]
#[specta::specta]
pub fn set_transform_after_dictation(app: AppHandle, id: Option<String>) -> Result<(), String> {
    let mut settings = settings::get_settings(&app);
    if let Some(id) = &id {
        if registry::find_transform(&settings.custom_transforms, id).is_none() {
            return Err(format!("Transform '{id}' not found"));
        }
    }
    settings.transform_after_dictation_id = id;
    settings::write_settings(&app, settings);
    Ok(())
}

// Turn Command Mode on or off, claiming or releasing its shortcut.
#[tauri::command]
#[specta::specta]
pub fn change_command_mode_enabled_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    let mut settings = settings::get_settings(&app);
    let command_binding = settings.bindings.get(COMMAND_MODE_BINDING_ID).cloned();

    // Claim the shortcut first: the setting is only saved once it works, so
    // a taken shortcut never leaves Command Mode "on" without a key.
    if let Some(binding) = command_binding {
        if enabled {
            shortcut::register_shortcut(&app, binding)?;
        } else if let Err(e) = shortcut::unregister_shortcut(&app, binding) {
            debug!("Command Mode shortcut was not registered: {e}");
        }
    }

    settings.command_mode_enabled = enabled;
    settings::write_settings(&app, settings);
    Ok(())
}
