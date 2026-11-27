//! Pure call-detection rules: which processes and window titles mean a call
//! is in progress, and the start/end state machine with its grace period.
//! Kept free of OS calls so every rule is unit tested on every platform.

use super::MeetingAutoRecordApps;

/// A meeting app whose calls can start a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CallApp {
    Teams,
    Zoom,
    Meet,
    Webex,
    Slack,
}

impl CallApp {
    /// Product name shown in the auto-record prompt and logs.
    pub fn label(self) -> &'static str {
        match self {
            CallApp::Teams => "Microsoft Teams",
            CallApp::Zoom => "Zoom",
            CallApp::Meet => "Google Meet",
            CallApp::Webex => "Webex",
            CallApp::Slack => "Slack",
        }
    }

    pub fn is_enabled(self, apps: &MeetingAutoRecordApps) -> bool {
        match self {
            CallApp::Teams => apps.teams,
            CallApp::Zoom => apps.zoom,
            CallApp::Meet => apps.meet,
            CallApp::Webex => apps.webex,
            CallApp::Slack => apps.slack,
        }
    }
}

/// A top-level window: the name of the app that owns it and its title.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub app_name: String,
    pub title: String,
}

impl WindowInfo {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(app_name: &str, title: &str) -> Self {
        Self {
            app_name: app_name.to_string(),
            title: title.to_string(),
        }
    }
}

/// Lower-case base name of a process or app, without directories or a
/// `.exe` / `.app` suffix: `C:\Program Files\Zoom\Zoom.exe` -> `zoom`.
pub fn normalise_process_name(name: &str) -> String {
    let base = name
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    for suffix in [".exe", ".app"] {
        if let Some(stripped) = base.strip_suffix(suffix) {
            return stripped.to_string();
        }
    }
    base
}

/// The desktop meeting app a process (or app name) belongs to.
pub fn native_app_for_process(name: &str) -> Option<CallApp> {
    let name = normalise_process_name(name);
    match name.as_str() {
        "ms-teams"
        | "msteams"
        | "teams"
        | "microsoft teams"
        | "microsoft teams (work or school)"
        | "microsoft teams classic"
        | "teams-for-linux" => Some(CallApp::Teams),
        "zoom" | "zoom.us" | "zoom workplace" | "cpthost" | "aomhost" => Some(CallApp::Zoom),
        "webex"
        | "cisco webex meetings"
        | "webex meetings"
        | "ciscocollabhost"
        | "webexmta"
        | "atmgr"
        | "webexhost"
        | "meeting center" => Some(CallApp::Webex),
        "slack" => Some(CallApp::Slack),
        _ => None,
    }
}

/// True for web browsers (Google Meet runs in one).
pub fn is_browser(name: &str) -> bool {
    matches!(
        normalise_process_name(name).as_str(),
        "chrome"
            | "google chrome"
            | "chromium"
            | "chromium-browser"
            | "msedge"
            | "microsoft edge"
            | "microsoft-edge"
            | "firefox"
            | "firefox-esr"
            | "brave"
            | "brave browser"
            | "brave-browser"
            | "arc"
            | "opera"
            | "vivaldi"
            | "safari"
            | "zen"
            | "zen browser"
    )
}

/// Words of a title, lower-case, split on anything that is not a letter or
/// digit.
fn title_words(title: &str) -> Vec<String> {
    title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// A browser tab title for a Google Meet call ("Meet - abc-defg-hij",
/// "Meet – Weekly sync", or anything naming Google Meet).
pub fn is_meet_title(title: &str) -> bool {
    let t = title.trim().to_lowercase();
    t.starts_with("meet - ")
        || t.starts_with("meet – ")
        || t.contains("google meet")
        || t.contains("meet.google.com")
}

/// Window-title evidence of a call in a desktop meeting app, for platforms
/// where the microphone's users cannot be listed.
pub fn title_indicates_call(app: CallApp, title: &str) -> bool {
    let lower = title.to_lowercase();
    let words = title_words(title);
    let has = |w: &str| words.iter().any(|x| x == w);
    match app {
        CallApp::Zoom => lower.contains("zoom meeting") || lower.contains("zoom webinar"),
        CallApp::Teams => has("meeting") || has("call"),
        CallApp::Slack => has("huddle"),
        CallApp::Webex => has("meeting") && !lower.trim().eq_ignore_ascii_case("webex meetings"),
        CallApp::Meet => is_meet_title(title),
    }
}

/// Processes that only run while a call is in progress.
fn in_call_process(name: &str) -> Option<CallApp> {
    match normalise_process_name(name).as_str() {
        "cpthost" | "aomhost" => Some(CallApp::Zoom),
        "webexmta" | "atmgr" => Some(CallApp::Webex),
        _ => None,
    }
}

fn meet_window_open(windows: &[WindowInfo]) -> bool {
    windows.iter().any(|w| {
        (w.app_name.trim().is_empty() || is_browser(&w.app_name)) && is_meet_title(&w.title)
    })
}

/// Detect a call from the processes that are capturing the microphone
/// (Windows: active WASAPI capture sessions). A browser capturing the
/// microphone counts as Google Meet only while a Meet tab title is visible.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn detect_from_capture(
    capturing: &[String],
    windows: &[WindowInfo],
    apps: &MeetingAutoRecordApps,
) -> Option<CallApp> {
    for process in capturing {
        if let Some(app) = native_app_for_process(process) {
            if app.is_enabled(apps) {
                return Some(app);
            }
        }
    }
    if apps.meet && capturing.iter().any(|p| is_browser(p)) && meet_window_open(windows) {
        return Some(CallApp::Meet);
    }
    None
}

/// Detect a call from running processes and window titles (macOS, Linux),
/// where the apps using the microphone are not available.
pub fn detect_from_heuristics(
    processes: &[String],
    windows: &[WindowInfo],
    apps: &MeetingAutoRecordApps,
) -> Option<CallApp> {
    for process in processes {
        if let Some(app) = in_call_process(process) {
            if app.is_enabled(apps) {
                return Some(app);
            }
        }
    }
    for window in windows {
        if let Some(app) = native_app_for_process(&window.app_name) {
            if app.is_enabled(apps) && title_indicates_call(app, &window.title) {
                return Some(app);
            }
        }
    }
    if apps.meet && meet_window_open(windows) {
        return Some(CallApp::Meet);
    }
    None
}

/// A change in call state reported by [`CallTracker::update`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallEvent {
    Started(CallApp),
    Ended(CallApp),
}

/// Turns per-poll detections into call start/end events. A call ends only
/// after it has gone undetected for the grace period, so a brief gap (a
/// device switch, a moment on hold) does not stop the recording.
#[derive(Clone, Debug, Default)]
pub struct CallTracker {
    current: Option<CallApp>,
    last_seen_secs: u64,
}

impl CallTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// The call in progress, if any.
    pub fn current(&self) -> Option<CallApp> {
        self.current
    }

    /// Forget any call in progress without reporting its end.
    pub fn reset(&mut self) {
        self.current = None;
    }

    /// Feed one poll. `now_secs` is a monotonic clock in seconds.
    pub fn update(
        &mut self,
        detected: Option<CallApp>,
        now_secs: u64,
        grace_secs: u64,
    ) -> Option<CallEvent> {
        match (self.current, detected) {
            (None, Some(app)) => {
                self.current = Some(app);
                self.last_seen_secs = now_secs;
                Some(CallEvent::Started(app))
            }
            (Some(_), Some(_)) => {
                self.last_seen_secs = now_secs;
                None
            }
            (Some(app), None) => {
                if now_secs.saturating_sub(self.last_seen_secs) >= grace_secs {
                    self.current = None;
                    Some(CallEvent::Ended(app))
                } else {
                    None
                }
            }
            (None, None) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_apps() -> MeetingAutoRecordApps {
        MeetingAutoRecordApps::default()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn process_names_are_normalised() {
        assert_eq!(
            normalise_process_name(r"C:\Program Files\Zoom\bin\Zoom.exe"),
            "zoom"
        );
        assert_eq!(
            normalise_process_name("/Applications/zoom.us.app"),
            "zoom.us"
        );
        assert_eq!(normalise_process_name("  ms-teams.EXE "), "ms-teams");
        assert_eq!(normalise_process_name("slack"), "slack");
    }

    #[test]
    fn known_meeting_processes() {
        assert_eq!(
            native_app_for_process(r"C:\x\ms-teams.exe"),
            Some(CallApp::Teams)
        );
        assert_eq!(
            native_app_for_process("Microsoft Teams"),
            Some(CallApp::Teams)
        );
        assert_eq!(native_app_for_process("Zoom.exe"), Some(CallApp::Zoom));
        assert_eq!(native_app_for_process("zoom.us"), Some(CallApp::Zoom));
        assert_eq!(
            native_app_for_process("CiscoCollabHost.exe"),
            Some(CallApp::Webex)
        );
        assert_eq!(native_app_for_process("Slack"), Some(CallApp::Slack));
        assert_eq!(native_app_for_process("chrome.exe"), None);
        assert_eq!(native_app_for_process("Discord.exe"), None);
    }

    #[test]
    fn browsers_and_meet_titles() {
        assert!(is_browser(r"C:\Program Files\Google\Chrome\chrome.exe"));
        assert!(is_browser("Microsoft Edge"));
        assert!(is_browser("firefox"));
        assert!(!is_browser("ms-teams.exe"));

        assert!(is_meet_title("Meet - abc-defg-hij"));
        assert!(is_meet_title("Meet – Weekly sync - Google Chrome"));
        assert!(is_meet_title("Weekly sync - Google Meet"));
        assert!(!is_meet_title("Meeting notes - Google Docs"));
        assert!(!is_meet_title("Inbox - Gmail"));
    }

    #[test]
    fn windows_capture_sessions_map_to_apps() {
        let apps = all_apps();
        assert_eq!(
            detect_from_capture(&strings(&[r"C:\x\Zoom.exe"]), &[], &apps),
            Some(CallApp::Zoom)
        );
        assert_eq!(
            detect_from_capture(&strings(&["slack.exe"]), &[], &apps),
            Some(CallApp::Slack)
        );
        // Something unrelated recording the mic is not a call.
        assert_eq!(
            detect_from_capture(&strings(&["obs64.exe"]), &[], &apps),
            None
        );
        assert_eq!(detect_from_capture(&[], &[], &apps), None);
    }

    #[test]
    fn browser_capture_needs_a_meet_tab() {
        let apps = all_apps();
        let capturing = strings(&["chrome.exe"]);
        let meet = [WindowInfo::new("Google Chrome", "Meet - abc-defg-hij")];
        let other = [WindowInfo::new("Google Chrome", "YouTube")];
        assert_eq!(
            detect_from_capture(&capturing, &meet, &apps),
            Some(CallApp::Meet)
        );
        assert_eq!(detect_from_capture(&capturing, &other, &apps), None);
        // A Meet tab alone, without the browser on the mic, is not a call.
        assert_eq!(detect_from_capture(&[], &meet, &apps), None);
        // A Meet title in a non-browser app does not count.
        let fake = [WindowInfo::new("Notepad", "Meet - notes")];
        assert_eq!(detect_from_capture(&capturing, &fake, &apps), None);
    }

    #[test]
    fn disabled_apps_are_ignored() {
        let apps = MeetingAutoRecordApps {
            zoom: false,
            meet: false,
            ..MeetingAutoRecordApps::default()
        };
        assert_eq!(
            detect_from_capture(&strings(&["Zoom.exe"]), &[], &apps),
            None
        );
        // Another enabled app capturing at the same time still counts.
        assert_eq!(
            detect_from_capture(&strings(&["Zoom.exe", "ms-teams.exe"]), &[], &apps),
            Some(CallApp::Teams)
        );
        let meet = [WindowInfo::new("Google Chrome", "Meet - abc")];
        assert_eq!(
            detect_from_capture(&strings(&["chrome.exe"]), &meet, &apps),
            None
        );
        assert_eq!(detect_from_heuristics(&[], &meet, &apps), None);
        assert_eq!(
            detect_from_heuristics(&strings(&["CptHost"]), &[], &apps),
            None
        );
    }

    #[test]
    fn heuristics_use_in_call_processes_and_titles() {
        let apps = all_apps();
        assert_eq!(
            detect_from_heuristics(
                &strings(&["/Applications/zoom.us.app/x/CptHost"]),
                &[],
                &apps
            ),
            Some(CallApp::Zoom)
        );
        // The app merely running is not a call.
        let idle = [
            WindowInfo::new("zoom.us", "Zoom Workplace"),
            WindowInfo::new("Microsoft Teams", "Chat | Callum | Microsoft Teams"),
            WindowInfo::new("Slack", "general - Acme - Slack"),
        ];
        assert_eq!(
            detect_from_heuristics(&strings(&["zoom.us", "Slack"]), &idle, &apps),
            None
        );
        assert_eq!(
            detect_from_heuristics(&[], &[WindowInfo::new("zoom", "Zoom Meeting")], &apps),
            Some(CallApp::Zoom)
        );
        assert_eq!(
            detect_from_heuristics(
                &[],
                &[WindowInfo::new(
                    "Microsoft Teams",
                    "Meeting in General | Microsoft Teams"
                )],
                &apps
            ),
            Some(CallApp::Teams)
        );
        assert_eq!(
            detect_from_heuristics(
                &[],
                &[WindowInfo::new("Slack", "Huddle: #design - Acme - Slack")],
                &apps
            ),
            Some(CallApp::Slack)
        );
        assert_eq!(
            detect_from_heuristics(&[], &[WindowInfo::new("Webex", "Webex Meetings")], &apps),
            None
        );
        assert_eq!(
            detect_from_heuristics(
                &[],
                &[WindowInfo::new("Webex", "Weekly sync - Meeting")],
                &apps
            ),
            Some(CallApp::Webex)
        );
        assert_eq!(
            detect_from_heuristics(
                &[],
                &[WindowInfo::new(
                    "Firefox",
                    "Meet - abc-defg-hij — Mozilla Firefox"
                )],
                &apps
            ),
            Some(CallApp::Meet)
        );
    }

    #[test]
    fn tracker_reports_start_once_and_end_after_grace() {
        let mut t = CallTracker::new();
        assert_eq!(t.update(None, 0, 30), None);
        assert_eq!(
            t.update(Some(CallApp::Zoom), 5, 30),
            Some(CallEvent::Started(CallApp::Zoom))
        );
        assert_eq!(t.update(Some(CallApp::Zoom), 10, 30), None);
        assert_eq!(t.current(), Some(CallApp::Zoom));
        // Gaps shorter than the grace period are ignored...
        assert_eq!(t.update(None, 20, 30), None);
        assert_eq!(t.update(Some(CallApp::Zoom), 35, 30), None);
        assert_eq!(t.update(None, 60, 30), None);
        // ...and the call ends once it has been gone for the whole period.
        assert_eq!(
            t.update(None, 65, 30),
            Some(CallEvent::Ended(CallApp::Zoom))
        );
        assert_eq!(t.current(), None);
        assert_eq!(t.update(None, 70, 30), None);
    }

    #[test]
    fn tracker_keeps_the_first_app_and_can_reset() {
        let mut t = CallTracker::new();
        t.update(Some(CallApp::Teams), 0, 10);
        assert_eq!(t.update(Some(CallApp::Meet), 5, 10), None);
        assert_eq!(t.current(), Some(CallApp::Teams));
        t.reset();
        assert_eq!(t.current(), None);
        assert_eq!(
            t.update(Some(CallApp::Meet), 6, 10),
            Some(CallEvent::Started(CallApp::Meet))
        );
        // Zero grace ends on the first missed poll.
        assert_eq!(t.update(None, 7, 0), Some(CallEvent::Ended(CallApp::Meet)));
    }
}
