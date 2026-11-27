//! The floating Scratchpad: an always-on-top window with tabs, persisted
//! locally with a simple per-note version history. While it is focused,
//! dictation is inserted into it directly instead of being pasted.

pub mod history;

use history::{ScratchpadData, ScratchpadNote};
use log::{debug, warn};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_store::{Store, StoreExt};

/// Global shortcut that shows or hides the Scratchpad.
pub const SCRATCHPAD_BINDING_ID: &str = "scratchpad_toggle";
pub const SCRATCHPAD_WINDOW_LABEL: &str = "scratchpad";

const STORE_PATH: &str = "scratchpad_store.json";
const STORE_KEY: &str = "scratchpad";
const MAX_NOTES: usize = 100;
const MAX_TITLE_CHARS: usize = 80;
const MAX_NOTE_BYTES: usize = 1_000_000;

/// Serialises load-modify-save so concurrent commands cannot lose edits.
static STORE_LOCK: Mutex<()> = Mutex::new(());
static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn new_id(prefix: &str) -> String {
    let n = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{}_{n}", now_millis())
}

fn open_store(app: &AppHandle) -> Result<Arc<Store<tauri::Wry>>, String> {
    app.store(crate::portable::store_path(STORE_PATH))
        .map_err(|e| format!("Failed to open the scratchpad store: {e}"))
}

/// Never falls back to an empty pad on a parse error: saving that would
/// overwrite the user's notes.
fn parse(value: serde_json::Value) -> Result<ScratchpadData, String> {
    serde_json::from_value(value)
        .map_err(|_| "The scratchpad file could not be read".to_string())
}

fn load(app: &AppHandle) -> Result<ScratchpadData, String> {
    let store = open_store(app)?;
    match store.get(STORE_KEY) {
        Some(value) => parse(value),
        None => Ok(ScratchpadData::default()),
    }
}

fn save(app: &AppHandle, data: &ScratchpadData) -> Result<(), String> {
    let store = open_store(app)?;
    let value = serde_json::to_value(data)
        .map_err(|e| format!("Failed to encode the scratchpad: {e}"))?;
    store.set(STORE_KEY, value);
    store
        .save()
        .map_err(|e| format!("Failed to save the scratchpad: {e}"))
}

fn update<T, F>(app: &AppHandle, change: F) -> Result<T, String>
where
    F: FnOnce(&mut ScratchpadData) -> Result<T, String>,
{
    let _guard = STORE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut data = load(app)?;
    let result = change(&mut data)?;
    save(app, &data)?;
    Ok(result)
}

fn find_note<'a>(
    data: &'a mut ScratchpadData,
    id: &str,
) -> Result<&'a mut ScratchpadNote, String> {
    let note = data.notes.iter_mut().find(|n| n.id == id);
    note.ok_or_else(|| format!("Note '{id}' not found"))
}

// ----------------------------------------------------------------------------
// Window
// ----------------------------------------------------------------------------

fn build_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    let url = WebviewUrl::App("src/scratchpad/index.html".into());
    let mut builder = WebviewWindowBuilder::new(app, SCRATCHPAD_WINDOW_LABEL, url)
        .title("Typist Scratchpad")
        .inner_size(440.0, 560.0)
        .min_inner_size(320.0, 280.0)
        .always_on_top(true)
        .visible(false)
        .on_navigation(|url| {
            crate::security::webview::is_allowed_navigation(url, cfg!(debug_assertions))
        });
    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }
    builder.build().map_err(|e| e.to_string())
}

fn show_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    let _ = window.unminimize();
    window.show().map_err(|e| e.to_string())?;
    let _ = window.set_focus();
    Ok(())
}

/// Show the Scratchpad (creating it on first use), bring it forward if it is
/// behind other windows, or hide it if it is already in front.
pub fn toggle_window(app: &AppHandle) -> Result<(), String> {
    let Some(window) = app.get_webview_window(SCRATCHPAD_WINDOW_LABEL) else {
        let window = build_window(app)?;
        return show_window(&window);
    };
    let visible = window.is_visible().unwrap_or(false);
    let focused = window.is_focused().unwrap_or(false);
    if visible && focused {
        window.hide().map_err(|e| e.to_string())
    } else {
        show_window(&window)
    }
}

/// Toggle from a shortcut handler without blocking it.
pub fn toggle_window_in_background(app: &AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = toggle_window(&handle) {
            warn!("Could not toggle the scratchpad: {e}");
        }
    });
}

/// When the Scratchpad has focus, hand it the text to insert at its cursor
/// and return true; otherwise return false so the caller pastes as usual.
pub fn insert_if_focused(app: &AppHandle, text: &str) -> bool {
    let Some(window) = app.get_webview_window(SCRATCHPAD_WINDOW_LABEL) else {
        return false;
    };
    let visible = window.is_visible().unwrap_or(false);
    if !visible || !window.is_focused().unwrap_or(false) {
        return false;
    }
    match app.emit_to(SCRATCHPAD_WINDOW_LABEL, "scratchpad-insert", text) {
        Ok(()) => {
            debug!("Inserted text into the scratchpad");
            true
        }
        Err(e) => {
            warn!("Could not insert into the scratchpad: {e}");
            false
        }
    }
}

// ----------------------------------------------------------------------------
// Commands
// ----------------------------------------------------------------------------

#[tauri::command]
#[specta::specta]
pub async fn toggle_scratchpad_window(app: AppHandle) -> Result<(), String> {
    toggle_window(&app)
}

// All notes, with a first note created when there are none.
#[tauri::command]
#[specta::specta]
pub fn get_scratchpad(app: AppHandle) -> Result<ScratchpadData, String> {
    update(&app, |data| {
        history::ensure_active_note(data, new_id("note"), now_millis());
        Ok(data.clone())
    })
}

#[tauri::command]
#[specta::specta]
pub fn create_scratchpad_note(app: AppHandle) -> Result<ScratchpadNote, String> {
    update(&app, |data| {
        if data.notes.len() >= MAX_NOTES {
            return Err(format!("The scratchpad holds at most {MAX_NOTES} notes"));
        }
        let note = ScratchpadNote::new(new_id("note"), now_millis());
        data.notes.push(note.clone());
        data.active_note_id = Some(note.id.clone());
        Ok(note)
    })
}

// Autosave of the note text. Does not create a version; see
// `snapshot_scratchpad_note`.
#[tauri::command]
#[specta::specta]
pub fn update_scratchpad_note(app: AppHandle, id: String, content: String) -> Result<(), String> {
    if content.len() > MAX_NOTE_BYTES {
        return Err("This note is too large to save".to_string());
    }
    update(&app, |data| {
        let note = find_note(data, &id)?;
        if note.content != content {
            note.content = content;
            note.updated_at = now_millis();
        }
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub fn rename_scratchpad_note(app: AppHandle, id: String, title: String) -> Result<(), String> {
    let title: String = title.trim().chars().take(MAX_TITLE_CHARS).collect();
    update(&app, |data| {
        let note = find_note(data, &id)?;
        note.title = title;
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub fn delete_scratchpad_note(app: AppHandle, id: String) -> Result<ScratchpadData, String> {
    update(&app, |data| {
        if !history::remove_note(data, &id) {
            return Err(format!("Note '{id}' not found"));
        }
        history::ensure_active_note(data, new_id("note"), now_millis());
        Ok(data.clone())
    })
}

#[tauri::command]
#[specta::specta]
pub fn set_active_scratchpad_note(app: AppHandle, id: String) -> Result<(), String> {
    update(&app, |data| {
        find_note(data, &id)?;
        data.active_note_id = Some(id);
        Ok(())
    })
}

// Called after a pause in typing: saves a version when the note changed.
// Returns whether a version was added.
#[tauri::command]
#[specta::specta]
pub fn snapshot_scratchpad_note(app: AppHandle, id: String) -> Result<bool, String> {
    update(&app, |data| {
        let note = find_note(data, &id)?;
        Ok(history::snapshot(note, new_id("version"), now_millis()))
    })
}

#[tauri::command]
#[specta::specta]
pub fn restore_scratchpad_version(
    app: AppHandle,
    note_id: String,
    version_id: String,
) -> Result<ScratchpadNote, String> {
    update(&app, |data| {
        let note = find_note(data, &note_id)?;
        if !history::restore(note, &version_id, new_id("version"), now_millis()) {
            return Err(format!("Version '{version_id}' not found"));
        }
        Ok(note.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPABILITY: &str = include_str!("../../capabilities/floating-windows.json");

    #[test]
    fn floating_windows_get_only_core_permissions() {
        let cap: serde_json::Value = serde_json::from_str(CAPABILITY).unwrap();
        let windows = cap["windows"].as_array().unwrap();
        let picker = crate::transforms::PICKER_WINDOW_LABEL;
        for label in [SCRATCHPAD_WINDOW_LABEL, picker] {
            assert!(windows.iter().any(|w| w == label), "{label} missing");
        }
        assert_eq!(cap["permissions"], serde_json::json!(["core:default"]));
    }

    #[test]
    fn ids_are_unique_within_a_millisecond() {
        let a = new_id("note");
        let b = new_id("note");
        assert_ne!(a, b);
        assert!(a.starts_with("note_"));
    }
}
