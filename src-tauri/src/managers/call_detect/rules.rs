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

/// How a call was recognised. Title-only evidence is the weakest (a title
/// can disappear while the call goes on), so it gets a longer grace period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidence {
    /// The app holds an active microphone capture session (Windows, macOS).
    Capture,
    /// A process that only runs during a call is running.
    Process,
    /// A window title looks like a call (macOS, Linux).
    Title,
}

/// A call seen in one poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Detection {
    pub app: CallApp,
    pub evidence: Evidence,
}

impl Detection {
    pub fn new(app: CallApp, evidence: Evidence) -> Self {
        Self { app, evidence }
    }
}

/// A top-level window: the process that owns it, that process's name, and
/// the window title.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub pid: u32,
    pub app_name: String,
    pub title: String,
}

impl WindowInfo {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(app_name: &str, title: &str) -> Self {
        Self {
            pid: 0,
            app_name: app_name.to_string(),
            title: title.to_string(),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn owned_by(pid: u32, app_name: &str, title: &str) -> Self {
        Self {
            pid,
            ..Self::new(app_name, title)
        }
    }
}

/// A process with an active microphone capture session (Windows, macOS), with its
/// parent so a browser's audio helper process can be traced back to the
/// browser process that owns the tabs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureProcess {
    pub pid: u32,
    pub name: String,
    pub parent_pid: u32,
    pub parent_name: String,
}

impl CaptureProcess {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(pid: u32, name: &str) -> Self {
        Self {
            pid,
            name: name.to_string(),
            ..Self::default()
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn with_parent(mut self, parent_pid: u32, parent_name: &str) -> Self {
        self.parent_pid = parent_pid;
        self.parent_name = parent_name.to_string();
        self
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

/// The meeting app a running process belongs to, also looking at the
/// `.app` bundle in a macOS executable path
/// (`/Applications/Slack.app/Contents/MacOS/Slack`).
pub fn app_for_running_process(path: &str) -> Option<CallApp> {
    native_app_for_process(path).or_else(|| {
        path.split(['/', '\\'])
            .filter(|part| part.to_lowercase().ends_with(".app"))
            .find_map(native_app_for_process)
    })
}

/// True for web browsers (Google Meet runs in one).
pub fn is_browser(name: &str) -> bool {
    matches!(
        normalise_process_name(name).as_str(),
        "chrome"
            | "google chrome"
            | "google-chrome"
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

/// True when `s` starts with a Meet meeting code (`abc-defg-hij`) that is
/// not followed by more letters or digits.
fn starts_with_meet_code(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 12 {
        return false;
    }
    let letters = |range: std::ops::Range<usize>| b[range].iter().all(u8::is_ascii_lowercase);
    letters(0..3)
        && b[3] == b'-'
        && letters(4..8)
        && b[8] == b'-'
        && letters(9..12)
        && s[12..].chars().next().is_none_or(|c| !c.is_alphanumeric())
}

/// A browser tab title for a Google Meet call: `Meet - abc-defg-hij`,
/// anywhere in the window title. Only the meeting-code form counts; other
/// pages that mention Google Meet (the landing page, docs, search results)
/// do not.
pub fn is_meet_title(title: &str) -> bool {
    let t = title.to_lowercase();
    for sep in ["meet - ", "meet – ", "meet — "] {
        let mut from = 0;
        while let Some(i) = t[from..].find(sep) {
            let start = from + i;
            let word_start = t[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric());
            if word_start && starts_with_meet_code(&t[start + sep.len()..]) {
                return true;
            }
            from = start + sep.len();
        }
    }
    false
}

/// Teams window titles that only exist while a call or meeting is in
/// progress. Titles that merely mention a meeting (a chat called "Meeting
/// notes", the Calendar, the Calls history) do not count.
fn is_teams_call_title(title: &str) -> bool {
    let t = title.trim().to_lowercase();
    t.starts_with("meeting in ")
        || t.starts_with("call with ")
        || t.contains("call in progress")
        || t.contains("meeting compact view")
        || t.contains("call compact view")
}

/// Window-title evidence of a call in a desktop meeting app, for platforms
/// where the microphone's users cannot be listed.
pub fn title_indicates_call(app: CallApp, title: &str) -> bool {
    let lower = title.to_lowercase();
    let words = title_words(title);
    let has = |w: &str| words.iter().any(|x| x == w);
    match app {
        CallApp::Zoom => lower.contains("zoom meeting") || lower.contains("zoom webinar"),
        CallApp::Teams => is_teams_call_title(title),
        CallApp::Slack => has("huddle"),
        CallApp::Webex => has("meeting") && !lower.trim().eq_ignore_ascii_case("webex meetings"),
        // A browser tab title alone is not trusted as a call.
        CallApp::Meet => false,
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

/// Processes whose windows may show the Meet tab of a browser that is
/// capturing the microphone: the capturing browser process itself and, when
/// the capture runs in a helper of the same browser (Chromium's audio
/// service), the helper's parent.
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub fn meet_window_owners(capturing: &[CaptureProcess]) -> Vec<u32> {
    let mut pids = Vec::new();
    for p in capturing.iter().filter(|p| is_browser(&p.name)) {
        pids.push(p.pid);
        if p.parent_pid != 0
            && normalise_process_name(&p.parent_name) == normalise_process_name(&p.name)
        {
            pids.push(p.parent_pid);
        }
    }
    pids
}

/// Detect a call from the processes that are capturing the microphone
/// (Windows: active WASAPI capture sessions; macOS: Core Audio process
/// objects running input). A browser capturing the
/// microphone counts as Google Meet only while a window of that same
/// browser process shows a Meet meeting-code title.
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub fn detect_from_capture(
    capturing: &[CaptureProcess],
    windows: &[WindowInfo],
    apps: &MeetingAutoRecordApps,
) -> Option<Detection> {
    for process in capturing {
        if let Some(app) = native_app_for_process(&process.name) {
            if app.is_enabled(apps) {
                return Some(Detection::new(app, Evidence::Capture));
            }
        }
    }
    if apps.meet {
        let owners = meet_window_owners(capturing);
        if windows
            .iter()
            .any(|w| owners.contains(&w.pid) && is_meet_title(&w.title))
        {
            return Some(Detection::new(CallApp::Meet, Evidence::Capture));
        }
    }
    None
}

/// Whether the capture sessions still show the call `app` in progress, even
/// if nothing would start a call now: for Meet, a browser still holding the
/// microphone after the user switched to another tab.
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub fn capture_keeps_alive(app: CallApp, capturing: &[CaptureProcess]) -> bool {
    capturing.iter().any(|p| match app {
        CallApp::Meet => is_browser(&p.name),
        other => native_app_for_process(&p.name) == Some(other),
    })
}

/// True when a running process belongs to an enabled desktop meeting app, so
/// window titles are worth reading (macOS, Linux).
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn title_candidate_running(processes: &[String], apps: &MeetingAutoRecordApps) -> bool {
    processes.iter().any(|p| {
        app_for_running_process(p).is_some_and(|app| app != CallApp::Meet && app.is_enabled(apps))
    })
}

/// True when a window of this app could show a call title, so its title is
/// worth reading (macOS, Linux).
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn wants_title(app_name: &str, apps: &MeetingAutoRecordApps) -> bool {
    native_app_for_process(app_name).is_some_and(|app| app != CallApp::Meet && app.is_enabled(apps))
}

/// Detect a call from running processes and window titles (Linux, and
/// macOS as a fallback), where the apps using the microphone are not
/// available. Google Meet is
/// not detected here: a browser tab title alone cannot tell a call from a
/// tab left open, and switching tabs would end the call.
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn detect_from_heuristics(
    processes: &[String],
    windows: &[WindowInfo],
    apps: &MeetingAutoRecordApps,
) -> Option<Detection> {
    for process in processes {
        if let Some(app) = in_call_process(process) {
            if app.is_enabled(apps) {
                return Some(Detection::new(app, Evidence::Process));
            }
        }
    }
    for window in windows {
        if let Some(app) = native_app_for_process(&window.app_name) {
            if app.is_enabled(apps) && title_indicates_call(app, &window.title) {
                return Some(Detection::new(app, Evidence::Title));
            }
        }
    }
    None
}

/// Shortest grace period for a call seen only through a window title: the
/// title can vanish (window minimised, view changed) while the call goes on.
pub const TITLE_GRACE_MIN_SECS: u64 = 180;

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
    title_only: bool,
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
        self.title_only = false;
    }

    /// Feed one poll. `detected` is what would start a call; `keep_alive`
    /// says the call in progress is still running even though nothing was
    /// detected (e.g. its browser still holds the microphone). `now_secs` is
    /// a monotonic clock in seconds.
    pub fn update(
        &mut self,
        detected: Option<Detection>,
        keep_alive: bool,
        now_secs: u64,
        grace_secs: u64,
    ) -> Option<CallEvent> {
        match (self.current, detected) {
            (None, Some(d)) => {
                self.current = Some(d.app);
                self.last_seen_secs = now_secs;
                self.title_only = d.evidence == Evidence::Title;
                Some(CallEvent::Started(d.app))
            }
            (Some(_), Some(d)) => {
                self.last_seen_secs = now_secs;
                self.title_only = d.evidence == Evidence::Title;
                None
            }
            (Some(_), None) if keep_alive => {
                self.last_seen_secs = now_secs;
                None
            }
            (Some(app), None) => {
                let grace = if self.title_only {
                    grace_secs.max(TITLE_GRACE_MIN_SECS)
                } else {
                    grace_secs
                };
                if now_secs.saturating_sub(self.last_seen_secs) >= grace {
                    self.reset();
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

    fn capture(names: &[&str]) -> Vec<CaptureProcess> {
        names
            .iter()
            .enumerate()
            .map(|(i, n)| CaptureProcess::new(100 + i as u32, n))
            .collect()
    }

    fn app_of(d: Option<Detection>) -> Option<CallApp> {
        d.map(|d| d.app)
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
    fn running_processes_include_macos_bundles() {
        assert_eq!(
            app_for_running_process("/Applications/Slack.app/Contents/MacOS/Slack"),
            Some(CallApp::Slack)
        );
        assert_eq!(
            app_for_running_process(
                "/Applications/Microsoft Teams.app/Contents/MacOS/Helper (Renderer)"
            ),
            Some(CallApp::Teams)
        );
        assert_eq!(app_for_running_process("/usr/bin/bash"), None);
    }

    #[test]
    fn browsers_include_linux_x11_classes() {
        assert!(is_browser(r"C:\Program Files\Google\Chrome\chrome.exe"));
        assert!(is_browser("Microsoft Edge"));
        assert!(is_browser("firefox"));
        // WM_CLASS of Google Chrome on Linux X11.
        assert!(is_browser("Google-chrome"));
        assert!(is_browser("google-chrome"));
        assert!(!is_browser("ms-teams.exe"));
    }

    #[test]
    fn meet_titles_need_a_meeting_code() {
        assert!(is_meet_title("Meet - abc-defg-hij"));
        assert!(is_meet_title("Meet - abc-defg-hij - Google Chrome"));
        assert!(is_meet_title("Meet – abc-defg-hij — Mozilla Firefox"));
        assert!(is_meet_title("(1) Meet - xyz-abcd-efg"));
        // Merely naming Google Meet is not a call.
        assert!(!is_meet_title("Google Meet"));
        assert!(!is_meet_title("Weekly sync - Google Meet"));
        assert!(!is_meet_title("Meet – Weekly sync - Google Chrome"));
        assert!(!is_meet_title("How to use Google Meet - Google Search"));
        assert!(!is_meet_title("meet.google.com - Google Chrome"));
        // Code shape is exact.
        assert!(!is_meet_title("Meet - abc-defg-hijk"));
        assert!(!is_meet_title("Meet - ab-defg-hij"));
        assert!(!is_meet_title("Meet - abc-def-hij"));
        assert!(!is_meet_title("Remeet - abc-defg-hij"));
        assert!(!is_meet_title("Meeting notes - Google Docs"));
        assert!(!is_meet_title("Inbox - Gmail"));
    }

    #[test]
    fn windows_capture_sessions_map_to_apps() {
        let apps = all_apps();
        let d = detect_from_capture(&capture(&[r"C:\x\Zoom.exe"]), &[], &apps);
        assert_eq!(d, Some(Detection::new(CallApp::Zoom, Evidence::Capture)));
        assert_eq!(
            app_of(detect_from_capture(&capture(&["slack.exe"]), &[], &apps)),
            Some(CallApp::Slack)
        );
        // Something unrelated recording the mic is not a call.
        assert_eq!(
            detect_from_capture(&capture(&["obs64.exe"]), &[], &apps),
            None
        );
        assert_eq!(detect_from_capture(&[], &[], &apps), None);
    }

    #[test]
    fn browser_capture_needs_a_meet_tab_in_that_browser() {
        let apps = all_apps();
        let chrome = [CaptureProcess::new(10, "chrome.exe")];
        let meet = [WindowInfo::owned_by(
            10,
            "chrome.exe",
            "Meet - abc-defg-hij",
        )];
        assert_eq!(
            app_of(detect_from_capture(&chrome, &meet, &apps)),
            Some(CallApp::Meet)
        );
        let other = [WindowInfo::owned_by(10, "chrome.exe", "YouTube")];
        assert_eq!(detect_from_capture(&chrome, &other, &apps), None);
        // A Meet tab alone, without the browser on the mic, is not a call.
        assert_eq!(detect_from_capture(&[], &meet, &apps), None);
        // A Meet tab in another browser process does not count...
        let edge_meet = [WindowInfo::owned_by(
            20,
            "msedge.exe",
            "Meet - abc-defg-hij",
        )];
        assert_eq!(detect_from_capture(&chrome, &edge_meet, &apps), None);
        // ...nor does a Meet-like title in a non-browser app.
        let fake = [WindowInfo::owned_by(
            30,
            "notepad.exe",
            "Meet - abc-defg-hij",
        )];
        assert_eq!(detect_from_capture(&chrome, &fake, &apps), None);
        // A page that only mentions Google Meet does not count.
        let landing = [WindowInfo::owned_by(10, "chrome.exe", "Google Meet")];
        assert_eq!(detect_from_capture(&chrome, &landing, &apps), None);
    }

    #[test]
    fn browser_audio_helper_maps_to_its_parent_browser() {
        let apps = all_apps();
        // Chromium captures in an audio-service helper; the tabs belong to
        // the parent browser process.
        let helper = [CaptureProcess::new(11, "chrome.exe").with_parent(10, "chrome.exe")];
        let meet = [WindowInfo::owned_by(
            10,
            "chrome.exe",
            "Meet - abc-defg-hij",
        )];
        assert_eq!(
            app_of(detect_from_capture(&helper, &meet, &apps)),
            Some(CallApp::Meet)
        );
        assert_eq!(meet_window_owners(&helper), vec![11, 10]);
        // A parent that is not the same browser is not trusted.
        let odd = [CaptureProcess::new(11, "chrome.exe").with_parent(10, "explorer.exe")];
        assert_eq!(meet_window_owners(&odd), vec![11]);
    }

    #[test]
    fn capture_keeps_a_call_alive() {
        let chrome = capture(&["chrome.exe"]);
        assert!(capture_keeps_alive(CallApp::Meet, &chrome));
        assert!(!capture_keeps_alive(
            CallApp::Meet,
            &capture(&["obs64.exe"])
        ));
        assert!(capture_keeps_alive(CallApp::Zoom, &capture(&["Zoom.exe"])));
        assert!(!capture_keeps_alive(CallApp::Zoom, &chrome));
        assert!(!capture_keeps_alive(CallApp::Teams, &[]));
    }

    #[test]
    fn disabled_apps_are_ignored() {
        let apps = MeetingAutoRecordApps {
            zoom: false,
            meet: false,
            ..MeetingAutoRecordApps::default()
        };
        assert_eq!(
            detect_from_capture(&capture(&["Zoom.exe"]), &[], &apps),
            None
        );
        // Another enabled app capturing at the same time still counts.
        assert_eq!(
            app_of(detect_from_capture(
                &capture(&["Zoom.exe", "ms-teams.exe"]),
                &[],
                &apps
            )),
            Some(CallApp::Teams)
        );
        let meet = [WindowInfo::owned_by(
            100,
            "chrome.exe",
            "Meet - abc-defg-hij",
        )];
        assert_eq!(
            detect_from_capture(&capture(&["chrome.exe"]), &meet, &apps),
            None
        );
        assert_eq!(
            detect_from_heuristics(&strings(&["CptHost"]), &[], &apps),
            None
        );
        assert!(!title_candidate_running(&strings(&["zoom.us"]), &apps));
        assert!(!wants_title("zoom.us", &apps));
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
            Some(Detection::new(CallApp::Zoom, Evidence::Process))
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
            Some(Detection::new(CallApp::Zoom, Evidence::Title))
        );
        assert_eq!(
            app_of(detect_from_heuristics(
                &[],
                &[WindowInfo::new("Slack", "Huddle: #design - Acme - Slack")],
                &apps
            )),
            Some(CallApp::Slack)
        );
        assert_eq!(
            detect_from_heuristics(&[], &[WindowInfo::new("Webex", "Webex Meetings")], &apps),
            None
        );
        assert_eq!(
            app_of(detect_from_heuristics(
                &[],
                &[WindowInfo::new("Webex", "Weekly sync - Meeting")],
                &apps
            )),
            Some(CallApp::Webex)
        );
    }

    #[test]
    fn heuristics_never_detect_meet_from_titles() {
        let apps = all_apps();
        let windows = [
            WindowInfo::new("Firefox", "Meet - abc-defg-hij — Mozilla Firefox"),
            WindowInfo::new("Google-chrome", "Meet - abc-defg-hij - Google Chrome"),
            WindowInfo::new("", "Weekly sync - Google Meet"),
        ];
        assert_eq!(
            detect_from_heuristics(&strings(&["firefox"]), &windows, &apps),
            None
        );
    }

    #[test]
    fn teams_needs_an_in_call_title() {
        let apps = all_apps();
        let teams = |title: &str| {
            app_of(detect_from_heuristics(
                &[],
                &[WindowInfo::new("Microsoft Teams", title)],
                &apps,
            ))
        };
        for title in [
            "Meeting in General | Microsoft Teams",
            "Call with Jane Doe | Microsoft Teams",
            "Microsoft Teams Call in progress",
            "Meeting compact view | Microsoft Teams",
            "Call compact view | Microsoft Teams",
        ] {
            assert_eq!(teams(title), Some(CallApp::Teams), "{title}");
        }
        for title in [
            "Chat | Weekly meeting notes | Microsoft Teams",
            "Calendar | Meetings | Microsoft Teams",
            "Calls | Call history | Microsoft Teams",
            "Chat | Callum | Microsoft Teams",
            "Activity | Microsoft Teams",
            "Team call planning | General | Microsoft Teams",
        ] {
            assert_eq!(teams(title), None, "{title}");
        }
    }

    #[test]
    fn title_reading_is_limited_to_running_candidates() {
        let apps = all_apps();
        assert!(title_candidate_running(
            &strings(&["/Applications/Slack.app/Contents/MacOS/Slack"]),
            &apps
        ));
        assert!(title_candidate_running(
            &strings(&["teams-for-linux"]),
            &apps
        ));
        assert!(!title_candidate_running(
            &strings(&["firefox", "bash", "Finder"]),
            &apps
        ));
        assert!(wants_title("Microsoft Teams", &apps));
        assert!(!wants_title("Google-chrome", &apps));
    }

    #[test]
    fn tracker_reports_start_once_and_end_after_grace() {
        let zoom = Some(Detection::new(CallApp::Zoom, Evidence::Capture));
        let mut t = CallTracker::new();
        assert_eq!(t.update(None, false, 0, 30), None);
        assert_eq!(
            t.update(zoom, false, 5, 30),
            Some(CallEvent::Started(CallApp::Zoom))
        );
        assert_eq!(t.update(zoom, false, 10, 30), None);
        assert_eq!(t.current(), Some(CallApp::Zoom));
        // Gaps shorter than the grace period are ignored...
        assert_eq!(t.update(None, false, 20, 30), None);
        assert_eq!(t.update(zoom, false, 35, 30), None);
        assert_eq!(t.update(None, false, 60, 30), None);
        // ...and the call ends once it has been gone for the whole period.
        assert_eq!(
            t.update(None, false, 65, 30),
            Some(CallEvent::Ended(CallApp::Zoom))
        );
        assert_eq!(t.current(), None);
        assert_eq!(t.update(None, false, 70, 30), None);
    }

    #[test]
    fn keep_alive_holds_a_call_after_its_title_is_gone() {
        let meet = Some(Detection::new(CallApp::Meet, Evidence::Capture));
        let mut t = CallTracker::new();
        assert_eq!(
            t.update(meet, false, 0, 30),
            Some(CallEvent::Started(CallApp::Meet))
        );
        // The user switched tabs but the browser still holds the mic.
        for now in [10, 40, 80, 200] {
            assert_eq!(t.update(None, true, now, 30), None);
        }
        assert_eq!(t.current(), Some(CallApp::Meet));
        // Keep-alive alone never starts a call.
        let mut idle = CallTracker::new();
        assert_eq!(idle.update(None, true, 0, 30), None);
        assert_eq!(idle.current(), None);
        // Once the mic is released the normal grace applies.
        assert_eq!(t.update(None, false, 220, 30), None);
        assert_eq!(
            t.update(None, false, 230, 30),
            Some(CallEvent::Ended(CallApp::Meet))
        );
    }

    #[test]
    fn title_only_calls_get_a_longer_grace() {
        let teams = Some(Detection::new(CallApp::Teams, Evidence::Title));
        let mut t = CallTracker::new();
        t.update(teams, false, 0, 30);
        assert_eq!(t.update(None, false, 60, 30), None);
        assert_eq!(t.update(None, false, TITLE_GRACE_MIN_SECS - 1, 30), None);
        assert_eq!(
            t.update(None, false, TITLE_GRACE_MIN_SECS, 30),
            Some(CallEvent::Ended(CallApp::Teams))
        );
        // A longer user grace still wins.
        t.update(teams, false, 1000, 600);
        assert_eq!(t.update(None, false, 1000 + 599, 600), None);
        // Stronger evidence later in the call uses the normal grace.
        let mut t = CallTracker::new();
        t.update(teams, false, 0, 30);
        t.update(
            Some(Detection::new(CallApp::Teams, Evidence::Process)),
            false,
            5,
            30,
        );
        assert_eq!(
            t.update(None, false, 35, 30),
            Some(CallEvent::Ended(CallApp::Teams))
        );
    }

    #[test]
    fn tracker_keeps_the_first_app_and_can_reset() {
        let teams = Some(Detection::new(CallApp::Teams, Evidence::Capture));
        let meet = Some(Detection::new(CallApp::Meet, Evidence::Capture));
        let mut t = CallTracker::new();
        t.update(teams, false, 0, 10);
        assert_eq!(t.update(meet, false, 5, 10), None);
        assert_eq!(t.current(), Some(CallApp::Teams));
        t.reset();
        assert_eq!(t.current(), None);
        assert_eq!(
            t.update(meet, false, 6, 10),
            Some(CallEvent::Started(CallApp::Meet))
        );
        // Zero grace ends on the first missed poll.
        assert_eq!(
            t.update(None, false, 7, 0),
            Some(CallEvent::Ended(CallApp::Meet))
        );
    }
}
