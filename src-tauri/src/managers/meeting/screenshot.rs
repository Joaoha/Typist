//! Screenshots during a live meeting: capture a dragged region, the screen
//! or the active window with `xcap`, save it (and a small thumbnail) in the
//! meeting's directory, record it as a [`MeetingAsset`] at its time offset,
//! and announce it to the UI.
//!
//! A region is picked in the snip overlay ([`super::snip`]); afterwards the
//! annotation editor ([`super::editor`]) opens on the new screenshot unless
//! the user turned that off.

use super::assets::{self, AssetRow, NewAsset};
use super::types::{MeetingAsset, MeetingScreenshotTarget};
use super::{editor, snip, MeetingManager};
use crate::managers::history::HistoryManager;
use crate::settings::get_settings;
use log::{info, warn};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use xcap::image::{imageops, ImageFormat, RgbaImage};
use xcap::{Monitor, Window};

/// Event carrying each new [`MeetingAsset`] captured during a meeting.
pub const ASSET_EVENT: &str = "meeting-asset-added";

/// Event carrying a [`MeetingAsset`] whose title, caption or annotations
/// were changed in the screenshot editor.
pub const ASSET_UPDATED_EVENT: &str = "meeting-asset-updated";

/// Event carrying the id of a deleted asset (and its meeting's id).
pub const ASSET_REMOVED_EVENT: &str = "meeting-asset-removed";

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

/// Path of the file an asset row shows (the annotated image when it has
/// one, else the original), or of its thumbnail.
pub fn row_file_path(app: &AppHandle, row: &AssetRow, thumbnail: bool) -> Result<PathBuf, String> {
    let root = meetings_root(app)?;
    let name = if thumbnail {
        assets::thumbnail_name(&row.file_name)
    } else {
        row.display_file_name().to_string()
    };
    assets::asset_path(&root, row.meeting_id, &name)
        .ok_or_else(|| "The asset has an invalid file name".to_string())
}

/// Path of an asset row's original file, as it was captured.
pub fn row_original_path(app: &AppHandle, row: &AssetRow) -> Result<PathBuf, String> {
    let root = meetings_root(app)?;
    assets::asset_path(&root, row.meeting_id, &row.file_name)
        .ok_or_else(|| "The asset has an invalid file name".to_string())
}

/// Remove all of an asset's files (original, annotated image, thumbnail),
/// ignoring files that are already gone.
pub fn remove_asset_files(app: &AppHandle, row: &AssetRow) {
    let Ok(root) = meetings_root(app) else {
        return;
    };
    for (path, e) in assets::remove_row_files(&root, row) {
        warn!("Failed to remove meeting asset file {:?}: {}", path, e);
    }
}

/// Tell every window that an asset was deleted.
pub fn emit_asset_removed(app: &AppHandle, row: &AssetRow) {
    let payload = serde_json::json!({ "id": row.id, "meeting_id": row.meeting_id });
    if let Err(e) = app.emit(ASSET_REMOVED_EVENT, payload) {
        warn!("Failed to emit {}: {}", ASSET_REMOVED_EVENT, e);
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

/// The primary monitor, or failing that the first one listed.
pub(super) fn primary_monitor(monitors: Vec<Monitor>) -> Result<Monitor, String> {
    let primary = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .cloned();
    primary
        .or_else(|| monitors.into_iter().next())
        .ok_or_else(|| "No screen was found to capture".to_string())
}

/// Capture the requested target as an RGBA image. A region has no meaning
/// without the snip overlay, so here it is the whole screen (the fallback
/// where the overlay cannot be shown).
pub fn capture_image(target: MeetingScreenshotTarget) -> Result<RgbaImage, String> {
    let window = active_foreign_window();
    match target {
        MeetingScreenshotTarget::ActiveWindow => {
            let window = window.ok_or_else(|| "No other window is open to capture".to_string())?;
            window
                .capture_image()
                .map_err(|e| format!("Could not capture the window: {e}"))
        }
        MeetingScreenshotTarget::Screen | MeetingScreenshotTarget::Region => {
            let monitor = match window.as_ref().and_then(|w| w.current_monitor().ok()) {
                Some(monitor) => monitor,
                None => primary_monitor(
                    Monitor::all().map_err(|e| format!("Could not list screens: {e}"))?,
                )?,
            };
            monitor
                .capture_image()
                .map_err(|e| format!("Could not capture the screen: {e}"))
        }
    }
}

/// Write the thumbnail of `image` beside the asset file `file_name`.
pub(super) fn write_thumbnail(image: &RgbaImage, dir: &Path, file_name: &str) {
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
}

/// Write the image and its thumbnail into `dir`.
fn save_image(image: &RgbaImage, dir: &Path, file_name: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Could not create the meeting folder: {e}"))?;
    image
        .save_with_format(dir.join(file_name), ImageFormat::Png)
        .map_err(|e| format!("Could not save the screenshot: {e}"))?;
    write_thumbnail(image, dir, file_name);
    Ok(())
}

/// A captured image and the moment in the meeting it was captured at.
pub(super) struct Capture<'a> {
    pub meeting_id: i64,
    /// Time from the start of the meeting to the capture.
    pub offset_ms: u64,
    pub created: chrono::DateTime<chrono::Utc>,
    pub image: &'a RgbaImage,
    pub caption: Option<&'a str>,
}

/// Save a capture in its meeting's directory, add it to the timeline at the
/// moment it was taken, and announce it.
pub(super) fn store_capture(app: &AppHandle, capture: Capture<'_>) -> Result<MeetingAsset, String> {
    let Capture {
        meeting_id,
        offset_ms,
        created,
        image,
        caption,
    } = capture;
    let file_name = assets::screenshot_file_name(offset_ms, created.timestamp_millis());
    let root = meetings_root(app)?;
    let dir = assets::meeting_dir(&root, meeting_id);
    save_image(image, &dir, &file_name)?;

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
                    title: None,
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

/// Where the meeting being recorded is now: its id and the elapsed time.
pub(super) fn recording_position(app: &AppHandle) -> Result<(i64, u64), String> {
    let manager = app
        .try_state::<Arc<MeetingManager>>()
        .ok_or_else(|| "Meeting mode is not ready yet".to_string())?
        .inner()
        .clone();
    manager
        .recording_position()
        .ok_or_else(|| "Screenshots can only be taken while a meeting is recording".to_string())
}

/// Take a screenshot of the screen or the active window for the meeting
/// being recorded and add it to the timeline. Blocks while capturing and
/// encoding; call off the UI thread.
pub fn capture_for_live_meeting(
    app: &AppHandle,
    target: MeetingScreenshotTarget,
    caption: Option<&str>,
) -> Result<MeetingAsset, String> {
    let (meeting_id, offset_ms) = recording_position(app)?;
    let image = capture_image(target)?;
    store_capture(
        app,
        Capture {
            meeting_id,
            offset_ms,
            created: chrono::Utc::now(),
            image: &image,
            caption,
        },
    )
}

/// Take a screenshot the way the user asked for it: `target`, or the
/// `meeting_screenshot_target` setting when it is `None`.
///
/// A region opens the snip overlay and returns `None`; the screenshot then
/// arrives as an [`ASSET_EVENT`] once the user has picked the region. The
/// other targets (and a region where the overlay cannot be shown, such as
/// Wayland) capture straight away and return the new asset. Either way the
/// annotation editor opens afterwards when the user has it turned on.
/// Blocks while capturing; call off the UI thread.
pub fn take_screenshot(
    app: &AppHandle,
    target: Option<MeetingScreenshotTarget>,
    caption: Option<&str>,
) -> Result<Option<MeetingAsset>, String> {
    let settings = get_settings(app);
    let target = target.unwrap_or(settings.meeting_screenshot_target);
    if target == MeetingScreenshotTarget::Region && snip::overlay_supported() {
        snip::start(app, caption)?;
        return Ok(None);
    }
    let asset = capture_for_live_meeting(app, target, caption)?;
    editor::open_after_capture(app, &asset);
    Ok(Some(asset))
}

/// A close request (the window's close button, Alt+F4) for one of the
/// screenshot windows. Returns `false` for any other window.
pub fn handle_close_requested(app: &AppHandle, label: &str) -> bool {
    match label {
        snip::SNIP_WINDOW_LABEL => {
            snip::cancel(app, None);
            true
        }
        editor::EDITOR_WINDOW_LABEL => {
            editor::request_close(app);
            true
        }
        _ => false,
    }
}
