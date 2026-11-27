//! Region screenshots, like the Windows Snipping Tool.
//!
//! Taking one freezes the monitor under the cursor (a full-resolution
//! capture made *before* any window of ours appears, so the overlay can
//! never be in the picture), then shows a borderless, always-on-top window
//! over that monitor with the frozen frame dimmed. The user drags a
//! rectangle; the overlay reports it in the CSS pixels of the frame as it
//! was displayed, and [`crop_rect`] scales that to image pixels, so the
//! crop comes from the full-resolution frame whatever the display scale is.
//!
//! The moment of the capture (not of the selection) is the screenshot's
//! place in the meeting's timeline. The meeting keeps recording throughout.

use super::editor;
use super::screenshot::{self, Capture};
use super::types::{MeetingAsset, SnipFrame, SnipSelection};
use log::{info, warn};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use xcap::image::codecs::png::{CompressionType, FilterType, PngEncoder};
use xcap::image::{imageops, ExtendedColorType, ImageEncoder, RgbaImage};
use xcap::Monitor;

pub const SNIP_WINDOW_LABEL: &str = "snip_overlay";

/// Sent to the overlay window (with the session id) when a snip starts.
pub const SNIP_OPEN_EVENT: &str = "snip-open";

/// How long the overlay has to ask for the frame before the snip is saved
/// as a whole-screen capture instead (the webview did not come up).
const OVERLAY_TIMEOUT: Duration = Duration::from_secs(8);

/// Time for the compositor to drop our windows from the screen after they
/// were excluded from capture.
const EXCLUDE_SETTLE: Duration = Duration::from_millis(120);

/// Smallest side of a region, in image pixels. Anything smaller is a slip
/// of the hand, not a selection.
pub const MIN_REGION_PX: u32 = 4;

// ----------------------------------------------------------------------------
// Geometry (pure, unit tested)
// ----------------------------------------------------------------------------

/// A monitor's place on the desktop. Origins can be negative (a monitor to
/// the left of, or above, the primary one).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

impl MonitorGeometry {
    fn contains(&self, x: f64, y: f64) -> bool {
        let (left, top) = (f64::from(self.x), f64::from(self.y));
        x >= left
            && x < left + f64::from(self.width)
            && y >= top
            && y < top + f64::from(self.height)
    }
}

/// Index of the monitor that contains the point (same units as the
/// geometries), if any does.
pub fn monitor_at(monitors: &[MonitorGeometry], x: f64, y: f64) -> Option<usize> {
    monitors.iter().position(|m| m.contains(x, y))
}

/// Index of the capture monitor that is the window system's monitor
/// `target`. The window system reports origins in physical pixels. The
/// capture library does too on Windows and X11 (`origins_in_points` false);
/// on macOS it reports points, which are physical pixels divided by the
/// monitor's own scale (`origins_in_points` true).
pub fn match_capture_monitor(
    target: &MonitorGeometry,
    candidates: &[MonitorGeometry],
    origins_in_points: bool,
) -> Option<usize> {
    candidates.iter().position(|c| {
        if origins_in_points {
            let scale = if c.scale > 0.0 { c.scale } else { 1.0 };
            let to_physical = |points: i32| (f64::from(points) * scale).round() as i64;
            to_physical(c.x) == i64::from(target.x) && to_physical(c.y) == i64::from(target.y)
        } else {
            c.x == target.x && c.y == target.y
        }
    })
}

/// A region of an image, in image pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Scale a selection made on the displayed frame to the pixels of the
/// `image_width` x `image_height` frame, clamped to the frame. The display
/// scale is never needed: the frame was shown `view_width` CSS pixels wide,
/// and that ratio is all that matters.
pub fn crop_rect(
    image_width: u32,
    image_height: u32,
    selection: &SnipSelection,
) -> Result<CropRect, String> {
    let SnipSelection {
        x,
        y,
        width,
        height,
        view_width,
        view_height,
    } = *selection;
    let all_finite = [x, y, width, height, view_width, view_height]
        .iter()
        .all(|v| v.is_finite());
    if !all_finite || view_width <= 0.0 || view_height <= 0.0 || width <= 0.0 || height <= 0.0 {
        return Err("The selection is not valid".to_string());
    }
    if image_width == 0 || image_height == 0 {
        return Err("There is no screen image to select from".to_string());
    }
    let scale_x = f64::from(image_width) / view_width;
    let scale_y = f64::from(image_height) / view_height;
    // Round each edge (not the size), so two regions that share an edge on
    // screen share it in the image too.
    let edge = |value: f64, scale: f64, limit: u32| -> u32 {
        (value * scale).round().clamp(0.0, f64::from(limit)) as u32
    };
    let left = edge(x, scale_x, image_width);
    let right = edge(x + width, scale_x, image_width);
    let top = edge(y, scale_y, image_height);
    let bottom = edge(y + height, scale_y, image_height);
    let (crop_width, crop_height) = (right.saturating_sub(left), bottom.saturating_sub(top));
    if crop_width < MIN_REGION_PX || crop_height < MIN_REGION_PX {
        return Err("The selection is too small".to_string());
    }
    Ok(CropRect {
        x: left,
        y: top,
        width: crop_width,
        height: crop_height,
    })
}

// ----------------------------------------------------------------------------
// The snip in progress
// ----------------------------------------------------------------------------

struct SnipSession {
    id: u32,
    meeting_id: i64,
    /// Time from the start of the meeting to the capture of the frame.
    offset_ms: u64,
    created: chrono::DateTime<chrono::Utc>,
    frame: Arc<RgbaImage>,
    caption: Option<String>,
    /// Whether the overlay has asked for the frame (so it is on screen).
    claimed: bool,
}

static SESSION: Mutex<Option<SnipSession>> = Mutex::new(None);
static NEXT_SESSION_ID: AtomicU32 = AtomicU32::new(1);

fn session_slot() -> MutexGuard<'static, Option<SnipSession>> {
    SESSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether the snip overlay can work here. A Wayland compositor does not
/// let a window place itself over a monitor, so there a region falls back
/// to the whole screen.
pub fn overlay_supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        !crate::utils::is_wayland()
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

fn window_geometry(monitor: &tauri::Monitor) -> MonitorGeometry {
    MonitorGeometry {
        x: monitor.position().x,
        y: monitor.position().y,
        width: monitor.size().width,
        height: monitor.size().height,
        scale: monitor.scale_factor(),
    }
}

fn capture_geometry(monitor: &Monitor) -> MonitorGeometry {
    MonitorGeometry {
        x: monitor.x().unwrap_or(0),
        y: monitor.y().unwrap_or(0),
        width: monitor.width().unwrap_or(0),
        height: monitor.height().unwrap_or(0),
        scale: monitor.scale_factor().map(f64::from).unwrap_or(1.0),
    }
}

/// The monitor the mouse pointer is on, as the window system sees it.
fn monitor_under_cursor(app: &AppHandle) -> Option<tauri::Monitor> {
    let cursor = app.cursor_position().ok();
    let monitors = app.available_monitors().unwrap_or_default();
    let geometries: Vec<MonitorGeometry> = monitors.iter().map(window_geometry).collect();
    cursor
        .and_then(|point| monitor_at(&geometries, point.x, point.y))
        .and_then(|index| monitors.into_iter().nth(index))
        .or_else(|| app.primary_monitor().ok().flatten())
}

/// Keep this app's visible windows out of screen captures until
/// [`include_own_windows`] is called. Returns the windows it changed.
fn exclude_own_windows(app: &AppHandle) -> Vec<tauri::WebviewWindow> {
    let mut excluded = Vec::new();
    for (_, window) in app.webview_windows() {
        if !window.is_visible().unwrap_or(false) {
            continue;
        }
        if window.set_content_protected(true).is_ok() {
            excluded.push(window);
        }
    }
    if !excluded.is_empty() {
        std::thread::sleep(EXCLUDE_SETTLE);
    }
    excluded
}

fn include_own_windows(windows: Vec<tauri::WebviewWindow>) {
    for window in windows {
        if let Err(e) = window.set_content_protected(false) {
            warn!("Could not make a window capturable again: {}", e);
        }
    }
}

/// Capture `target` (or the primary monitor) at full resolution, without
/// this app's own windows where the platform can leave them out.
fn capture_frozen_frame(
    app: &AppHandle,
    target: Option<&tauri::Monitor>,
) -> Result<RgbaImage, String> {
    let monitors = Monitor::all().map_err(|e| format!("Could not list screens: {e}"))?;
    let geometries: Vec<MonitorGeometry> = monitors.iter().map(capture_geometry).collect();
    let matched = target
        .and_then(|monitor| {
            match_capture_monitor(
                &window_geometry(monitor),
                &geometries,
                cfg!(target_os = "macos"),
            )
        })
        .and_then(|index| monitors.get(index).cloned());
    let monitor = match matched {
        Some(monitor) => monitor,
        None => screenshot::primary_monitor(monitors)?,
    };

    let excluded = exclude_own_windows(app);
    let frame = monitor
        .capture_image()
        .map_err(|e| format!("Could not capture the screen: {e}"));
    include_own_windows(excluded);
    frame
}

// ----------------------------------------------------------------------------
// The overlay window
// ----------------------------------------------------------------------------

fn build_overlay(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    let url = WebviewUrl::App("src/snip/index.html".into());
    // Transparent, so nothing flashes over the screen before the frozen
    // frame has loaded: the user keeps seeing the screen, then it dims.
    let mut builder = WebviewWindowBuilder::new(app, SNIP_WINDOW_LABEL, url)
        .title("Typist Screenshot")
        .inner_size(800.0, 600.0)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .on_navigation(|url| {
            crate::security::webview::is_allowed_navigation(url, cfg!(debug_assertions))
        });
    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }
    builder.build().map_err(|e| e.to_string())
}

/// Cover `monitor` with the overlay window.
fn place_on_monitor(window: &tauri::WebviewWindow, monitor: &tauri::Monitor) {
    let position = *monitor.position();
    let size = *monitor.size();
    // macOS converts a physical position with the scale of the monitor the
    // window is on *now*, which is wrong when it moves to another monitor,
    // so there the target monitor's own logical units are used.
    #[cfg(target_os = "macos")]
    let place = || {
        let scale = monitor.scale_factor();
        let _ = window.set_position(tauri::LogicalPosition::new(
            f64::from(position.x) / scale,
            f64::from(position.y) / scale,
        ));
        let _ = window.set_size(tauri::LogicalSize::new(
            f64::from(size.width) / scale,
            f64::from(size.height) / scale,
        ));
    };
    #[cfg(not(target_os = "macos"))]
    let place = || {
        let _ = window.set_position(position);
        let _ = window.set_size(size);
    };
    // Twice: moving to a monitor with another scale factor can resize the
    // window on the way, and the second pass corrects it.
    place();
    place();
}

fn show_overlay(
    app: &AppHandle,
    monitor: Option<&tauri::Monitor>,
    session_id: u32,
) -> Result<(), String> {
    let window = match app.get_webview_window(SNIP_WINDOW_LABEL) {
        Some(window) => window,
        None => build_overlay(app)?,
    };
    if let Some(monitor) = monitor {
        place_on_monitor(&window, monitor);
    }
    window.show().map_err(|e| e.to_string())?;
    let _ = window.set_focus();
    // A window that already exists hears this; a new one asks for the
    // frame itself when its page has loaded.
    let _ = app.emit_to(SNIP_WINDOW_LABEL, SNIP_OPEN_EVENT, session_id);
    Ok(())
}

fn hide_overlay(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(SNIP_WINDOW_LABEL) {
        let _ = window.hide();
    }
}

// ----------------------------------------------------------------------------
// Start, finish, cancel
// ----------------------------------------------------------------------------

/// Freeze the screen under the cursor and open the overlay on it. Blocks
/// while capturing; call off the UI thread.
pub fn start(app: &AppHandle, caption: Option<&str>) -> Result<(), String> {
    let (meeting_id, offset_ms) = screenshot::recording_position(app)?;
    if session_slot().is_some() {
        // A snip is already waiting for its region: bring it forward.
        if let Some(window) = app.get_webview_window(SNIP_WINDOW_LABEL) {
            let _ = window.show();
            let _ = window.set_focus();
        }
        return Ok(());
    }

    let created = chrono::Utc::now();
    let monitor = monitor_under_cursor(app);
    let frame = capture_frozen_frame(app, monitor.as_ref())?;
    let id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
    *session_slot() = Some(SnipSession {
        id,
        meeting_id,
        offset_ms,
        created,
        frame: Arc::new(frame),
        caption: caption.map(str::to_string),
        claimed: false,
    });

    if let Err(e) = show_overlay(app, monitor.as_ref(), id) {
        // Never lose the capture: keep the whole frame instead.
        warn!("Could not open the snip overlay ({e}); keeping the whole screen");
        return finish(app, id, None).map(|_| ());
    }

    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(OVERLAY_TIMEOUT);
        let unclaimed = session_slot()
            .as_ref()
            .is_some_and(|session| session.id == id && !session.claimed);
        if unclaimed {
            warn!("The snip overlay did not load; keeping the whole screen");
            if let Err(e) = finish(&handle, id, None) {
                warn!("Could not save the screenshot: {e}");
            }
        }
    });
    Ok(())
}

/// The frozen frame of the snip in progress, for the overlay to show.
/// `None` when no snip is waiting. Blocks while encoding.
pub fn frame() -> Result<Option<SnipFrame>, String> {
    let (id, frame) = {
        let mut slot = session_slot();
        let Some(session) = slot.as_mut() else {
            return Ok(None);
        };
        session.claimed = true;
        (session.id, session.frame.clone())
    };

    use base64::Engine;
    let (width, height) = frame.dimensions();
    // The frame is opaque: drop the alpha channel, and compress lightly so
    // the overlay appears quickly (this copy is only for display).
    let rgb: Vec<u8> = frame
        .as_raw()
        .chunks_exact(4)
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect();
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive)
        .write_image(&rgb, width, height, ExtendedColorType::Rgb8)
        .map_err(|e| format!("Could not prepare the screen image: {e}"))?;
    Ok(Some(SnipFrame {
        session_id: id,
        width,
        height,
        data_base64: base64::engine::general_purpose::STANDARD.encode(png),
    }))
}

/// Keep the selected region of the frozen frame (the whole frame when
/// `selection` is `None`) as a screenshot of the meeting, then open the
/// annotation editor on it when the user has that turned on. An invalid
/// selection is refused and the snip stays open. Blocks while encoding.
pub fn finish(
    app: &AppHandle,
    session_id: u32,
    selection: Option<SnipSelection>,
) -> Result<MeetingAsset, String> {
    let session = {
        let mut slot = session_slot();
        let Some(session) = slot.as_ref().filter(|session| session.id == session_id) else {
            return Err("This screenshot is no longer waiting for a selection".to_string());
        };
        if let Some(selection) = &selection {
            // Checked before the session is taken, so a refused selection
            // leaves the overlay usable.
            crop_rect(session.frame.width(), session.frame.height(), selection)?;
        }
        slot.take()
    };
    let Some(session) = session else {
        return Err("This screenshot is no longer waiting for a selection".to_string());
    };
    hide_overlay(app);

    let cropped;
    let image: &RgbaImage = match &selection {
        Some(selection) => {
            let rect = crop_rect(session.frame.width(), session.frame.height(), selection)?;
            cropped = imageops::crop_imm(&*session.frame, rect.x, rect.y, rect.width, rect.height)
                .to_image();
            &cropped
        }
        None => &session.frame,
    };
    let asset = screenshot::store_capture(
        app,
        Capture {
            meeting_id: session.meeting_id,
            offset_ms: session.offset_ms,
            created: session.created,
            image,
            caption: session.caption.as_deref(),
        },
    )?;
    info!(
        "Snip {} kept {}x{} of a {}x{} frame",
        session.id,
        image.width(),
        image.height(),
        session.frame.width(),
        session.frame.height()
    );
    editor::open_after_capture(app, &asset);
    Ok(asset)
}

/// Drop the snip in progress (`session_id`, or whichever one is waiting
/// when it is `None`) and hide the overlay. Nothing is saved.
pub fn cancel(app: &AppHandle, session_id: Option<u32>) {
    {
        let mut slot = session_slot();
        let matches = match (slot.as_ref(), session_id) {
            (Some(session), Some(id)) => session.id == id,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if matches {
            *slot = None;
        } else if slot.is_some() {
            // A newer snip owns the overlay: leave it alone.
            return;
        }
    }
    hide_overlay(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(x: f64, y: f64, width: f64, height: f64, view: (f64, f64)) -> SnipSelection {
        SnipSelection {
            x,
            y,
            width,
            height,
            view_width: view.0,
            view_height: view.1,
        }
    }

    fn rect(x: u32, y: u32, width: u32, height: u32) -> CropRect {
        CropRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn crop_scales_with_the_display_scale_factor() {
        // 100%: CSS pixels are image pixels.
        let at_100 = selection(100.0, 50.0, 400.0, 300.0, (1920.0, 1080.0));
        assert_eq!(crop_rect(1920, 1080, &at_100), Ok(rect(100, 50, 400, 300)));
        // 200%: a 4K frame shown 1920 CSS pixels wide.
        assert_eq!(crop_rect(3840, 2160, &at_100), Ok(rect(200, 100, 800, 600)));
        // 125%: a 2560x1440 frame shown 2048 CSS pixels wide.
        let at_125 = selection(8.0, 8.0, 16.0, 16.0, (2048.0, 1152.0));
        assert_eq!(crop_rect(2560, 1440, &at_125), Ok(rect(10, 10, 20, 20)));
        // 150%: edges are rounded, not sizes (151.5 -> 152, 651 -> 651).
        let at_150 = selection(101.0, 51.0, 333.0, 217.0, (1920.0, 1080.0));
        assert_eq!(crop_rect(2880, 1620, &at_150), Ok(rect(152, 77, 499, 325)));
        // A fractional viewport (1920x1080 at 125% is 1536x864 CSS pixels).
        let whole = selection(0.0, 0.0, 1536.0, 864.0, (1536.0, 864.0));
        assert_eq!(crop_rect(1920, 1080, &whole), Ok(rect(0, 0, 1920, 1080)));
        // The frame is fitted, not stretched: each axis has its own ratio.
        let squeezed = selection(0.0, 540.0, 960.0, 540.0, (1920.0, 1080.0));
        assert_eq!(
            crop_rect(3840, 1080, &squeezed),
            Ok(rect(0, 540, 1920, 540))
        );
    }

    #[test]
    fn crop_is_clamped_to_the_frame() {
        let view = (1920.0, 1080.0);
        let off_top_left = selection(-50.0, -20.0, 100.0, 100.0, view);
        assert_eq!(crop_rect(1920, 1080, &off_top_left), Ok(rect(0, 0, 50, 80)));
        let off_bottom_right = selection(1900.0, 1000.0, 500.0, 500.0, view);
        assert_eq!(
            crop_rect(1920, 1080, &off_bottom_right),
            Ok(rect(1900, 1000, 20, 80))
        );
        let outside = selection(2000.0, 10.0, 100.0, 100.0, view);
        assert!(crop_rect(1920, 1080, &outside).is_err());
    }

    #[test]
    fn crop_refuses_what_is_not_a_region() {
        let view = (1920.0, 1080.0);
        let tiny = selection(10.0, 10.0, 3.0, 200.0, view);
        assert_eq!(
            crop_rect(1920, 1080, &tiny),
            Err("The selection is too small".to_string())
        );
        // The same drag is big enough on a 200% display.
        assert!(crop_rect(3840, 2160, &tiny).is_ok());
        for bad in [
            selection(0.0, 0.0, 0.0, 10.0, view),
            selection(0.0, 0.0, 10.0, -10.0, view),
            selection(f64::NAN, 0.0, 10.0, 10.0, view),
            selection(0.0, 0.0, f64::INFINITY, 10.0, view),
            selection(0.0, 0.0, 10.0, 10.0, (0.0, 1080.0)),
            selection(0.0, 0.0, 10.0, 10.0, (1920.0, f64::NAN)),
        ] {
            assert!(crop_rect(1920, 1080, &bad).is_err(), "{bad:?}");
        }
        let ok = selection(0.0, 0.0, 10.0, 10.0, view);
        assert!(crop_rect(0, 1080, &ok).is_err());
    }

    fn monitor(x: i32, y: i32, width: u32, height: u32, scale: f64) -> MonitorGeometry {
        MonitorGeometry {
            x,
            y,
            width,
            height,
            scale,
        }
    }

    #[test]
    fn the_monitor_under_the_cursor_is_found_at_negative_origins() {
        // Primary in the middle; a 4K monitor to its left (negative x), one
        // above it (negative y) and one to the right.
        let monitors = [
            monitor(0, 0, 1920, 1080, 1.0),
            monitor(-3840, -200, 3840, 2160, 2.0),
            monitor(0, -1440, 2560, 1440, 1.25),
            monitor(1920, 0, 1280, 1024, 1.0),
        ];
        assert_eq!(monitor_at(&monitors, 10.0, 10.0), Some(0));
        assert_eq!(monitor_at(&monitors, -1.0, 500.0), Some(1));
        assert_eq!(monitor_at(&monitors, -3840.0, -200.0), Some(1));
        assert_eq!(monitor_at(&monitors, 100.0, -1.0), Some(2));
        assert_eq!(monitor_at(&monitors, 2000.0, -1440.0), Some(2));
        assert_eq!(monitor_at(&monitors, 1920.0, 0.0), Some(3));
        // Edges belong to one monitor only, and gaps to none.
        assert_eq!(monitor_at(&monitors, 1919.9, 1079.9), Some(0));
        assert_eq!(monitor_at(&monitors, 3200.0, 0.0), None);
        assert_eq!(monitor_at(&monitors, -3841.0, 0.0), None);
        assert_eq!(monitor_at(&[], 0.0, 0.0), None);
    }

    #[test]
    fn capture_monitors_are_matched_by_origin() {
        // Windows and X11: both sides use physical pixels.
        let physical = [
            monitor(0, 0, 1920, 1080, 1.0),
            monitor(-3840, -200, 3840, 2160, 2.0),
            monitor(1920, 0, 2560, 1440, 1.5),
        ];
        for (index, target) in physical.iter().enumerate() {
            assert_eq!(match_capture_monitor(target, &physical, false), Some(index));
        }
        let unknown = monitor(5000, 0, 800, 600, 1.0);
        assert_eq!(match_capture_monitor(&unknown, &physical, false), None);

        // macOS: the capture side reports points. A 2x monitor at points
        // (1440, 0) is at physical (2880, 0), which is also where a third
        // monitor's *points* origin sits; the scaled match picks correctly.
        let points = [
            monitor(0, 0, 1440, 900, 2.0),
            monitor(1440, 0, 1920, 1080, 2.0),
            monitor(2880, 0, 1920, 1080, 1.0),
            monitor(-1280, -100, 1280, 800, 1.0),
        ];
        let second = monitor(2880, 0, 3840, 2160, 2.0);
        assert_eq!(match_capture_monitor(&second, &points, true), Some(1));
        let left = monitor(-1280, -100, 1280, 800, 1.0);
        assert_eq!(match_capture_monitor(&left, &points, true), Some(3));
        let primary = monitor(0, 0, 2880, 1800, 2.0);
        assert_eq!(match_capture_monitor(&primary, &points, true), Some(0));
    }

    #[test]
    fn cancelling_only_drops_the_matching_snip() {
        // No app is needed for the slot logic itself.
        *session_slot() = Some(SnipSession {
            id: 41,
            meeting_id: 1,
            offset_ms: 2_000,
            created: chrono::Utc::now(),
            frame: Arc::new(RgbaImage::new(8, 8)),
            caption: None,
            claimed: false,
        });
        let frame = frame().expect("frame encodes").expect("a snip is waiting");
        assert_eq!((frame.session_id, frame.width, frame.height), (41, 8, 8));
        assert!(session_slot().as_ref().is_some_and(|s| s.claimed));
        // The frame is a PNG of the right size.
        use base64::Engine;
        let png = base64::engine::general_purpose::STANDARD
            .decode(frame.data_base64)
            .expect("base64");
        assert_eq!(editor::png_dimensions(&png), Some((8, 8)));
        *session_slot() = None;
        assert!(frame_is_none());
    }

    fn frame_is_none() -> bool {
        matches!(frame(), Ok(None))
    }
}
