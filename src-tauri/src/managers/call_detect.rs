//! Auto-record meetings: poll for a call in a known meeting app and start a
//! meeting recording (after asking, or straight away), then stop it once the
//! call has been over for a grace period.
//!
//! A call is an active microphone capture owned by a meeting app. On Windows
//! that comes from the WASAPI audio sessions of every capture endpoint; a
//! browser on the microphone counts as Google Meet only while one of its own
//! windows shows a Meet meeting code, and once such a call is running it
//! lasts as long as the browser keeps the microphone. On macOS and Linux,
//! where the microphone's users cannot be listed without extra permissions,
//! it is inferred from in-call processes and desktop-app window titles, and
//! Google Meet is not detected (see [`rules`]).

pub mod prompt;
pub mod rules;

use crate::managers::meeting::{self, MeetingManager, MeetingState};
use crate::settings::get_settings;
use log::{debug, error, info};
use rules::{CallApp, CallEvent, CallTracker};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// How often the detector looks for a call.
pub const POLL_INTERVAL: Duration = Duration::from_secs(5);

/// What to do when a call is detected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MeetingAutoRecordMode {
    #[default]
    Off,
    Ask,
    Always,
}

/// Which meeting apps may trigger auto-record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct MeetingAutoRecordApps {
    pub teams: bool,
    pub zoom: bool,
    pub meet: bool,
    pub webex: bool,
    pub slack: bool,
}

impl Default for MeetingAutoRecordApps {
    fn default() -> Self {
        Self {
            teams: true,
            zoom: true,
            meet: true,
            webex: true,
            slack: true,
        }
    }
}

/// Default seconds a call must stay undetected before the recording stops.
pub fn default_auto_stop_grace_secs() -> u32 {
    30
}

/// Shortest grace period accepted from settings: anything shorter would end
/// a call on a single missed poll.
pub const MIN_AUTO_STOP_GRACE_SECS: u32 = 10;

/// Longest grace period accepted from settings.
pub const MAX_AUTO_STOP_GRACE_SECS: u32 = 600;

/// A grace period from settings, clamped to the accepted range.
pub fn clamp_auto_stop_grace_secs(secs: u32) -> u32 {
    secs.clamp(MIN_AUTO_STOP_GRACE_SECS, MAX_AUTO_STOP_GRACE_SECS)
}

/// State shared between the polling thread and the prompt's answer.
#[derive(Default)]
struct AutoState {
    /// A detected call is in progress.
    call_active: bool,
    /// The meeting this detector started, which it will also stop.
    auto_meeting_id: Option<i64>,
}

fn lock(state: &Mutex<AutoState>) -> MutexGuard<'_, AutoState> {
    state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Start the background call detector. It idles cheaply while auto-record
/// is off.
pub fn start_call_detector(app: &AppHandle) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("call-detector".into())
        .spawn(move || run(app));
    if let Err(e) = spawned {
        error!("Failed to start the call detector: {}", e);
    }
}

fn run(app: AppHandle) {
    // Per-thread OS setup (COM on Windows), held for the thread's lifetime.
    let _thread_guard = platform::init_thread();
    let state = Arc::new(Mutex::new(AutoState::default()));
    let mut tracker = CallTracker::new();
    let clock = Instant::now();
    loop {
        std::thread::sleep(POLL_INTERVAL);
        let settings = get_settings(&app);
        if settings.meeting_auto_record == MeetingAutoRecordMode::Off {
            if tracker.current().is_some() {
                debug!("Auto-record turned off; forgetting the current call");
                tracker.reset();
                *lock(&state) = AutoState::default();
            }
            continue;
        }

        let observed = platform::observe(&settings.meeting_auto_record_apps, tracker.current());
        let grace = u64::from(clamp_auto_stop_grace_secs(
            settings.meeting_auto_stop_grace_secs,
        ));
        match tracker.update(
            observed.detected,
            observed.keep_alive,
            clock.elapsed().as_secs(),
            grace,
        ) {
            Some(CallEvent::Started(call)) => {
                on_call_started(&app, &state, call, settings.meeting_auto_record)
            }
            Some(CallEvent::Ended(call)) => on_call_ended(&app, &state, call),
            None => {}
        }
    }
}

/// Initialise COM for a thread that reads audio sessions or UI Automation,
/// for as long as the returned guard lives (Windows).
#[cfg(target_os = "windows")]
pub(crate) use platform::init_thread as init_com_thread;

/// Whether Microsoft Teams holds the microphone, so a Teams call is going
/// on (Windows, macOS 14.4+; from the same capture sessions as call
/// detection). On Windows COM must be initialised on the calling thread.
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn teams_in_call() -> bool {
    platform::teams_in_call()
}

fn meeting_manager(app: &AppHandle) -> Option<Arc<MeetingManager>> {
    app.try_state::<Arc<MeetingManager>>()
        .map(|m| m.inner().clone())
}

/// Start recording for a detected call, unless a meeting is already running
/// or the call has ended meanwhile.
fn start_for_call(app: &AppHandle, state: &Mutex<AutoState>, call: CallApp) {
    let Some(manager) = meeting_manager(app) else {
        return;
    };
    if !lock(state).call_active {
        info!("{} call already ended; not recording", call.label());
        return;
    }
    if manager.is_active() {
        info!(
            "{} call detected while a meeting is already recording",
            call.label()
        );
        return;
    }
    match meeting::start_with_fallback(&manager, "call detection", Some(call)) {
        Ok(()) => {
            let id = manager.status().meeting_id;
            info!("Auto-recording {} call as meeting {:?}", call.label(), id);
            lock(state).auto_meeting_id = id;
        }
        Err(e) => {
            error!("Failed to auto-record {} call: {}", call.label(), e);
            meeting::emit_error(app, "start_failed", e);
        }
    }
}

fn on_call_started(
    app: &AppHandle,
    state: &Arc<Mutex<AutoState>>,
    call: CallApp,
    mode: MeetingAutoRecordMode,
) {
    info!("{} call detected (auto-record: {:?})", call.label(), mode);
    {
        let mut s = lock(state);
        s.call_active = true;
        s.auto_meeting_id = None;
    }
    if meeting_manager(app).is_some_and(|m| m.is_active()) {
        info!("A meeting is already recording; leaving it alone");
        return;
    }
    match mode {
        MeetingAutoRecordMode::Off => {}
        MeetingAutoRecordMode::Always => start_for_call(app, state, call),
        MeetingAutoRecordMode::Ask => ask_to_record(app, state.clone(), call),
    }
}

fn on_call_ended(app: &AppHandle, state: &Mutex<AutoState>, call: CallApp) {
    let auto_id = {
        let mut s = lock(state);
        s.call_active = false;
        s.auto_meeting_id.take()
    };
    info!("{} call ended", call.label());
    // A prompt still waiting for an answer has nothing left to record.
    prompt::withdraw(app);
    let (Some(id), Some(manager)) = (auto_id, meeting_manager(app)) else {
        return;
    };
    let status = manager.status();
    // Only stop the meeting this detector started, and only if the user has
    // not already stopped it.
    if status.state != MeetingState::Recording || status.meeting_id != Some(id) {
        return;
    }
    let app = app.clone();
    // Stopping waits for the transcription queue; keep polling meanwhile.
    std::thread::spawn(move || {
        info!("Stopping auto-recorded meeting {}", id);
        if let Err(e) = manager.stop() {
            error!("Failed to stop auto-recorded meeting: {}", e);
            meeting::emit_error(&app, "stop_failed", e);
        }
    });
}

/// Ask mode: the Typist prompt with Record and Dismiss (see [`prompt`]),
/// shown even while the main window is hidden in the tray.
fn ask_to_record(app: &AppHandle, state: Arc<Mutex<AutoState>>, call: CallApp) {
    prompt::show(app, state, call);
}

/// What the OS tells us about calls, per platform.
mod platform {
    use super::rules::{self, CallApp, Detection};
    use super::MeetingAutoRecordApps;
    #[cfg(not(target_os = "macos"))]
    use log::debug;
    use log::info;
    #[cfg(not(target_os = "macos"))]
    use std::fmt::Arguments;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// One poll's view of calls.
    #[derive(Default)]
    pub struct Observed {
        /// A call that would start a recording.
        pub detected: Option<Detection>,
        /// The call in progress is still running even though nothing was
        /// detected (Windows: its browser still holds the microphone).
        pub keep_alive: bool,
    }

    /// Log a recurring condition at info level the first time and at debug
    /// level after that, so a 5-second poll does not flood the log.
    #[cfg(not(target_os = "macos"))]
    fn log_once(flag: &AtomicBool, message: Arguments) {
        if flag.swap(true, Ordering::Relaxed) {
            debug!("{}", message);
        } else {
            info!("{}", message);
        }
    }

    #[cfg(target_os = "windows")]
    pub use win::init_thread;

    /// Nothing to set up per thread outside Windows.
    #[cfg(not(target_os = "windows"))]
    pub struct ThreadGuard;

    #[cfg(not(target_os = "windows"))]
    pub fn init_thread() -> ThreadGuard {
        ThreadGuard
    }

    #[cfg(target_os = "windows")]
    pub fn observe(apps: &MeetingAutoRecordApps, current: Option<CallApp>) -> Observed {
        static SESSIONS_FAILED: AtomicBool = AtomicBool::new(false);
        let capturing = match win::capture_processes() {
            Ok(processes) => processes,
            Err(e) => {
                log_once(
                    &SESSIONS_FAILED,
                    format_args!("Could not list microphone sessions: {}", e),
                );
                return Observed::default();
            }
        };
        if capturing.is_empty() {
            return Observed::default();
        }
        let keep_alive = current.is_some_and(|app| rules::capture_keeps_alive(app, &capturing));
        // Window titles only start a call, so they are read while no call is
        // in progress, and only the titles of the browser processes holding
        // the microphone.
        let windows = if current.is_none() && apps.meet {
            let owners = rules::meet_window_owners(&capturing);
            if owners.is_empty() {
                Vec::new()
            } else {
                win::windows_of(&owners)
            }
        } else {
            Vec::new()
        };
        Observed {
            detected: rules::detect_from_capture(&capturing, &windows, apps),
            keep_alive,
        }
    }

    #[cfg(target_os = "windows")]
    pub fn teams_in_call() -> bool {
        win::capture_processes().is_ok_and(|processes| {
            processes
                .iter()
                .any(|p| rules::native_app_for_process(&p.name) == Some(CallApp::Teams))
        })
    }

    /// macOS 14.4+: the apps using the microphone, as on Windows, with the
    /// process and title heuristics below as a fallback (older macOS, and
    /// calls whose audio runs outside the app, such as Safari's WebKit
    /// helper).
    #[cfg(target_os = "macos")]
    pub fn observe(apps: &MeetingAutoRecordApps, current: Option<CallApp>) -> Observed {
        let Some(capturing) = mac::capture_processes() else {
            return observe_heuristics(apps);
        };
        let keep_alive = current.is_some_and(|app| rules::capture_keeps_alive(app, &capturing));
        // Meet tab titles only start a call, and only those of the browser
        // processes holding the microphone are read.
        let windows = if current.is_none() && apps.meet {
            let owners = rules::meet_window_owners(&capturing);
            if owners.is_empty() {
                Vec::new()
            } else {
                meet_windows(&owners)
            }
        } else {
            Vec::new()
        };
        let detected = rules::detect_from_capture(&capturing, &windows, apps)
            .or_else(|| observe_heuristics(apps).detected);
        Observed {
            detected,
            keep_alive,
        }
    }

    #[cfg(target_os = "macos")]
    pub fn teams_in_call() -> bool {
        mac::capture_processes().is_some_and(|processes| {
            processes
                .iter()
                .any(|p| rules::native_app_for_process(&p.name) == Some(CallApp::Teams))
        })
    }

    /// Windows of the browser processes `owners` (macOS).
    #[cfg(target_os = "macos")]
    fn meet_windows(owners: &[u32]) -> Vec<rules::WindowInfo> {
        if !mac::can_read_titles() {
            return Vec::new();
        }
        mac::windows(|_| true)
            .into_iter()
            .filter(|w| owners.contains(&w.pid))
            .collect()
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    pub fn observe(apps: &MeetingAutoRecordApps, _current: Option<CallApp>) -> Observed {
        observe_heuristics(apps)
    }

    #[cfg(not(target_os = "windows"))]
    fn observe_heuristics(apps: &MeetingAutoRecordApps) -> Observed {
        let processes = process_names();
        // Window titles are only read while an enabled desktop meeting app
        // is running.
        let windows = if rules::title_candidate_running(&processes, apps) {
            candidate_windows(apps)
        } else {
            Vec::new()
        };
        Observed {
            detected: rules::detect_from_heuristics(&processes, &windows, apps),
            keep_alive: false,
        }
    }

    /// Titles of the windows of enabled meeting apps (Linux: X11 windows via
    /// xcap; listed once, with titles read only for meeting apps).
    #[cfg(target_os = "linux")]
    fn candidate_windows(apps: &MeetingAutoRecordApps) -> Vec<rules::WindowInfo> {
        static LIST_FAILED: AtomicBool = AtomicBool::new(false);
        let windows = match xcap::Window::all() {
            Ok(windows) => windows,
            Err(e) => {
                log_once(
                    &LIST_FAILED,
                    format_args!(
                        "Could not list windows for call detection; only in-call processes are used: {}",
                        e
                    ),
                );
                return Vec::new();
            }
        };
        windows
            .iter()
            .filter_map(|w| {
                let app_name = w.app_name().ok()?;
                if !rules::wants_title(&app_name, apps) {
                    return None;
                }
                let title = w.title().ok()?;
                Some(rules::WindowInfo {
                    pid: 0,
                    app_name,
                    title,
                })
            })
            .collect()
    }

    /// Titles of the windows of enabled meeting apps (macOS: one
    /// CoreGraphics window-list snapshot per poll).
    #[cfg(target_os = "macos")]
    fn candidate_windows(apps: &MeetingAutoRecordApps) -> Vec<rules::WindowInfo> {
        static NO_PERMISSION: AtomicBool = AtomicBool::new(false);
        if !mac::can_read_titles() {
            if !NO_PERMISSION.swap(true, Ordering::Relaxed) {
                info!(
                    "Window titles need Screen Recording permission; calls are detected from in-call processes only"
                );
            }
            return Vec::new();
        }
        mac::windows(|owner| rules::wants_title(owner, apps))
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    fn candidate_windows(_apps: &MeetingAutoRecordApps) -> Vec<rules::WindowInfo> {
        Vec::new()
    }

    /// Names of running processes (Linux: `/proc/<pid>/comm`).
    #[cfg(target_os = "linux")]
    fn process_names() -> Vec<String> {
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            })
            .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .collect()
    }

    /// Names of running processes (macOS: `ps`).
    #[cfg(target_os = "macos")]
    fn process_names() -> Vec<String> {
        match std::process::Command::new("ps")
            .args(["-axo", "comm="])
            .output()
        {
            Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect(),
            _ => Vec::new(),
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    fn process_names() -> Vec<String> {
        Vec::new()
    }

    /// Window list via CoreGraphics. xcap's per-window accessors re-copy the
    /// whole window list for every field and warn about Screen Recording on
    /// every call, which is too costly for a 5-second poll.
    #[cfg(target_os = "macos")]
    mod mac {
        use super::super::rules::{CaptureProcess, WindowInfo};
        use super::app_name_from_path;
        use std::ffi::{c_char, c_void, CStr};

        type CFTypeRef = *const c_void;
        type CFIndex = isize;
        type CFTypeID = usize;

        const ON_SCREEN_ONLY: u32 = 1 << 0;
        const EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
        const NULL_WINDOW_ID: u32 = 0;
        const UTF8: u32 = 0x0800_0100;
        const SINT32: CFIndex = 3;

        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> CFTypeRef;
            fn CGPreflightScreenCaptureAccess() -> bool;
            static kCGWindowOwnerName: CFTypeRef;
            static kCGWindowOwnerPID: CFTypeRef;
            static kCGWindowName: CFTypeRef;
        }

        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFArrayGetCount(array: CFTypeRef) -> CFIndex;
            fn CFArrayGetValueAtIndex(array: CFTypeRef, index: CFIndex) -> CFTypeRef;
            fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
            fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
            fn CFStringGetTypeID() -> CFTypeID;
            fn CFNumberGetTypeID() -> CFTypeID;
            fn CFNumberGetValue(number: CFTypeRef, the_type: CFIndex, value: *mut c_void) -> u8;
            fn CFStringGetLength(string: CFTypeRef) -> CFIndex;
            fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: u32) -> CFIndex;
            fn CFStringGetCString(
                string: CFTypeRef,
                buffer: *mut c_char,
                size: CFIndex,
                encoding: u32,
            ) -> u8;
            fn CFRelease(cf: CFTypeRef);
        }

        /// Whether other apps' window titles are visible to this process.
        pub fn can_read_titles() -> bool {
            // SAFETY: no arguments; only reads the permission state.
            unsafe { CGPreflightScreenCaptureAccess() }
        }

        /// A CFString value as a Rust string; `None` for anything else.
        ///
        /// # Safety
        /// `value` must be null or a valid CoreFoundation object.
        unsafe fn cf_string(value: CFTypeRef) -> Option<String> {
            // SAFETY: guaranteed by the caller; the buffer is sized for the
            // UTF-8 form plus the terminator.
            unsafe {
                if value.is_null() || CFGetTypeID(value) != CFStringGetTypeID() {
                    return None;
                }
                let size = CFStringGetMaximumSizeForEncoding(CFStringGetLength(value), UTF8) + 1;
                let mut buf = vec![0 as c_char; usize::try_from(size).ok()?];
                if CFStringGetCString(value, buf.as_mut_ptr(), size, UTF8) == 0 {
                    return None;
                }
                Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
            }
        }

        /// A CFNumber value as a `u32`; `None` for anything else.
        ///
        /// # Safety
        /// `value` must be null or a valid CoreFoundation object.
        unsafe fn cf_u32(value: CFTypeRef) -> Option<u32> {
            // SAFETY: guaranteed by the caller; the number is read into an
            // `i32`, matching `SINT32`.
            unsafe {
                if value.is_null() || CFGetTypeID(value) != CFNumberGetTypeID() {
                    return None;
                }
                let mut n: i32 = 0;
                if CFNumberGetValue(value, SINT32, (&mut n as *mut i32).cast()) == 0 {
                    return None;
                }
                u32::try_from(n).ok()
            }
        }

        /// On-screen windows from one window-list snapshot, with titles read
        /// only for owners accepted by `wants_title`.
        pub fn windows(wants_title: impl Fn(&str) -> bool) -> Vec<WindowInfo> {
            let mut found = Vec::new();
            // SAFETY: the copied array is owned here and released at the end;
            // the dictionaries and strings read from it are borrowed from it
            // and copied into Rust strings before the release.
            unsafe {
                let list = CGWindowListCopyWindowInfo(
                    ON_SCREEN_ONLY | EXCLUDE_DESKTOP_ELEMENTS,
                    NULL_WINDOW_ID,
                );
                if list.is_null() {
                    return found;
                }
                for i in 0..CFArrayGetCount(list) {
                    let dict = CFArrayGetValueAtIndex(list, i);
                    if dict.is_null() {
                        continue;
                    }
                    let Some(owner) = cf_string(CFDictionaryGetValue(dict, kCGWindowOwnerName))
                    else {
                        continue;
                    };
                    if !wants_title(&owner) {
                        continue;
                    }
                    let Some(title) = cf_string(CFDictionaryGetValue(dict, kCGWindowName)) else {
                        continue;
                    };
                    found.push(WindowInfo {
                        pid: cf_u32(CFDictionaryGetValue(dict, kCGWindowOwnerPID)).unwrap_or(0),
                        app_name: owner,
                        title,
                    });
                }
                CFRelease(list);
            }
            found
        }

        /// Processes using a microphone, named after the app bundle they
        /// belong to (a Chrome helper is "Google Chrome"), with their
        /// parents. `None` before macOS 14.4.
        pub fn capture_processes() -> Option<Vec<CaptureProcess>> {
            let pids = crate::audio_toolkit::audio::microphone_pids()?;
            Some(
                pids.into_iter()
                    .map(|pid| {
                        let process = CaptureProcess::new(pid, &app_name(pid));
                        match parent_pid(pid) {
                            Some(parent) if parent > 1 => {
                                process.with_parent(parent, &app_name(parent))
                            }
                            _ => process,
                        }
                    })
                    .collect(),
            )
        }

        /// The outermost `.app` bundle in the process's executable path,
        /// else the executable's file name.
        fn app_name(pid: u32) -> String {
            let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
            // SAFETY: `buf` has room for the declared size.
            let len = unsafe {
                libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32)
            };
            let Ok(len) = usize::try_from(len) else {
                return String::new();
            };
            if len == 0 {
                return String::new();
            }
            app_name_from_path(&String::from_utf8_lossy(&buf[..len]))
        }

        fn parent_pid(pid: u32) -> Option<u32> {
            let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
            let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
            // SAFETY: `info` has room for `size` bytes.
            let written = unsafe {
                libc::proc_pidinfo(
                    pid as i32,
                    libc::PROC_PIDTBSDINFO,
                    0,
                    info.as_mut_ptr().cast(),
                    size,
                )
            };
            // SAFETY: the whole struct was filled in, and it is plain data.
            (written == size).then(|| unsafe { info.assume_init() }.pbi_ppid)
        }
    }

    /// `/Applications/Google Chrome.app/Contents/Frameworks/.../Google
    /// Chrome Helper.app/Contents/MacOS/Google Chrome Helper` -> `Google
    /// Chrome`; a path with no bundle gives its file name.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn app_name_from_path(path: &str) -> String {
        path.split('/')
            .find_map(|part| part.strip_suffix(".app"))
            .filter(|name| !name.is_empty())
            .or_else(|| path.rsplit('/').next())
            .unwrap_or_default()
            .to_string()
    }

    #[cfg(test)]
    mod tests {
        use super::app_name_from_path;

        #[test]
        fn helper_processes_are_named_after_their_app() {
            assert_eq!(
                app_name_from_path(
                    "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Versions/1/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper"
                ),
                "Google Chrome"
            );
            assert_eq!(
                app_name_from_path("/Applications/zoom.us.app/Contents/MacOS/zoom.us"),
                "zoom.us"
            );
        }

        #[test]
        fn processes_outside_a_bundle_keep_their_file_name() {
            assert_eq!(app_name_from_path("/usr/libexec/coreaudiod"), "coreaudiod");
            assert_eq!(app_name_from_path(""), "");
        }
    }

    /// Microphone capture sessions and window titles via Win32.
    #[cfg(target_os = "windows")]
    mod win {
        use super::super::rules::{CaptureProcess, WindowInfo};
        use std::collections::HashMap;
        use windows::core::{Interface, BOOL};
        use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
        use windows::Win32::Media::Audio::{
            eCapture, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
            IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        };
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
        };
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        };

        /// COM initialised for the detector thread, released with it.
        pub struct ComGuard {
            initialised: bool,
        }

        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.initialised {
                    // SAFETY: balances the successful CoInitializeEx made on
                    // this same thread in `init_thread`.
                    unsafe { CoUninitialize() };
                }
            }
        }

        /// Initialise COM once for the detector thread.
        pub fn init_thread() -> ComGuard {
            // SAFETY: called at the start of the detector thread, which keeps
            // the guard (and so the matching CoUninitialize) until it ends.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_err() {
                log::warn!("Could not initialise COM for call detection: {:?}", hr);
            }
            ComGuard {
                initialised: hr.is_ok(),
            }
        }

        /// Processes with an active capture session on any microphone, with
        /// their names and parents.
        pub fn capture_processes() -> Result<Vec<CaptureProcess>, String> {
            let pids = capture_pids()?;
            if pids.is_empty() {
                return Ok(Vec::new());
            }
            let table = process_table();
            Ok(pids
                .into_iter()
                .filter_map(|pid| {
                    let (name, parent_pid) = table.get(&pid)?.clone();
                    let parent_name = table
                        .get(&parent_pid)
                        .map(|(n, _)| n.clone())
                        .unwrap_or_default();
                    Some(CaptureProcess {
                        pid,
                        name,
                        parent_pid,
                        parent_name,
                    })
                })
                .collect())
        }

        /// PIDs with an active capture session, via the WASAPI session
        /// manager of each active capture endpoint. COM must already be
        /// initialised on this thread (see [`init_thread`]).
        fn capture_pids() -> Result<Vec<u32>, String> {
            let own_pid = std::process::id();
            let mut pids = Vec::new();
            // SAFETY: plain COM calls on interfaces owned by this function.
            unsafe {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                        .map_err(|e| e.to_string())?;
                let devices = enumerator
                    .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
                    .map_err(|e| e.to_string())?;
                let device_count = devices.GetCount().map_err(|e| e.to_string())?;
                for i in 0..device_count {
                    let Ok(device) = devices.Item(i) else {
                        continue;
                    };
                    let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)
                    else {
                        continue;
                    };
                    let Ok(sessions) = manager.GetSessionEnumerator() else {
                        continue;
                    };
                    let session_count = sessions.GetCount().unwrap_or(0);
                    for j in 0..session_count {
                        let Ok(control) = sessions.GetSession(j) else {
                            continue;
                        };
                        if control.GetState().ok() != Some(AudioSessionStateActive) {
                            continue;
                        }
                        let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                            continue;
                        };
                        let Ok(pid) = control2.GetProcessId() else {
                            continue;
                        };
                        if pid != 0 && pid != own_pid {
                            pids.push(pid);
                        }
                    }
                }
            }
            pids.sort_unstable();
            pids.dedup();
            Ok(pids)
        }

        /// Every running process: pid -> (executable name, parent pid). One
        /// snapshot, without opening any process.
        fn process_table() -> HashMap<u32, (String, u32)> {
            let mut table = HashMap::new();
            // SAFETY: the snapshot handle is closed below; the entry is a
            // plain struct sized as the API requires.
            unsafe {
                let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                    return table;
                };
                let mut entry = PROCESSENTRY32W {
                    dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                    ..Default::default()
                };
                let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
                while more {
                    let exe = &entry.szExeFile;
                    let len = exe.iter().position(|&c| c == 0).unwrap_or(exe.len());
                    table.insert(
                        entry.th32ProcessID,
                        (
                            String::from_utf16_lossy(&exe[..len]),
                            entry.th32ParentProcessID,
                        ),
                    );
                    more = Process32NextW(snapshot, &mut entry).is_ok();
                }
                let _ = CloseHandle(snapshot);
            }
            table
        }

        struct WindowSearch<'a> {
            owners: &'a [u32],
            found: Vec<WindowInfo>,
        }

        unsafe extern "system" fn visit_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: `lparam` is the `WindowSearch` passed to EnumWindows by
            // `windows_of`, which outlives the enumeration.
            let search = unsafe { &mut *(lparam.0 as *mut WindowSearch) };
            let mut pid = 0u32;
            // SAFETY: `hwnd` comes from EnumWindows; the buffers are local.
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if search.owners.contains(&pid) && IsWindowVisible(hwnd).as_bool() {
                    let mut buf = [0u16; 512];
                    let len = GetWindowTextW(hwnd, &mut buf);
                    if len > 0 {
                        let len = (len as usize).min(buf.len());
                        search.found.push(WindowInfo {
                            pid,
                            app_name: String::new(),
                            title: String::from_utf16_lossy(&buf[..len]),
                        });
                    }
                }
            }
            BOOL(1)
        }

        /// Titles of the visible top-level windows owned by `owners`. Titles
        /// of other processes' windows are never read.
        pub fn windows_of(owners: &[u32]) -> Vec<WindowInfo> {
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
    }
}
