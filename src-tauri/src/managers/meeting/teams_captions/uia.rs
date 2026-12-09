//! Read the live captions pane of new Microsoft Teams (`ms-teams.exe`, a
//! WebView2 app) through Windows UI Automation.
//!
//! Chromium exposes the page to UI Automation with the HTML `id` as
//! AutomationId and the HTML `class` as ClassName. Each caption line is an
//! element whose class includes `fui-ChatMessageCompact__body`, holding a
//! Text element with the speaker's name followed by the Text of the words.
//! The pane may be docked in the meeting window or popped out (and pinned),
//! so every visible Teams window is searched, by content, not by title.
//!
//! A window's whole tree is fetched in one cross-process call (a cache
//! request over the raw view; WebView elements need not be control
//! elements) and searched in memory ([`read_pane`]). Once the pane is found
//! only its own subtree is fetched each poll; the whole-window search runs
//! again when the pane goes stale, at most every few seconds. Chromium only
//! builds its accessibility tree once a client asks, so the first reads of a
//! window can come back empty.
//!
//! COM must be initialised on the calling thread.

use super::super::captions::{read_pane, PaneRead, UiNode};
use std::time::{Duration, Instant};
use windows::core::{Interface, BOOL};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest,
    IUIAutomationElement, TreeScope_Subtree, UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId,
    UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_TextControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
};

/// How long a found pane is trusted before the window is searched again
/// (Chromium can swap the elements under a held reference).
const CONTAINER_TTL: Duration = Duration::from_secs(10);
/// Least time between whole-window searches while no pane is found.
const SEARCH_INTERVAL: Duration = Duration::from_secs(5);
/// Limits on a window's tree, so a huge chat cannot stall the poll.
const MAX_DEPTH: usize = 200;
const MAX_NODES: usize = 20_000;
/// UI Automation gives up on a busy or hung Teams after this.
const CONNECTION_TIMEOUT_MS: u32 = 2_000;
const TRANSACTION_TIMEOUT_MS: u32 = 3_000;

/// Executable names of new Teams.
const TEAMS_PROCESSES: [&str; 2] = ["ms-teams.exe", "msteams.exe"];

pub struct TeamsCaptionsReader {
    automation: IUIAutomation,
    request: IUIAutomationCacheRequest,
    /// The element holding the caption lines, and when it was found.
    container: Option<(IUIAutomationElement, Instant)>,
    last_search: Option<Instant>,
    /// What the last whole-window search found, reported until the next.
    last_pane_found: bool,
}

impl TeamsCaptionsReader {
    /// A reader, or `None` when UI Automation is unavailable.
    pub fn new() -> Option<Self> {
        // SAFETY: plain COM calls on interfaces owned here; COM is
        // initialised on this thread by the caller.
        unsafe {
            let automation: IUIAutomation = match CoCreateInstance::<_, IUIAutomation2>(
                &CUIAutomation8,
                None,
                CLSCTX_INPROC_SERVER,
            ) {
                Ok(automation) => {
                    let _ = automation.SetConnectionTimeout(CONNECTION_TIMEOUT_MS);
                    let _ = automation.SetTransactionTimeout(TRANSACTION_TIMEOUT_MS);
                    automation.cast().ok()?
                }
                Err(_) => CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?,
            };
            let request = automation.CreateCacheRequest().ok()?;
            for property in [
                UIA_NamePropertyId,
                UIA_ClassNamePropertyId,
                UIA_AutomationIdPropertyId,
                UIA_ControlTypePropertyId,
            ] {
                request.AddProperty(property).ok()?;
            }
            request.SetTreeScope(TreeScope_Subtree).ok()?;
            request
                .SetTreeFilter(&automation.RawViewCondition().ok()?)
                .ok()?;
            Some(Self {
                automation,
                request,
                container: None,
                last_search: None,
                last_pane_found: false,
            })
        }
    }

    /// One look at the captions pane.
    pub fn read(&mut self) -> PaneRead {
        if let Some((container, found_at)) = self.container.take() {
            if found_at.elapsed() < CONTAINER_TTL {
                if let Some(read) = self.read_element(&container) {
                    if !read.rows.is_empty() {
                        self.container = Some((container, found_at));
                        return PaneRead {
                            pane_found: true,
                            container: None,
                            ..read
                        };
                    }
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

    /// Search every visible Teams window for the pane.
    fn search_windows(&mut self) -> PaneRead {
        let mut result = PaneRead::default();
        for hwnd in teams_windows() {
            // SAFETY: `hwnd` came from EnumWindows just now; a window that
            // closed meanwhile makes the call fail, which is handled.
            let Ok(window) = (unsafe { self.automation.ElementFromHandle(hwnd) }) else {
                continue;
            };
            let mut elements = Vec::new();
            let Some(read) = self.read_into(&window, &mut elements) else {
                continue;
            };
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

    fn read_element(&self, element: &IUIAutomationElement) -> Option<PaneRead> {
        self.read_into(element, &mut Vec::new())
    }

    /// Fetch `element`'s subtree in one call and read the pane from it.
    /// `elements` receives every element, indexed by [`UiNode::handle`].
    fn read_into(
        &self,
        element: &IUIAutomationElement,
        elements: &mut Vec<IUIAutomationElement>,
    ) -> Option<PaneRead> {
        // SAFETY: COM call on interfaces owned by `self` and the caller.
        let cached = unsafe { element.BuildUpdatedCache(&self.request) }.ok()?;
        let mut budget = MAX_NODES;
        let root = to_node(&cached, elements, 0, &mut budget);
        Some(read_pane(&root))
    }
}

/// Copy a cached element and its cached descendants into plain nodes.
fn to_node(
    element: &IUIAutomationElement,
    elements: &mut Vec<IUIAutomationElement>,
    depth: usize,
    budget: &mut usize,
) -> UiNode {
    let handle = elements.len();
    elements.push(element.clone());
    // SAFETY: reads of properties held in the element's cache.
    let (name, class_name, automation_id, is_text) = unsafe {
        (
            element
                .CachedName()
                .map(|s| s.to_string())
                .unwrap_or_default(),
            element
                .CachedClassName()
                .map(|s| s.to_string())
                .unwrap_or_default(),
            element
                .CachedAutomationId()
                .map(|s| s.to_string())
                .unwrap_or_default(),
            element
                .CachedControlType()
                .is_ok_and(|t| t == UIA_TextControlTypeId),
        )
    };
    let mut children = Vec::new();
    if depth < MAX_DEPTH {
        // SAFETY: as above; a leaf has no cached children array.
        if let Ok(array) = unsafe { element.GetCachedChildren() } {
            let count = unsafe { array.Length() }.unwrap_or(0);
            for i in 0..count {
                if *budget == 0 {
                    break;
                }
                *budget -= 1;
                if let Ok(child) = unsafe { array.GetElement(i) } {
                    children.push(to_node(&child, elements, depth + 1, budget));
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

/// Process ids of running new-Teams processes.
fn teams_pids() -> Vec<u32> {
    let mut pids = Vec::new();
    // SAFETY: the snapshot handle is closed below; the entry is a plain
    // struct sized as the API requires.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return pids;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let exe = &entry.szExeFile;
            let len = exe.iter().position(|&c| c == 0).unwrap_or(exe.len());
            let name = String::from_utf16_lossy(&exe[..len]).to_ascii_lowercase();
            if TEAMS_PROCESSES.contains(&name.as_str()) {
                pids.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    pids
}

struct WindowSearch {
    owners: Vec<u32>,
    found: Vec<HWND>,
}

unsafe extern "system" fn visit_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the `WindowSearch` passed to EnumWindows by
    // `teams_windows`, which outlives the enumeration.
    let search = unsafe { &mut *(lparam.0 as *mut WindowSearch) };
    let mut pid = 0u32;
    // SAFETY: `hwnd` comes from EnumWindows.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if search.owners.contains(&pid)
            && IsWindowVisible(hwnd).as_bool()
            && GetWindowTextLengthW(hwnd) > 0
        {
            search.found.push(hwnd);
        }
    }
    BOOL(1)
}

/// The visible, titled top-level windows of Teams (main window, meeting
/// window, popped-out captions).
fn teams_windows() -> Vec<HWND> {
    let owners = teams_pids();
    if owners.is_empty() {
        return Vec::new();
    }
    let mut search = WindowSearch {
        owners,
        found: Vec::new(),
    };
    // SAFETY: `search` outlives the synchronous enumeration.
    unsafe {
        let _ = EnumWindows(
            Some(visit_window),
            LPARAM(&mut search as *mut WindowSearch as isize),
        );
    }
    search.found
}
