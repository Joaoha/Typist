//! Screenshots during a live meeting: capture the screen or the active
//! window with `xcap`, save it (and a small thumbnail) in the meeting's
//! directory, record it as a [`MeetingAsset`] at its time offset, and
//! announce it to the UI.

use super::assets::{self, AssetRow, NewAsset};
use super::types::{MeetingAsset, MeetingScreenshotTarget};
use super::MeetingManager;
use crate::managers::history::HistoryManager;
use log::{info, warn};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use xcap::image::{imageops, ImageFormat, RgbaImage};
use xcap::{Monitor, Window};

/// Event carrying each new [`MeetingAsset`] captured during a meeting.
pub const ASSET_EVENT: &str = "meeting-asset-added";

/// Longest side of a stored thumbnail, in pixels.
const THUMBNAIL_MAX_SIDE: u32 = 480;

/// `<app data>/meetings`, where each meeting keeps its files.
pub fn meetings_root(app: &AppHandle) -> Result<PathBuf, String> {
    crate::portable::app_data_dir(app)
        .map(|dir| dir.join("meetings"))
        .map_err(|e| format!("Could not find the app data directory: {e}"))
}

/// Resolve stored asset rows to [`MeetingAsset`]s with absolute paths.
pub fn resolve_assets(app: &AppHandle, rows: Vec<AssetRow>) -> Result<Vec<MeetingAsset>, String> {
    let root = meetings_root(app)?;
    Ok(rows.into_iter().map(|row| row.into_asset(&root)).collect())
}

/// Path of an asset row's file (or its thumbnail).
pub fn row_file_path(app: &AppHandle, row: &AssetRow, thumbnail: bool) -> Result<PathBuf, String> {
    let root = meetings_root(app)?;
    let name = if thumbnail {
        assets::thumbnail_name(&row.file_name)
    } else {
        row.file_name.clone()
    };
    assets::asset_path(&root, row.meeting_id, &name)
        .ok_or_else(|| "The asset has an invalid file name".to_string())
}

/// Remove an asset's file and thumbnail, ignoring files that are already gone.
pub fn remove_asset_files(app: &AppHandle, row: &AssetRow) {
    for thumbnail in [false, true] {
        if let Ok(path) = row_file_path(app, row, thumbnail) {
            if let Err(e) = std::fs::remove_file(&path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    warn!("Failed to remove meeting asset file {:?}: {}", path, e);
                }
            }
        }
    }
}

/// Remove a meeting's whole directory (after the meeting was deleted).
pub fn remove_meeting_dir(app: &AppHandle, meeting_id: i64) {
    let Ok(root) = meetings_root(app) else {
        return;
    };
    let dir = assets::meeting_dir(&root, meeting_id);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => warn!("Failed to remove meeting directory {:?}: {}", dir, e),
    }
}

/// True for windows that belong to this app (never worth a screenshot).
fn is_own_window(window: &Window) -> bool {
    window.pid().is_ok_and(|pid| pid == std::process::id())
}

/// The window the user is working in: the focused window of another app, or
/// failing that the top-most visible one.
fn active_foreign_window() -> Option<Window> {
    let windows: Vec<Window> = Window::all()
        .map_err(|e| warn!("Could not list windows: {}", e))
        .ok()?
        .into_iter()
        .filter(|w| !is_own_window(w))
        .filter(|w| !w.is_minimized().unwrap_or(false))
        .filter(|w| w.width().unwrap_or(0) > 0 && w.height().unwrap_or(0) > 0)
        .collect();
    if let Some(focused) = windows.iter().find(|w| w.is_focused().unwrap_or(false)) {
        return Some(focused.clone());
    }
    windows
        .into_iter()
        .max_by_key(|w| w.z().unwrap_or(i32::MIN))
}

fn primary_monitor() -> Result<Monitor, String> {
    let monitors = Monitor::all().map_err(|e| format!("Could not list screens: {e}"))?;
    let primary = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .cloned();
    primary
        .or_else(|| monitors.into_iter().next())
        .ok_or_else(|| "No screen was found to capture".to_string())
}

/// Capture the requested target as an RGBA image.
pub fn capture_image(target: MeetingScreenshotTarget) -> Result<RgbaImage, String> {
    let window = active_foreign_window();
    match target {
        MeetingScreenshotTarget::ActiveWindow => {
            let window = window.ok_or_else(|| "No other window is open to capture".to_string())?;
            window
                .capture_image()
                .map_err(|e| format!("Could not capture the window: {e}"))
        }
        MeetingScreenshotTarget::Screen => {
            let monitor = match window.as_ref().and_then(|w| w.current_monitor().ok()) {
                Some(monitor) => monitor,
                None => primary_monitor()?,
            };
            monitor
                .capture_image()
                .map_err(|e| format!("Could not capture the screen: {e}"))
        }
    }
}

/// Write the image and its thumbnail into `dir`.
fn save_image(image: &RgbaImage, dir: &Path, file_name: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Could not create the meeting folder: {e}"))?;
    image
        .save_with_format(dir.join(file_name), ImageFormat::Png)
        .map_err(|e| format!("Could not save the screenshot: {e}"))?;

    let (w, h) = image.dimensions();
    let scale = f64::from(THUMBNAIL_MAX_SIDE) / f64::from(w.max(h).max(1));
    let thumb = if scale < 1.0 {
        let tw = ((f64::from(w) * scale).round() as u32).max(1);
        let th = ((f64::from(h) * scale).round() as u32).max(1);
        imageops::thumbnail(image, tw, th)
    } else {
        image.clone()
    };
    if let Err(e) = thumb.save_with_format(
        dir.join(assets::thumbnail_name(file_name)),
        ImageFormat::Png,
    ) {
        // The full image is what matters; the UI falls back to it.
        warn!("Could not save the screenshot thumbnail: {}", e);
    }
    Ok(())
}

/// Take a screenshot for the meeting being recorded and add it to the
/// timeline. Blocks while capturing and encoding; call off the UI thread.
pub fn capture_for_live_meeting(
    app: &AppHandle,
    target: MeetingScreenshotTarget,
    caption: Option<&str>,
) -> Result<MeetingAsset, String> {
    let manager = app
        .try_state::<Arc<MeetingManager>>()
        .ok_or_else(|| "Meeting mode is not ready yet".to_string())?
        .inner()
        .clone();
    let (meeting_id, offset_ms) = manager
        .recording_position()
        .ok_or_else(|| "Screenshots can only be taken while a meeting is recording".to_string())?;

    let image = capture_image(target)?;
    let created = chrono::Utc::now();
    let file_name = assets::screenshot_file_name(offset_ms, created.timestamp_millis());
    let root = meetings_root(app)?;
    let dir = assets::meeting_dir(&root, meeting_id);
    save_image(&image, &dir, &file_name)?;

    let row = app
        .state::<Arc<HistoryManager>>()
        .open_connection()
        .and_then(|conn| {
            assets::insert_asset(
                &conn,
                NewAsset {
                    meeting_id,
                    kind: assets::KIND_SCREENSHOT,
                    file_name: &file_name,
                    mime: assets::MIME_PNG,
                    caption,
                    offset_ms,
                    created_at: created.timestamp(),
                },
            )
        });
    let row = match row {
        Ok(row) => row,
        Err(e) => {
            let _ = std::fs::remove_file(dir.join(&file_name));
            let _ = std::fs::remove_file(dir.join(assets::thumbnail_name(&file_name)));
            return Err(format!("Could not save the screenshot record: {e}"));
        }
    };
    let asset = row.into_asset(&root);
    info!(
        "Meeting {} screenshot saved at {:.1}s ({}x{})",
        meeting_id,
        asset.offset_seconds,
        image.width(),
        image.height()
    );
    if let Err(e) = app.emit(ASSET_EVENT, &asset) {
        warn!("Failed to emit {}: {}", ASSET_EVENT, e);
    }
    Ok(asset)
}
