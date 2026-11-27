//! Reading the selection of the focused app (simulated copy) and writing a
//! result back over it (simulated paste). Both keep the user's clipboard.
//!
//! These block for a few hundred milliseconds and hop to the main thread for
//! keystrokes, so they must be called from a worker thread, never from the
//! main thread or an async task.

use crate::input::EnigoState;
use log::debug;
use std::sync::mpsc;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;

/// Marker written to the clipboard before the copy keystroke. If it is still
/// there afterwards, nothing was selected.
const PROBE_PREFIX: &str = "\u{2063}typist-selection-probe-";
const POLL_INTERVAL: Duration = Duration::from_millis(40);
const POLL_ATTEMPTS: u32 = 15;
const MAIN_THREAD_TIMEOUT: Duration = Duration::from_secs(5);

/// Run `f` on the main thread and wait for its result.
fn on_main_thread<T, F>(app: &AppHandle, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&AppHandle) -> Result<T, String> + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let result = f(&handle);
        let _ = tx.send(result);
    })
    .map_err(|e| format!("Failed to run on the main thread: {e}"))?;
    match rx.recv_timeout(MAIN_THREAD_TIMEOUT) {
        Ok(result) => result,
        Err(_) => Err("Timed out waiting for the main thread".to_string()),
    }
}

fn send_copy_keystroke(app: &AppHandle) -> Result<(), String> {
    on_main_thread(app, |handle| {
        let state = handle
            .try_state::<EnigoState>()
            .ok_or_else(|| "Keyboard input is not initialised".to_string())?;
        let mut enigo = state
            .0
            .lock()
            .map_err(|_| "Keyboard input is unavailable".to_string())?;
        crate::input::send_copy_ctrl_c(&mut enigo)
    })
}

/// Copy the focused app's selection and return it, restoring the clipboard
/// afterwards. `Ok(None)` means nothing (or only whitespace) was selected.
pub fn capture_selection(app: &AppHandle) -> Result<Option<String>, String> {
    let clipboard = app.clipboard();
    let previous = clipboard.read_text().unwrap_or_default();
    let probe = format!("{PROBE_PREFIX}{}", chrono::Utc::now().timestamp_millis());
    clipboard
        .write_text(probe.as_str())
        .map_err(|e| format!("Failed to prepare the clipboard: {e}"))?;

    let copied = send_copy_keystroke(app);

    let mut captured: Option<String> = None;
    if copied.is_ok() {
        for _ in 0..POLL_ATTEMPTS {
            std::thread::sleep(POLL_INTERVAL);
            match clipboard.read_text() {
                Ok(text) if text != probe => {
                    captured = Some(text);
                    break;
                }
                _ => {}
            }
        }
    }

    // Always put the user's clipboard back, even when the copy failed.
    if let Err(e) = clipboard.write_text(previous.as_str()) {
        debug!("Failed to restore the clipboard after copying: {e}");
    }
    copied?;

    Ok(captured.filter(|text| !text.trim().is_empty()))
}

/// Paste `text` over the current selection in the focused app (or insert it
/// at the cursor), using the configured paste method.
pub fn paste_result(app: &AppHandle, text: String) -> Result<(), String> {
    on_main_thread(app, move |handle| paste_on(handle, text))
}

fn paste_on(handle: &AppHandle, text: String) -> Result<(), String> {
    crate::clipboard::paste_replacement(text, handle.clone())
}
