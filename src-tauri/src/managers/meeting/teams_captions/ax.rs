//! Read the live captions pane of Microsoft Teams on macOS through the
//! Accessibility API (the counterpart of [`super::uia`] on Windows).
//!
//! Teams draws the same web page on both platforms, and the macOS web views
//! (WebKit and Chromium) expose the HTML `id` as `AXDOMIdentifier` and the
//! `class` list as `AXDOMClassList`. Those become the
//! [`UiNode::automation_id`] and [`UiNode::class_name`] that
//! [`read_pane`] looks for, so the pane is found and read by the same rules
//! as on Windows. A caption line's words are `AXStaticText` elements whose
//! `AXValue` is the text.
//!
//! Every attribute read is a call into Teams, so each element's attributes
//! are fetched together, the whole-window search runs at most every few
//! seconds, and once the pane is found only its own subtree is read.
//!
//! Needs the Accessibility permission Typist already asks for to paste
//! text; without it there is no reader.

use super::super::captions::{read_pane, PaneRead, UiNode};
use objc2_application_services::{
    AXCopyMultipleAttributeOptions, AXError, AXIsProcessTrusted, AXUIElement,
};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType, Type};
use std::ptr::NonNull;
use std::time::{Duration, Instant};

/// How long a found pane is trusted before the windows are searched again.
const CONTAINER_TTL: Duration = Duration::from_secs(10);
/// Least time between whole-window searches.
const SEARCH_INTERVAL: Duration = Duration::from_secs(5);
const MAX_DEPTH: usize = 200;
const MAX_NODES: usize = 20_000;
/// Longest wait for Teams to answer one request.
const MESSAGING_TIMEOUT_SECS: f32 = 1.0;

/// Bundle names of the Teams apps (new, renamed new, classic).
const TEAMS_APPS: [&str; 3] = [
    "Microsoft Teams",
    "Microsoft Teams (work or school)",
    "Microsoft Teams classic",
];

/// Attributes read from every element, in this order.
const ATTRIBUTES: [&str; 7] = [
    "AXRole",
    "AXValue",
    "AXTitle",
    "AXDescription",
    "AXDOMClassList",
    "AXDOMIdentifier",
    "AXChildren",
];

pub struct TeamsCaptionsReader {
    attributes: CFRetained<CFArray<CFString>>,
    /// The element holding the caption lines, and when it was found.
    container: Option<(CFRetained<AXUIElement>, Instant)>,
    last_search: Option<Instant>,
    /// What the last whole-window search found, reported until the next.
    last_pane_found: bool,
}

impl TeamsCaptionsReader {
    /// A reader, or `None` without the Accessibility permission.
    pub fn new() -> Option<Self> {
        // SAFETY: only reads the permission state.
        if !unsafe { AXIsProcessTrusted() } {
            return None;
        }
        // SAFETY: the system-wide element sets this process's default
        // timeout for every element it reads.
        unsafe {
            AXUIElement::new_system_wide().set_messaging_timeout(MESSAGING_TIMEOUT_SECS);
        }
        let names: Vec<CFRetained<CFString>> =
            ATTRIBUTES.iter().map(|a| CFString::from_str(a)).collect();
        Some(Self {
            attributes: CFArray::from_retained_objects(&names),
            container: None,
            last_search: None,
            last_pane_found: false,
        })
    }

    /// One look at the captions pane.
    pub fn read(&mut self) -> PaneRead {
        if let Some((container, found_at)) = self.container.take() {
            if found_at.elapsed() < CONTAINER_TTL {
                let read = self.read_into(&container, &mut Vec::new());
                if !read.rows.is_empty() {
                    self.container = Some((container, found_at));
                    return PaneRead {
                        pane_found: true,
                        container: None,
                        ..read
                    };
                }
            }
            // Stale, gone or emptied: search again straight away.
            self.last_search = None;
        }
        if self
            .last_search
            .is_some_and(|at| at.elapsed() < SEARCH_INTERVAL)
        {
            return PaneRead {
                pane_found: self.last_pane_found,
                ..PaneRead::default()
            };
        }
        self.last_search = Some(Instant::now());
        let read = self.search_windows();
        self.last_pane_found = read.pane_found;
        read
    }

    /// Search every Teams window for the pane.
    fn search_windows(&mut self) -> PaneRead {
        let mut result = PaneRead::default();
        for window in teams_windows() {
            let mut elements = Vec::new();
            let read = self.read_into(&window, &mut elements);
            result.pane_found |= read.pane_found;
            if read.rows.is_empty() {
                continue;
            }
            self.container = read
                .container
                .and_then(|handle| elements.get(handle).cloned())
                .map(|element| (element, Instant::now()));
            result.rows = read.rows;
            break;
        }
        result
    }

    /// Read `element`'s subtree and the pane from it. `elements` receives
    /// every element, indexed by [`UiNode::handle`].
    fn read_into(
        &self,
        element: &CFRetained<AXUIElement>,
        elements: &mut Vec<CFRetained<AXUIElement>>,
    ) -> PaneRead {
        let mut budget = MAX_NODES;
        let root = self.to_node(element, elements, 0, &mut budget);
        read_pane(&root)
    }

    /// Copy an element and its descendants into plain nodes.
    fn to_node(
        &self,
        element: &CFRetained<AXUIElement>,
        elements: &mut Vec<CFRetained<AXUIElement>>,
        depth: usize,
        budget: &mut usize,
    ) -> UiNode {
        let handle = elements.len();
        elements.push(element.clone());
        let values = self.values(element);
        let text = |i: usize| values.get(i).and_then(|v| as_string(v.as_deref()));
        let is_text = text(0).as_deref() == Some("AXStaticText");
        let name = if is_text {
            text(1)
        } else {
            text(2).filter(|t| !t.is_empty()).or_else(|| text(3))
        }
        .unwrap_or_default();
        let class_name = values
            .get(4)
            .and_then(|v| as_array(v.as_deref()))
            .map(|classes| {
                classes
                    .iter()
                    .filter_map(|c| as_string(Some(&c)))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let automation_id = text(5).unwrap_or_default();

        let mut children = Vec::new();
        if depth < MAX_DEPTH {
            if let Some(list) = values.get(6).and_then(|v| as_array(v.as_deref())) {
                for child in list.iter() {
                    if *budget == 0 {
                        break;
                    }
                    *budget -= 1;
                    if let Ok(child) = child.downcast::<AXUIElement>() {
                        children.push(self.to_node(&child, elements, depth + 1, budget));
                    }
                }
            }
        }
        UiNode {
            name,
            class_name,
            automation_id,
            is_text,
            handle,
            children,
        }
    }

    /// The [`ATTRIBUTES`] of `element`, `None` where it has no such value
    /// (an empty list when it could not be read at all).
    fn values(&self, element: &AXUIElement) -> Vec<Option<CFRetained<CFType>>> {
        let mut out: *const CFArray = std::ptr::null();
        // SAFETY: the attribute list holds CFStrings and `out` is a valid
        // out pointer; a returned array is owned by the caller.
        let status = unsafe {
            element.copy_multiple_attribute_values(
                self.attributes.as_ref(),
                AXCopyMultipleAttributeOptions::empty(),
                NonNull::from(&mut out),
            )
        };
        if status != AXError::Success {
            return Vec::new();
        }
        let Some(out) = NonNull::new(out.cast_mut()) else {
            return Vec::new();
        };
        // SAFETY: a "Copy" function's result, owned here, holding CF
        // objects (attributes without a value come back as error values).
        let values: CFRetained<CFArray<CFType>> =
            unsafe { CFRetained::cast_unchecked(CFRetained::from_raw(out)) };
        (0..ATTRIBUTES.len()).map(|i| values.get(i)).collect()
    }
}

fn as_string(value: Option<&CFType>) -> Option<String> {
    value?.downcast_ref::<CFString>().map(|s| s.to_string())
}

fn as_array(value: Option<&CFType>) -> Option<CFRetained<CFArray<CFType>>> {
    let array = value?.downcast_ref::<CFArray>()?;
    // SAFETY: every CFArray holds CF objects.
    Some(unsafe { CFRetained::cast_unchecked(array.retain()) })
}

/// A Teams process's accessibility element, with the web view's tree
/// switched on (Chromium-based Teams builds it only when asked).
fn teams_app(pid: i32) -> CFRetained<AXUIElement> {
    // SAFETY: creating an element for a pid makes no call into the app;
    // setting an attribute it does not support just fails.
    unsafe {
        let app = AXUIElement::new_application(pid);
        let _ = app.set_attribute_value(
            &CFString::from_static_str("AXManualAccessibility"),
            CFBoolean::new(true),
        );
        app
    }
}

/// The windows of every running Teams app (main window, meeting window,
/// popped-out captions).
fn teams_windows() -> Vec<CFRetained<AXUIElement>> {
    let mut windows = Vec::new();
    for pid in teams_pids() {
        let app = teams_app(pid);
        let mut value: *const CFType = std::ptr::null();
        // SAFETY: valid attribute name and out pointer; a returned value
        // is owned by the caller.
        let status = unsafe {
            app.copy_attribute_value(
                &CFString::from_static_str("AXWindows"),
                NonNull::from(&mut value),
            )
        };
        if status != AXError::Success {
            continue;
        }
        let Some(value) = NonNull::new(value.cast_mut()) else {
            continue;
        };
        // SAFETY: a "Copy" function's result, owned here.
        let value: CFRetained<CFType> = unsafe { CFRetained::from_raw(value) };
        if let Some(list) = as_array(Some(&value)) {
            windows.extend(
                list.iter()
                    .filter_map(|w| w.downcast::<AXUIElement>().ok()),
            );
        }
    }
    windows
}

/// Process ids of the Teams apps themselves (not their helpers).
fn teams_pids() -> Vec<i32> {
    let mut pids = vec![0i32; 4096];
    let bytes = (pids.len() * std::mem::size_of::<i32>()) as i32;
    // SAFETY: `pids` has room for `bytes` bytes.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    pids.truncate(count.min(pids.len()));
    pids.retain(|&pid| pid > 0 && executable_path(pid).is_some_and(|p| is_teams_app(&p)));
    pids
}

fn executable_path(pid: i32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `buf` has room for the declared size.
    let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    let len = usize::try_from(len).ok().filter(|&n| n > 0)?;
    Some(String::from_utf8_lossy(&buf[..len]).into_owned())
}

/// `/Applications/Microsoft Teams.app/Contents/MacOS/MSTeams`: the main
/// executable of a Teams bundle, not a helper app nested inside it.
fn is_teams_app(path: &str) -> bool {
    let mut bundles = path.split('/').filter_map(|part| part.strip_suffix(".app"));
    matches!(
        (bundles.next(), bundles.next()),
        (Some(name), None) if TEAMS_APPS.contains(&name)
    )
}

#[cfg(test)]
mod tests {
    use super::is_teams_app;

    #[test]
    fn only_the_teams_app_itself_is_read() {
        assert!(is_teams_app(
            "/Applications/Microsoft Teams.app/Contents/MacOS/MSTeams"
        ));
        assert!(is_teams_app(
            "/Applications/Microsoft Teams (work or school).app/Contents/MacOS/MSTeams"
        ));
        assert!(!is_teams_app(
            "/Applications/Microsoft Teams.app/Contents/Helpers/Microsoft Teams WebView.app/Contents/MacOS/Microsoft Teams WebView"
        ));
        assert!(!is_teams_app("/Applications/zoom.us.app/Contents/MacOS/zoom.us"));
    }
}
