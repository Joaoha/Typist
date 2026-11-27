//! Transforms (rewrite the selected text with an LLM prompt), the transform
//! picker, and Command Mode (speak an instruction against the selection).
//!
//! All three reuse the post-processing provider and its security gate, the
//! normal paste path, and (for Command Mode) the recording and transcription
//! pipeline via the [`crate::TranscriptionCoordinator`].

pub mod commands;
mod llm;
pub mod prompt;
pub mod registry;
mod selection;

pub use registry::Transform;

use crate::actions::{prepare_spoken_instruction, ProcessedTranscription};
use crate::settings::get_settings;
use crate::tray::{change_tray_icon, TrayIconState};
use crate::utils::{hide_recording_overlay, show_overlay_error, show_processing_overlay};
use crate::TranscriptionCoordinator;
use log::warn;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

/// Let the user finish releasing the shortcut before the copy keystroke, so
/// held modifiers do not turn Ctrl+C into another combination.
const KEY_RELEASE_SETTLE: Duration = Duration::from_millis(120);
/// Time for the previous app to take focus back after the picker closes.
const FOCUS_SETTLE: Duration = Duration::from_millis(250);

pub const PICKER_WINDOW_LABEL: &str = "transform_picker";

/// A failure reported to the frontend: a stable kind plus an optional,
/// content-free detail.
type Failure = (&'static str, Option<String>);

#[derive(Clone, Serialize)]
struct TransformErrorEvent {
    kind: &'static str,
    detail: Option<String>,
}

/// Tell the main window (toast) that a transform failed.
fn emit_error(app: &AppHandle, kind: &'static str, detail: Option<String>) {
    warn!("Transform did not complete: {kind}");
    let _ = app.emit("transform-error", TransformErrorEvent { kind, detail });
}

/// Report a failure where the user is looking: the overlay (the main window
/// is usually hidden) as well as a toast in the main window.
fn report_error(app: &AppHandle, kind: &'static str, detail: Option<String>) {
    emit_error(app, kind, detail);
    show_overlay_error(app, kind);
}

/// End a run: hide the overlay on success, or replace it with the error.
fn finish(app: &AppHandle, outcome: Result<(), Failure>) {
    match outcome {
        Ok(()) => hide_recording_overlay(app),
        Err((kind, detail)) => report_error(app, kind, detail),
    }
}

/// Only one transform runs at a time; a second shortcut press while one is
/// in flight is reported instead of racing for the clipboard.
static BUSY: AtomicBool = AtomicBool::new(false);

struct BusyGuard;

impl BusyGuard {
    fn acquire() -> Option<BusyGuard> {
        if BUSY.swap(true, Ordering::SeqCst) {
            None
        } else {
            Some(BusyGuard)
        }
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::SeqCst);
    }
}

/// Handle shortcut events owned by this feature (and the Scratchpad toggle).
/// Returns `false` for bindings that belong to someone else.
pub fn handle_shortcut_event(
    app: &AppHandle,
    binding_id: &str,
    hotkey_string: &str,
    is_pressed: bool,
) -> bool {
    if binding_id == registry::COMMAND_MODE_BINDING_ID {
        // Command Mode is always hold-to-talk, whatever the dictation mode.
        if get_settings(app).command_mode_enabled {
            if let Some(coordinator) = app.try_state::<TranscriptionCoordinator>() {
                coordinator.send_input(binding_id, hotkey_string, is_pressed, true);
            }
        }
        return true;
    }
    if binding_id == crate::scratchpad::SCRATCHPAD_BINDING_ID {
        if is_pressed {
            crate::scratchpad::toggle_window_in_background(app);
        }
        return true;
    }
    // Transforms fire on release, once the user has let go of the keys.
    if binding_id == registry::TRANSFORM_PICKER_BINDING_ID {
        if !is_pressed {
            open_picker_from_shortcut(app.clone());
        }
        return true;
    }
    if let Some(transform_id) = registry::transform_id_from_binding(binding_id) {
        if !is_pressed {
            run_transform_from_shortcut(app.clone(), transform_id.to_string());
        }
        return true;
    }
    false
}

fn capture_or_report(app: &AppHandle) -> Option<String> {
    std::thread::sleep(KEY_RELEASE_SETTLE);
    match selection::capture_selection(app) {
        Ok(Some(text)) => Some(text),
        Ok(None) => {
            report_error(app, "no_selection", None);
            None
        }
        Err(e) => {
            report_error(app, "capture_failed", Some(e));
            None
        }
    }
}

fn run_transform_from_shortcut(app: AppHandle, transform_id: String) {
    std::thread::spawn(move || {
        let Some(_busy) = BusyGuard::acquire() else {
            report_error(&app, "busy", None);
            return;
        };
        let Some(text) = capture_or_report(&app) else {
            return;
        };
        tauri::async_runtime::block_on(run_transform_on_text(&app, &transform_id, text));
    });
}

fn paste_owned(app: AppHandle, text: String) -> Result<(), String> {
    selection::paste_result(&app, text)
}

async fn paste_in_background(app: &AppHandle, text: String) -> Result<(), Failure> {
    let handle = app.clone();
    let task = tauri::async_runtime::spawn_blocking(move || paste_owned(handle, text));
    match task.await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(("paste_failed", Some(e))),
        Err(e) => Err(("paste_failed", Some(e.to_string()))),
    }
}

async fn transform_outcome(
    app: &AppHandle,
    transform_id: &str,
    text: String,
) -> Result<(), Failure> {
    let settings = get_settings(app);
    let found = registry::find_transform(&settings.custom_transforms, transform_id);
    let Some(transform) = found else {
        return Err(("unknown_transform", None));
    };
    show_processing_overlay(app);
    let parts = prompt::build_transform_prompt(&transform.prompt, &text);
    let reply = llm::complete(&settings, parts)
        .await
        .map_err(|e| (e.kind(), e.detail()))?;
    let cleaned = prompt::clean_output(&reply);
    let output = prompt::preserve_edge_whitespace(&text, &cleaned);
    if output.is_empty() {
        return Err(("empty_response", None));
    }
    paste_in_background(app, output).await
}

/// Run a transform on already-captured text and paste the result over the
/// selection it came from.
async fn run_transform_on_text(app: &AppHandle, transform_id: &str, text: String) {
    let outcome = transform_outcome(app, transform_id, text).await;
    finish(app, outcome);
}

// ----------------------------------------------------------------------------
// Picker
// ----------------------------------------------------------------------------

/// Text captured for the picker, waiting for the user's choice.
struct PendingPick {
    text: String,
    foreground: Option<isize>,
}

static PENDING_PICK: Mutex<Option<PendingPick>> = Mutex::new(None);

fn pending_slot() -> MutexGuard<'static, Option<PendingPick>> {
    PENDING_PICK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn open_picker_from_shortcut(app: AppHandle) {
    std::thread::spawn(move || {
        let Some(_busy) = BusyGuard::acquire() else {
            report_error(&app, "busy", None);
            return;
        };
        let foreground = foreground_window();
        let Some(text) = capture_or_report(&app) else {
            return;
        };
        *pending_slot() = Some(PendingPick { text, foreground });
        if let Err(e) = show_picker(&app) {
            *pending_slot() = None;
            report_error(&app, "picker_failed", Some(e));
        }
    });
}

fn build_picker(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    let url = WebviewUrl::App("src/transform-picker/index.html".into());
    let mut builder = WebviewWindowBuilder::new(app, PICKER_WINDOW_LABEL, url)
        .title("Transforms")
        .inner_size(340.0, 380.0)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .center()
        .visible(false)
        .on_navigation(|url| {
            crate::security::webview::is_allowed_navigation(url, cfg!(debug_assertions))
        });
    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }
    builder.build().map_err(|e| e.to_string())
}

fn show_picker(app: &AppHandle) -> Result<(), String> {
    let window = match app.get_webview_window(PICKER_WINDOW_LABEL) {
        Some(window) => window,
        None => build_picker(app)?,
    };
    let _ = window.center();
    window.show().map_err(|e| e.to_string())?;
    let _ = window.set_focus();
    let _ = app.emit_to(PICKER_WINDOW_LABEL, "transform-picker-open", ());
    Ok(())
}

fn hide_picker(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(PICKER_WINDOW_LABEL) {
        let _ = window.hide();
    }
}

/// The window that had focus before the picker opened (Windows only).
#[cfg(target_os = "windows")]
fn foreground_window() -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    // SAFETY: GetForegroundWindow has no preconditions.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        None
    } else {
        Some(hwnd.0 as isize)
    }
}

/// The process id of the frontmost app before the picker opened (macOS).
#[cfg(target_os = "macos")]
fn foreground_window() -> Option<isize> {
    use objc2_app_kit::NSWorkspace;
    let frontmost = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    let pid = frontmost.processIdentifier();
    if pid <= 0 {
        None
    } else {
        Some(pid as isize)
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn foreground_window() -> Option<isize> {
    None
}

/// Give focus back to the app the selection came from, so the paste lands
/// there and not in the picker. Only the picker is hidden: the Scratchpad and
/// main window stay as they are.
fn restore_focus(app: &AppHandle, foreground: Option<isize>) {
    #[cfg(target_os = "windows")]
    if let Some(raw) = foreground {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
        // SAFETY: the handle came from GetForegroundWindow; a stale handle
        // only makes the call fail.
        let _ = unsafe { SetForegroundWindow(HWND(raw as *mut core::ffi::c_void)) };
    }
    #[cfg(target_os = "macos")]
    if let Some(pid) = foreground {
        use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
        let target = NSRunningApplication::runningApplicationWithProcessIdentifier(pid as i32);
        if let Some(target) = target {
            let _ = target.activateWithOptions(NSApplicationActivationOptions(0));
        }
    }
    let _ = (app, foreground);
}

// The user chose a transform in the picker.
#[tauri::command]
#[specta::specta]
pub async fn pick_transform(app: AppHandle, id: String) -> Result<(), String> {
    let Some(pending) = pending_slot().take() else {
        return Err("No selection is waiting for a transform".to_string());
    };
    std::thread::spawn(move || {
        restore_focus(&app, pending.foreground);
        hide_picker(&app);
        std::thread::sleep(FOCUS_SETTLE);
        let Some(_busy) = BusyGuard::acquire() else {
            report_error(&app, "busy", None);
            return;
        };
        tauri::async_runtime::block_on(run_transform_on_text(&app, &id, pending.text));
    });
    Ok(())
}

// The user dismissed the picker. The captured text is dropped. Focus goes
// back to the original app only when asked (Escape): after a click elsewhere
// the user has already chosen where focus should be.
#[tauri::command]
#[specta::specta]
pub async fn cancel_transform_picker(app: AppHandle, restore_focus: bool) -> Result<(), String> {
    let pending = pending_slot().take();
    if let Some(pending) = pending.filter(|_| restore_focus) {
        self::restore_focus(&app, pending.foreground);
    }
    hide_picker(&app);
    Ok(())
}

// ----------------------------------------------------------------------------
// After every dictation
// ----------------------------------------------------------------------------

/// Run the transform chosen in settings on a finished dictation. On any
/// failure the dictation is pasted unchanged.
pub(crate) async fn on_dictation(
    app: &AppHandle,
    mut processed: ProcessedTranscription,
) -> ProcessedTranscription {
    let settings = get_settings(app);
    let Some(transform_id) = settings.transform_after_dictation_id.clone() else {
        return processed;
    };
    // Snippet expansions are user-authored and never rewritten by an LLM
    // (the same rule cleanup follows), and a formatted snippet's HTML would
    // no longer match a rewritten plain text.
    if processed.final_text.trim().is_empty() || processed.snippet_expanded {
        return processed;
    }
    let found = registry::find_transform(&settings.custom_transforms, &transform_id);
    let Some(transform) = found else {
        return processed;
    };
    show_processing_overlay(app);
    let parts = prompt::build_transform_prompt(&transform.prompt, &processed.final_text);
    match llm::complete(&settings, parts).await {
        Ok(reply) => {
            let output = prompt::clean_output(&reply);
            if !output.is_empty() {
                processed.post_processed_text = Some(output.clone());
                processed.post_process_prompt = Some(transform.prompt.clone());
                processed.final_text = output;
                processed.rich_html = None;
            }
        }
        // Dictation continues with the unchanged text, and its paste hides
        // the overlay at once, so only the toast is used here.
        Err(e) => emit_error(app, e.kind(), e.detail()),
    }
    processed
}

// ----------------------------------------------------------------------------
// Command Mode
// ----------------------------------------------------------------------------

fn capture_quietly(app: AppHandle) -> Option<String> {
    std::thread::sleep(KEY_RELEASE_SETTLE);
    match selection::capture_selection(&app) {
        Ok(selection) => selection,
        Err(e) => {
            warn!("Command Mode could not read the selection: {e}");
            None
        }
    }
}

async fn command_mode_outcome(app: &AppHandle, transcript: String) -> Result<(), Failure> {
    let Some(_busy) = BusyGuard::acquire() else {
        return Err(("busy", None));
    };
    if transcript.trim().is_empty() {
        return Err(("no_instruction", None));
    }
    // Custom words and corrections are already applied by the transcription
    // manager; dictation cleanup, tone and snippets are not (see the helper).
    let instruction = prepare_spoken_instruction(app, &transcript).await;
    show_processing_overlay(app);
    let handle = app.clone();
    let task = tauri::async_runtime::spawn_blocking(move || capture_quietly(handle));
    let selection = task.await.unwrap_or(None);

    let settings = get_settings(app);
    let parts = prompt::build_command_prompt(&instruction, selection.as_deref());
    let reply = llm::complete(&settings, parts)
        .await
        .map_err(|e| (e.kind(), e.detail()))?;
    let cleaned = prompt::clean_output(&reply);
    let output = match &selection {
        Some(selected) => prompt::preserve_edge_whitespace(selected, &cleaned),
        None => cleaned,
    };
    if output.is_empty() {
        return Err(("empty_response", None));
    }
    paste_in_background(app, output).await
}

/// Apply a transcribed Command Mode instruction: edit the selection if there
/// is one, otherwise insert the generated text at the cursor.
pub(crate) async fn run_command_mode(app: &AppHandle, instruction: String) {
    let outcome = command_mode_outcome(app, instruction).await;
    change_tray_icon(app, TrayIconState::Idle);
    finish(app, outcome);
}
