//! Best-effort lookup of the application the user is dictating into.
//!
//! Only the application's display name is read (never window titles or
//! contents), and it is stored locally in history to power the Insights
//! "top apps" view. Every platform path fails soft: `None` means unknown.

/// Name of the frontmost application, if it can be determined.
pub fn frontmost_app_name() -> Option<String> {
    let name = platform_frontmost_app_name()?;
    clean_app_name(&name)
}

/// Trim, drop a trailing `.exe`/`.app`, and reject empty or absurd names.
fn clean_app_name(raw: &str) -> Option<String> {
    let mut name = raw.trim().trim_matches('"').trim();
    for suffix in [".exe", ".EXE", ".app"] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            name = stripped;
        }
    }
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 128 {
        return None;
    }
    Some(name.to_string())
}

#[cfg(target_os = "windows")]
fn platform_frontmost_app_name() -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32));
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.ok()?;
        let path = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        std::path::Path::new(&path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
    }
}

#[cfg(target_os = "macos")]
fn platform_frontmost_app_name() -> Option<String> {
    // `lsappinfo` ships with macOS and, unlike AppleScript via System
    // Events, needs no Automation permission.
    let front = run_command("lsappinfo", &["front"])?;
    let asn = front.trim();
    if asn.is_empty() {
        return None;
    }
    let info = run_command("lsappinfo", &["info", "-only", "name", asn])?;
    // Output looks like: "LSDisplayName"="Safari"
    let value = info.split('=').nth(1)?;
    Some(value.trim().trim_matches('"').to_string())
}

#[cfg(target_os = "linux")]
fn platform_frontmost_app_name() -> Option<String> {
    // X11 only (Wayland exposes no portable equivalent); requires `xprop`.
    let root = run_command("xprop", &["-root", "_NET_ACTIVE_WINDOW"])?;
    let window_id = root.split_whitespace().next_back()?.trim_end_matches(',');
    if !window_id.starts_with("0x") || window_id == "0x0" {
        return None;
    }
    let class = run_command("xprop", &["-id", window_id, "WM_CLASS"])?;
    // Output looks like: WM_CLASS(STRING) = "navigator", "firefox"
    let value = class.split('=').nth(1)?;
    let last = value.split(',').next_back()?;
    Some(last.trim().trim_matches('"').to_string())
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn platform_frontmost_app_name() -> Option<String> {
    None
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_command(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::clean_app_name;

    #[test]
    fn strips_executable_suffixes_and_quotes() {
        assert_eq!(clean_app_name("Code.exe").as_deref(), Some("Code"));
        assert_eq!(clean_app_name("\"Safari\"\n").as_deref(), Some("Safari"));
        assert_eq!(clean_app_name("Slack.app").as_deref(), Some("Slack"));
    }

    #[test]
    fn rejects_empty_names() {
        assert_eq!(clean_app_name("   "), None);
        assert_eq!(clean_app_name(".exe"), None);
    }
}
