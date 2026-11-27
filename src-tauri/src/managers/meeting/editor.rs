//! The screenshot editor: a compact always-on-top window where a screenshot
//! gets its title and its annotations, straight after the capture or later
//! from the meeting's timeline.
//!
//! Nothing is destroyed by annotating. The captured file is never rewritten;
//! the drawing is stored as JSON (coordinates in image pixels) in the asset's
//! row, and the editor's flattened rendering is written beside the original
//! as a second PNG, which is what the timeline, the export and the Agent
//! System send use. Opening the editor again loads the original and the JSON,
//! so every annotation stays editable.
//!
//! A screenshot is already saved when the editor opens, so closing the
//! window (or pressing Escape) can only keep it; dropping it is the explicit
//! Discard action.

use super::assets::{self, AssetEdit, AssetRow};
use super::screenshot;
use super::types::{MeetingAsset, ScreenshotEditorData};
use crate::managers::history::HistoryManager;
use crate::settings::get_settings;
use log::warn;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use xcap::image::{ImageFormat, RgbaImage};

pub const EDITOR_WINDOW_LABEL: &str = "screenshot_editor";

/// Sent to the editor window (with the asset id) when it should open one.
pub const EDITOR_OPEN_EVENT: &str = "screenshot-editor-open";

/// Sent to the editor window when its close button was pressed, so it can
/// save before it hides.
pub const EDITOR_CLOSE_EVENT: &str = "screenshot-editor-close-requested";

/// Largest annotation document kept, in bytes of JSON.
pub const MAX_ANNOTATION_BYTES: usize = 1_000_000;

/// Most shapes one screenshot can carry.
pub const MAX_ANNOTATION_SHAPES: usize = 2_000;

/// Largest flattened image accepted from the editor, in bytes.
pub const MAX_RENDERED_BYTES: usize = 48 * 1024 * 1024;

/// The screenshot the editor window is showing (or about to show).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EditorTarget {
    asset_id: i64,
    /// True when it opened straight after the capture.
    fresh: bool,
}

static TARGET: Mutex<Option<EditorTarget>> = Mutex::new(None);

/// Set when the window was asked to close and has not answered yet. A
/// second request then closes it without waiting, so a window whose page
/// is stuck can still be closed.
static CLOSE_PENDING: AtomicBool = AtomicBool::new(false);

fn target_slot() -> MutexGuard<'static, Option<EditorTarget>> {
    TARGET
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ----------------------------------------------------------------------------
// Validation (pure, unit tested)
// ----------------------------------------------------------------------------

/// Width and height of a PNG, read from its header. `None` when the bytes
/// do not start like a PNG.
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() < 24 || bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

/// Check an annotation document from the editor: a JSON object with a
/// `shapes` array, within the size limits. Returns the JSON to store, or
/// `None` when there is nothing drawn.
pub fn validate_annotations(json: Option<&str>) -> Result<Option<String>, String> {
    let Some(json) = json.map(str::trim).filter(|j| !j.is_empty()) else {
        return Ok(None);
    };
    if json.len() > MAX_ANNOTATION_BYTES {
        return Err("The annotations are too large to save".to_string());
    }
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "The annotations are not valid".to_string())?;
    let shapes = value
        .as_object()
        .and_then(|doc| doc.get("shapes"))
        .and_then(|shapes| shapes.as_array())
        .ok_or_else(|| "The annotations are not valid".to_string())?;
    if shapes.len() > MAX_ANNOTATION_SHAPES {
        return Err("There are too many annotations to save".to_string());
    }
    if shapes.iter().any(|shape| !shape.is_object()) {
        return Err("The annotations are not valid".to_string());
    }
    if shapes.is_empty() {
        return Ok(None);
    }
    Ok(Some(json.to_string()))
}

/// Decode the editor's flattened image, checking that it is a PNG of
/// exactly the original's size and within the byte limit.
pub fn decode_rendered(bytes: &[u8], original: (u32, u32)) -> Result<RgbaImage, String> {
    if bytes.is_empty() {
        return Err("The annotated image is empty".to_string());
    }
    if bytes.len() > MAX_RENDERED_BYTES {
        return Err("The annotated image is too large".to_string());
    }
    // The header is checked first, so a wrong-sized image is refused before
    // any of it is decoded.
    if png_dimensions(bytes) != Some(original) {
        return Err("The annotated image does not match the screenshot's size".to_string());
    }
    let image = xcap::image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .map_err(|_| "The annotated image is not a valid PNG".to_string())?
        .to_rgba8();
    if image.dimensions() != original {
        return Err("The annotated image does not match the screenshot's size".to_string());
    }
    Ok(image)
}

// ----------------------------------------------------------------------------
// The editor window
// ----------------------------------------------------------------------------

fn build_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    let url = WebviewUrl::App("src/screenshot-editor/index.html".into());
    let mut builder = WebviewWindowBuilder::new(app, EDITOR_WINDOW_LABEL, url)
        .title("Typist Screenshot")
        .inner_size(900.0, 680.0)
        .min_inner_size(560.0, 420.0)
        .always_on_top(true)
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

/// Open the editor on a screenshot (creating the window on first use). If
/// it is already open on another one, the page saves that one first.
pub fn open(app: &AppHandle, asset_id: i64, fresh: bool) -> Result<(), String> {
    *target_slot() = Some(EditorTarget { asset_id, fresh });
    CLOSE_PENDING.store(false, Ordering::SeqCst);
    let window = match app.get_webview_window(EDITOR_WINDOW_LABEL) {
        Some(window) => window,
        None => build_window(app)?,
    };
    let _ = window.unminimize();
    window.show().map_err(|e| e.to_string())?;
    let _ = window.set_focus();
    // A window that already exists hears this; a new one asks for its
    // screenshot itself when its page has loaded.
    let _ = app.emit_to(EDITOR_WINDOW_LABEL, EDITOR_OPEN_EVENT, asset_id);
    Ok(())
}

/// After a capture: open the editor on it, when the user has that on. A
/// failure here only costs the editor; the screenshot is already saved.
pub fn open_after_capture(app: &AppHandle, asset: &MeetingAsset) {
    if !get_settings(app).meeting_screenshot_editor {
        return;
    }
    if let Err(e) = open(app, asset.id, true) {
        warn!("Could not open the screenshot editor: {e}");
    }
}

/// Hide the editor window and forget what it was showing.
pub fn close(app: &AppHandle) {
    *target_slot() = None;
    CLOSE_PENDING.store(false, Ordering::SeqCst);
    if let Some(window) = app.get_webview_window(EDITOR_WINDOW_LABEL) {
        let _ = window.hide();
    }
}

/// Close the editor if it is showing `asset_id` (which was just deleted).
pub fn close_if_showing(app: &AppHandle, asset_id: i64) {
    let showing = target_slot().is_some_and(|target| target.asset_id == asset_id);
    if showing {
        close(app);
    }
}

/// The window's close button: ask the page to save and close. If it was
/// already asked and has not answered, close without waiting.
pub fn request_close(app: &AppHandle) {
    let already_asked = CLOSE_PENDING.swap(true, Ordering::SeqCst);
    if already_asked || target_slot().is_none() {
        close(app);
        return;
    }
    if let Err(e) = app.emit_to(EDITOR_WINDOW_LABEL, EDITOR_CLOSE_EVENT, ()) {
        warn!("Could not ask the screenshot editor to close: {e}");
        close(app);
    }
}

// ----------------------------------------------------------------------------
// Loading and saving
// ----------------------------------------------------------------------------

fn screenshot_row(conn: &rusqlite::Connection, asset_id: i64) -> Result<AssetRow, String> {
    let row = assets::get_asset(conn, asset_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Meeting asset {asset_id} not found"))?;
    if row.kind != assets::KIND_SCREENSHOT {
        return Err("Only screenshots can be annotated".to_string());
    }
    Ok(row)
}

/// What the editor window should show: the screenshot it was opened on, as
/// captured, with its stored annotations. `None` when it has no screenshot
/// to show (or that one was deleted meanwhile). Blocking.
pub fn current(
    app: &AppHandle,
    history: &HistoryManager,
) -> Result<Option<ScreenshotEditorData>, String> {
    use base64::Engine;

    let Some(target) = *target_slot() else {
        return Ok(None);
    };
    let conn = history.open_connection().map_err(|e| e.to_string())?;
    let Some(row) = assets::get_asset(&conn, target.asset_id).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    if row.kind != assets::KIND_SCREENSHOT {
        return Err("Only screenshots can be annotated".to_string());
    }
    let annotations = assets::get_annotations(&conn, row.id).map_err(|e| e.to_string())?;
    let original = std::fs::read(screenshot::row_original_path(app, &row)?)
        .map_err(|e| format!("Could not read the screenshot: {e}"))?;
    let (width, height) = png_dimensions(&original)
        .ok_or_else(|| "The screenshot file could not be read as an image".to_string())?;
    let asset = row.into_asset(&screenshot::meetings_root(app)?);
    Ok(Some(ScreenshotEditorData {
        asset,
        original_base64: base64::engine::general_purpose::STANDARD.encode(original),
        width,
        height,
        annotations,
        fresh: target.fresh,
    }))
}

/// What the editor sends when it saves.
pub struct EditorSave {
    pub asset_id: i64,
    pub title: Option<String>,
    /// The annotation document as JSON; `None` or no shapes clears them.
    pub annotations: Option<String>,
    /// The flattened image (PNG bytes), required with annotations.
    pub rendered: Option<Vec<u8>>,
}

/// Store an editor save: the title, the annotations and their flattened
/// image. The caption is kept as it is, and the original file is never
/// touched. Blocking.
pub fn save(
    app: &AppHandle,
    history: &HistoryManager,
    edit: EditorSave,
) -> Result<MeetingAsset, String> {
    let conn = history.open_connection().map_err(|e| e.to_string())?;
    let row = screenshot_row(&conn, edit.asset_id)?;
    let annotations = validate_annotations(edit.annotations.as_deref())?;
    let root = screenshot::meetings_root(app)?;
    let dir = assets::meeting_dir(&root, row.meeting_id);

    // Validate and write the new flattened image before the row changes.
    let rendered: Option<(String, RgbaImage)> = match (&annotations, &edit.rendered) {
        (Some(_), Some(bytes)) => {
            let original = std::fs::read(screenshot::row_original_path(app, &row)?)
                .map_err(|e| format!("Could not read the screenshot: {e}"))?;
            let size = png_dimensions(&original)
                .ok_or_else(|| "The screenshot file could not be read as an image".to_string())?;
            let image = decode_rendered(bytes, size)?;
            let stamp = chrono::Utc::now().timestamp_millis();
            let name = assets::annotated_name(&row.file_name, stamp);
            // Re-encoded from the decoded pixels, so only image data that
            // was checked ends up on disk.
            image
                .save_with_format(dir.join(&name), ImageFormat::Png)
                .map_err(|e| format!("Could not save the annotated image: {e}"))?;
            Some((name, image))
        }
        (Some(_), None) => {
            return Err("Annotations and the annotated image must be saved together".to_string());
        }
        // Nothing drawn: any image sent along is not needed.
        (None, _) => None,
    };

    let updated = assets::apply_edit(
        &conn,
        row.id,
        AssetEdit {
            title: edit.title.as_deref(),
            caption: row.caption.as_deref(),
            annotations: annotations.as_deref(),
            rendered_file_name: rendered.as_ref().map(|(name, _)| name.as_str()),
        },
    );
    let updated = match updated {
        Ok(updated) => updated,
        Err(e) => {
            if let Some((name, _)) = &rendered {
                let _ = std::fs::remove_file(dir.join(name));
            }
            return Err(format!("Could not save the screenshot: {e}"));
        }
    };

    // The previous flattened image is no longer referenced.
    if let Some(old) = row.rendered_file_name.as_deref() {
        if updated.rendered_file_name.as_deref() != Some(old) {
            if let Some(path) = assets::asset_path(&root, row.meeting_id, old) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    // The thumbnail follows what the timeline shows.
    match &rendered {
        Some((_, image)) => screenshot::write_thumbnail(image, &dir, &row.file_name),
        None if row.rendered_file_name.is_some() => {
            let original =
                xcap::image::open(dir.join(&row.file_name)).map(|image| image.to_rgba8());
            match original {
                Ok(image) => screenshot::write_thumbnail(&image, &dir, &row.file_name),
                Err(e) => warn!("Could not refresh the screenshot thumbnail: {}", e),
            }
        }
        None => {}
    }

    let asset = updated.into_asset(&root);
    if let Err(e) = app.emit(screenshot::ASSET_UPDATED_EVENT, &asset) {
        warn!("Failed to emit {}: {}", screenshot::ASSET_UPDATED_EVENT, e);
    }
    Ok(asset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use xcap::image::Rgba;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = RgbaImage::from_pixel(width, height, Rgba([200, 10, 60, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut bytes, ImageFormat::Png)
            .expect("encode png");
        bytes.into_inner()
    }

    #[test]
    fn png_size_is_read_from_the_header() {
        assert_eq!(png_dimensions(&png(7, 3)), Some((7, 3)));
        assert_eq!(png_dimensions(&png(2560, 1)), Some((2560, 1)));
        assert_eq!(png_dimensions(b""), None);
        assert_eq!(png_dimensions(b"not a png, but long enough to check"), None);
        let mut jpeg_like = png(4, 4);
        jpeg_like[1] = b'J';
        assert_eq!(png_dimensions(&jpeg_like), None);
        assert_eq!(png_dimensions(&png(4, 4)[..20]), None);
    }

    #[test]
    fn annotations_are_validated() {
        assert_eq!(validate_annotations(None), Ok(None));
        assert_eq!(validate_annotations(Some("  ")), Ok(None));
        // Nothing drawn is stored as no annotations at all.
        assert_eq!(
            validate_annotations(Some(r#"{"version":1,"shapes":[]}"#)),
            Ok(None)
        );
        let doc = r#"{"version":1,"shapes":[{"type":"arrow","x1":1,"y1":2,"x2":30,"y2":40}]}"#;
        assert_eq!(
            validate_annotations(Some(&format!("  {doc}\n"))),
            Ok(Some(doc.to_string()))
        );

        for bad in [
            "not json",
            "[]",
            r#"{"version":1}"#,
            r#"{"shapes":{}}"#,
            r#"{"shapes":[1,2]}"#,
            r#"{"shapes":["rect"]}"#,
        ] {
            assert!(validate_annotations(Some(bad)).is_err(), "{bad}");
        }

        let many = format!(
            r#"{{"shapes":[{}]}}"#,
            vec!["{}"; MAX_ANNOTATION_SHAPES + 1].join(",")
        );
        assert_eq!(
            validate_annotations(Some(&many)),
            Err("There are too many annotations to save".to_string())
        );
        let huge = format!(
            r#"{{"shapes":[{{"text":"{}"}}]}}"#,
            "a".repeat(MAX_ANNOTATION_BYTES)
        );
        assert_eq!(
            validate_annotations(Some(&huge)),
            Err("The annotations are too large to save".to_string())
        );
    }

    #[test]
    fn the_flattened_image_must_match_the_original() {
        let image = decode_rendered(&png(6, 4), (6, 4)).expect("a matching png decodes");
        assert_eq!(image.dimensions(), (6, 4));
        assert_eq!(image.get_pixel(5, 3), &Rgba([200, 10, 60, 255]));

        assert_eq!(
            decode_rendered(&png(6, 5), (6, 4)),
            Err("The annotated image does not match the screenshot's size".to_string())
        );
        assert_eq!(
            decode_rendered(b"", (6, 4)),
            Err("The annotated image is empty".to_string())
        );
        assert!(decode_rendered(b"<html>not an image</html>", (6, 4)).is_err());
        // A PNG header with the right size but no image data behind it.
        let truncated = &png(6, 4)[..30];
        assert_eq!(
            decode_rendered(truncated, (6, 4)),
            Err("The annotated image is not a valid PNG".to_string())
        );
    }

    #[test]
    fn the_screenshot_windows_get_only_core_permissions() {
        const CAPABILITY: &str = include_str!("../../../capabilities/floating-windows.json");
        let cap: serde_json::Value = serde_json::from_str(CAPABILITY).unwrap();
        let windows = cap["windows"].as_array().unwrap();
        for label in [
            EDITOR_WINDOW_LABEL,
            crate::managers::meeting::snip::SNIP_WINDOW_LABEL,
        ] {
            assert!(windows.iter().any(|w| w == label), "{label} missing");
        }
        assert_eq!(cap["permissions"], serde_json::json!(["core:default"]));
    }

    #[test]
    fn a_second_close_request_does_not_wait() {
        CLOSE_PENDING.store(false, Ordering::SeqCst);
        assert!(!CLOSE_PENDING.swap(true, Ordering::SeqCst));
        assert!(CLOSE_PENDING.swap(true, Ordering::SeqCst));
        CLOSE_PENDING.store(false, Ordering::SeqCst);
    }
}
