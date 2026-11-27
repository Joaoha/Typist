//! Auto-record meetings: poll for a call in a known meeting app and start a
//! meeting recording (after asking, or straight away), then stop it once the
//! call has been over for a grace period.
//!
//! A call is an active microphone capture owned by a meeting app. On Windows
//! that comes from the WASAPI audio sessions of every capture endpoint. On
//! macOS and Linux, where the microphone's users cannot be listed without
//! extra permissions, it is inferred from in-call processes and window
//! titles (see [`rules`]).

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

/// Longest grace period accepted from settings.
pub const MAX_AUTO_STOP_GRACE_SECS: u32 = 600;

/// State shared between the polling thread and the prompt callback.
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

        let detected = platform::detect(&settings.meeting_auto_record_apps);
        let grace = u64::from(
            settings
                .meeting_auto_stop_grace_secs
                .min(MAX_AUTO_STOP_GRACE_SECS),
        );
        match tracker.update(detected, clock.elapsed().as_secs(), grace) {
            Some(CallEvent::Started(call)) => {
                on_call_started(&app, &state, call, settings.meeting_auto_record)
            }
            Some(CallEvent::Ended(call)) => on_call_ended(&app, &state, call),
            None => {}
        }
    }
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
    match meeting::start_with_fallback(&manager, "call detection") {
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

/// Ask mode: a native prompt with Record and Dismiss, shown even while the
/// main window is hidden in the tray.
fn ask_to_record(app: &AppHandle, state: Arc<Mutex<AutoState>>, call: CallApp) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    let settings = get_settings(app);
    let strings = crate::tray_i18n::get_tray_translations(Some(settings.app_language.clone()));
    let message = strings
        .call_detected_message
        .replace("{{app}}", call.label());
    let app_for_reply = app.clone();
    app.dialog()
        .message(message)
        .title(strings.call_detected_title.clone())
        .kind(MessageDialogKind::Info)
        .buttons(MessageDialogButtons::OkCancelCustom(
            strings.call_detected_record.clone(),
            strings.call_detected_dismiss.clone(),
        ))
        .show(move |record| {
            if record {
                start_for_call(&app_for_reply, &state, call);
            } else {
                info!("Auto-record of {} call dismissed", call.label());
            }
        });
}

/// What the OS tells us about calls, per platform.
mod platform {
    use super::rules::{self, CallApp, WindowInfo};
    use super::MeetingAutoRecordApps;
    use log::debug;

    /// Visible top-level windows of other apps with their titles. Empty when
    /// they cannot be listed (e.g. no permission, or a Wayland session).
    pub fn windows() -> Vec<WindowInfo> {
        match xcap::Window::all() {
            Ok(windows) => windows
                .iter()
                .map(|w| WindowInfo {
                    app_name: w.app_name().unwrap_or_default(),
                    title: w.title().unwrap_or_default(),
                })
                .filter(|w| !w.title.trim().is_empty())
                .collect(),
            Err(e) => {
                debug!("Could not list windows for call detection: {}", e);
                Vec::new()
            }
        }
    }

    #[cfg(target_os = "windows")]
    pub fn detect(apps: &MeetingAutoRecordApps) -> Option<CallApp> {
        let capturing = match wasapi::capture_process_names() {
            Ok(names) => names,
            Err(e) => {
                debug!("Could not list microphone sessions: {}", e);
                return None;
            }
        };
        if capturing.is_empty() {
            return None;
        }
        // Window titles are only needed to tell a Meet tab from other
        // browser use of the microphone.
        let windows = if apps.meet && capturing.iter().any(|p| rules::is_browser(p)) {
            windows()
        } else {
            Vec::new()
        };
        rules::detect_from_capture(&capturing, &windows, apps)
    }

    #[cfg(not(target_os = "windows"))]
    pub fn detect(apps: &MeetingAutoRecordApps) -> Option<CallApp> {
        rules::detect_from_heuristics(&process_names(), &windows(), apps)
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

    /// Processes with an active capture session on any microphone, via the
    /// WASAPI session manager of each active capture endpoint.
    #[cfg(target_os = "windows")]
    mod wasapi {
        use windows::core::{Interface, PWSTR};
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Media::Audio::{
            eCapture, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
            IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        };
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
        };
        use windows::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };

        pub fn capture_process_names() -> Result<Vec<String>, String> {
            let own_pid = std::process::id();
            let mut names = Vec::new();
            // SAFETY: plain COM calls on interfaces owned by this function;
            // COM is initialised for this (the detector's) thread first.
            unsafe {
                // Already-initialised is fine; any real failure surfaces
                // from CoCreateInstance below.
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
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
                        if pid == 0 || pid == own_pid {
                            continue;
                        }
                        if let Some(name) = process_image_name(pid) {
                            names.push(name);
                        }
                    }
                }
            }
            Ok(names)
        }

        /// Full image path of a process, if it can be queried.
        unsafe fn process_image_name(pid: u32) -> Option<String> {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let result = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(handle);
            result.ok()?;
            let len = (len as usize).min(buf.len());
            Some(String::from_utf16_lossy(&buf[..len]))
        }
    }
}
