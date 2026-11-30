//! Ask mode's "Record this call?" prompt: a small branded window in the
//! bottom-right corner of the primary monitor's work area, always on top and
//! shown even while the main window is hidden in the tray.
//!
//! One prompt is pending at a time, and each detected call gets at most one.
//! Record starts the meeting; Dismiss, closing the window, the call ending
//! first, or no answer within [`PROMPT_TIMEOUT`] all leave the call
//! unrecorded. Each prompt carries an id, so a late answer to an earlier
//! prompt cannot act on a newer one.

use super::rules::CallApp;
use super::{start_for_call, AutoState};
use log::{error, info, warn};
use serde::Serialize;
use specta::Type;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, LogicalPosition, Manager, WebviewUrl, WebviewWindowBuilder};

pub const PROMPT_WINDOW_LABEL: &str = "call_prompt";

/// Sent to the prompt window when it is shown for a new call.
pub const PROMPT_OPEN_EVENT: &str = "call-prompt-open";

/// How long the prompt waits for an answer before it counts as Dismiss.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(30);

/// Window size in logical pixels.
const WIDTH: f64 = 360.0;
const HEIGHT: f64 = 150.0;

/// Gap between the window and the edges of the work area.
const MARGIN: f64 = 16.0;

/// What the prompt window shows.
#[derive(Clone, Debug, Serialize, Type)]
pub struct CallPrompt {
    /// Identifies this prompt in answer_call_prompt.
    pub id: u32,
    /// Product name of the meeting app, e.g. "Microsoft Teams".
    pub app: String,
    /// Seconds left before the prompt dismisses itself.
    pub remaining_secs: u32,
}

struct Pending {
    id: u32,
    call: CallApp,
    state: Arc<Mutex<AutoState>>,
    shown_at: Instant,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

fn pending_slot() -> MutexGuard<'static, Option<Pending>> {
    PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Take the pending prompt if it is `id`.
fn take_if(id: u32) -> Option<Pending> {
    let mut slot = pending_slot();
    if slot.as_ref().is_some_and(|p| p.id == id) {
        slot.take()
    } else {
        None
    }
}

/// Logical top-left corner that puts the window in the bottom-right of the
/// primary monitor's work area (clear of the taskbar or Dock).
fn corner_position(app: &AppHandle) -> Option<(f64, f64)> {
    let monitor = app.primary_monitor().ok().flatten()?;
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let left = f64::from(area.position.x) / scale;
    let top = f64::from(area.position.y) / scale;
    let width = f64::from(area.size.width) / scale;
    let height = f64::from(area.size.height) / scale;
    let x = left + width - WIDTH - MARGIN;
    let y = top + height - HEIGHT - MARGIN;
    Some((x, y))
}

fn build_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    let url = WebviewUrl::App("src/call-prompt/index.html".into());
    let mut builder = WebviewWindowBuilder::new(app, PROMPT_WINDOW_LABEL, url)
        .title("Typist")
        .inner_size(WIDTH, HEIGHT)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .shadow(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .accept_first_mouse(true)
        // Appear without taking focus from the call; a click focuses it.
        .focused(false)
        .visible(false)
        .on_navigation(|url| {
            crate::security::webview::is_allowed_navigation(url, cfg!(debug_assertions))
        });
    if let Some((x, y)) = corner_position(app) {
        builder = builder.position(x, y);
    }
    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }
    builder.build().map_err(|e| e.to_string())
}

fn show_window(app: &AppHandle) -> Result<(), String> {
    let window = match app.get_webview_window(PROMPT_WINDOW_LABEL) {
        Some(window) => window,
        None => build_window(app)?,
    };
    // The primary monitor or its taskbar may have moved since last time.
    if let Some((x, y)) = corner_position(app) {
        let _ = window.set_position(LogicalPosition::new(x, y));
    }
    window.show().map_err(|e| e.to_string())?;
    let _ = window.set_always_on_top(true);
    // A window that already exists hears this; a new one asks for the
    // prompt itself when its page has loaded.
    let _ = app.emit_to(PROMPT_WINDOW_LABEL, PROMPT_OPEN_EVENT, ());
    Ok(())
}

fn hide_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(PROMPT_WINDOW_LABEL) {
        let _ = window.hide();
    }
}

/// Ask whether to record `call`. The answer arrives through
/// [`answer_call_prompt`], or the prompt times out as Dismiss.
pub(super) fn show(app: &AppHandle, state: Arc<Mutex<AutoState>>, call: CallApp) {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    *pending_slot() = Some(Pending {
        id,
        call,
        state,
        shown_at: Instant::now(),
    });
    if let Err(e) = show_window(app) {
        error!(
            "Could not show the auto-record prompt for the {} call: {}",
            call.label(),
            e
        );
        take_if(id);
        hide_window(app);
        return;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("call-prompt-timeout".into())
        .spawn(move || {
            std::thread::sleep(PROMPT_TIMEOUT);
            if let Some(pending) = take_if(id) {
                hide_window(&app);
                info!(
                    "Auto-record prompt for the {} call timed out; not recording",
                    pending.call.label()
                );
            }
        });
    if let Err(e) = spawned {
        warn!("Could not start the auto-record prompt timer: {}", e);
    }
}

/// The call ended before it was answered: take the prompt away.
pub(super) fn withdraw(app: &AppHandle) {
    let withdrawn = pending_slot().take();
    if let Some(pending) = withdrawn {
        hide_window(app);
        info!(
            "{} call ended before the prompt was answered",
            pending.call.label()
        );
    }
}

/// Close requests for the prompt window count as Dismiss. Returns `true`
/// when `label` is the prompt window (and the request has been handled).
pub fn handle_close_requested(app: &AppHandle, label: &str) -> bool {
    if label != PROMPT_WINDOW_LABEL {
        return false;
    }
    let dismissed = pending_slot().take();
    hide_window(app);
    if let Some(pending) = dismissed {
        info!(
            "Auto-record prompt for the {} call closed; not recording",
            pending.call.label()
        );
    }
    true
}

/// The prompt the call prompt window should show, or `null` when nothing is
/// waiting for an answer.
#[tauri::command]
#[specta::specta]
pub async fn get_call_prompt() -> Result<Option<CallPrompt>, String> {
    Ok(pending_slot().as_ref().map(|p| {
        let left = PROMPT_TIMEOUT.saturating_sub(p.shown_at.elapsed());
        CallPrompt {
            id: p.id,
            app: p.call.label().to_string(),
            remaining_secs: u32::try_from(left.as_secs()).unwrap_or(0),
        }
    }))
}

/// Answer the call prompt `id`: `record` starts a meeting recording for the
/// call, otherwise the call is left unrecorded. An answer to a prompt that
/// is no longer pending does nothing.
#[tauri::command]
#[specta::specta]
pub async fn answer_call_prompt(app: AppHandle, id: u32, record: bool) -> Result<(), String> {
    let Some(pending) = take_if(id) else {
        // Stale: hide the window unless a newer prompt is showing in it.
        if pending_slot().is_none() {
            hide_window(&app);
        }
        return Ok(());
    };
    hide_window(&app);
    if record {
        // Starting a meeting opens the microphone; keep the IPC thread free.
        std::thread::spawn(move || start_for_call(&app, &pending.state, pending.call));
    } else {
        info!("Auto-record of {} call dismissed", pending.call.label());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_window_gets_only_core_permissions() {
        const CAPABILITY: &str = include_str!("../../../capabilities/floating-windows.json");
        let cap: serde_json::Value = serde_json::from_str(CAPABILITY).unwrap();
        let windows = cap["windows"].as_array().unwrap();
        assert!(windows.iter().any(|w| w == PROMPT_WINDOW_LABEL));
        assert_eq!(cap["permissions"], serde_json::json!(["core:default"]));
    }

    #[test]
    fn only_the_pending_prompt_can_be_answered() {
        *pending_slot() = Some(Pending {
            id: 7,
            call: CallApp::Zoom,
            state: Arc::default(),
            shown_at: Instant::now(),
        });
        assert!(take_if(6).is_none(), "a stale answer must not act");
        assert!(take_if(7).is_some());
        assert!(take_if(7).is_none(), "a prompt is answered once");
    }
}
