//! Best-effort detection of the frontmost (focused) application, used to pick
//! a per-app writing style. Self-contained so it can be merged with any other
//! frontmost-app helper later: the only API is [`frontmost_app`].
//!
//! - Windows: foreground window's process image and title (Win32).
//! - macOS: `lsappinfo` (no extra permission needed).
//! - Linux/X11: `xdotool` when installed. Wayland has no portable API, so
//!   detection returns `None` there and the style falls back to "Other".
//!
//! The result can contain window titles, which are user content: callers must
//! not log it.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontmostApp {
    /// Executable path, process name or bundle identifier.
    pub process: String,
    /// Window title, when available.
    pub title: Option<String>,
}

/// The frontmost application, or `None` when it cannot be determined.
pub fn frontmost_app() -> Option<FrontmostApp> {
    let app = detect()?;
    if app.process.trim().is_empty() && app.title.as_deref().is_none_or(|t| t.trim().is_empty()) {
        return None;
    }
    Some(app)
}

#[cfg(target_os = "windows")]
fn detect() -> Option<FrontmostApp> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    };

    // SAFETY: plain Win32 queries on the foreground window; every buffer is
    // owned here and sized explicitly, and the process handle is closed.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }

        let mut title_buf = [0u16; 512];
        let title_len = GetWindowTextW(hwnd, &mut title_buf);
        let title = if title_len > 0 {
            Some(String::from_utf16_lossy(&title_buf[..title_len as usize]))
        } else {
            None
        };

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32));
        let mut process = String::new();
        if pid != 0 {
            if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut buf = [0u16; 1024];
                let mut size = buf.len() as u32;
                if QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut size,
                )
                .is_ok()
                {
                    process = String::from_utf16_lossy(&buf[..size as usize]);
                }
                let _ = CloseHandle(handle);
            }
        }

        Some(FrontmostApp { process, title })
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Value of an `lsappinfo info -only <key>` line: `"Key"="value"`.
#[cfg(any(target_os = "macos", test))]
fn lsappinfo_value(output: &str) -> Option<String> {
    let (_, value) = output.split_once('=')?;
    let value = value.trim().trim_matches('"').trim();
    if value.is_empty() || value == "[ NULL ]" {
        None
    } else {
        Some(value.to_string())
    }
}

#[cfg(target_os = "macos")]
fn detect() -> Option<FrontmostApp> {
    let asn = run("lsappinfo", &["front"])?;
    let name = run("lsappinfo", &["info", "-only", "name", &asn]).and_then(|o| lsappinfo_value(&o));
    let bundle =
        run("lsappinfo", &["info", "-only", "bundleid", &asn]).and_then(|o| lsappinfo_value(&o));
    let process = match (bundle, name) {
        (Some(bundle), Some(name)) => format!("{} {}", bundle, name),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => return None,
    };
    Some(FrontmostApp {
        process,
        title: None,
    })
}

#[cfg(target_os = "linux")]
fn detect() -> Option<FrontmostApp> {
    if crate::utils::is_wayland() {
        return None;
    }
    let pid = run("xdotool", &["getactivewindow", "getwindowpid"])?;
    let pid: u32 = pid.parse().ok()?;
    let process = std::fs::read_to_string(format!("/proc/{}/comm", pid))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let title = run("xdotool", &["getactivewindow", "getwindowname"]);
    Some(FrontmostApp { process, title })
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn detect() -> Option<FrontmostApp> {
    None
}

#[cfg(test)]
mod tests {
    use super::lsappinfo_value;

    #[test]
    fn parses_lsappinfo_output() {
        assert_eq!(
            lsappinfo_value("\"CFBundleIdentifier\"=\"com.tinyspeck.slackmacgap\""),
            Some("com.tinyspeck.slackmacgap".to_string())
        );
        assert_eq!(
            lsappinfo_value("\"LSDisplayName\"=\"Slack\""),
            Some("Slack".to_string())
        );
        assert_eq!(lsappinfo_value("\"CFBundleIdentifier\"=[ NULL ]"), None);
        assert_eq!(lsappinfo_value(""), None);
    }
}
