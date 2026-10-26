//! App-owned recording file names and paths.
//!
//! History rows store only a file *name*; the directory is always the app's
//! own recordings directory. A name read from the database or received from
//! the webview is validated before it is joined, so a tampered database row or
//! IPC argument cannot point playback or deletion outside that directory.

use std::path::{Component, Path, PathBuf};

const MAX_NAME_LEN: usize = 128;

/// A single, plain `.wav` file name: ASCII letters, digits, `-`, `_` and `.`,
/// no leading dot, no separators, no `..`.
pub fn is_valid_recording_name(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_NAME_LEN || name.starts_with('.') {
        return false;
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return false;
    }
    if !name.to_ascii_lowercase().ends_with(".wav") || name.contains("..") {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(c)), None) if c == name
    )
}

/// Names the app itself writes (`typist-<unix-seconds>.wav`, plus the
/// upstream Handy form `handy-<unix-seconds>.wav` for migrated data). Only
/// these are candidates for orphan clean-up: a stray file the user dropped in
/// the folder is never deleted.
pub fn is_app_generated_recording_name(name: &str) -> bool {
    let stem = match name.strip_suffix(".wav") {
        Some(s) => s,
        None => return false,
    };
    let digits = stem
        .strip_prefix("typist-")
        .or_else(|| stem.strip_prefix("handy-"));
    matches!(digits, Some(d) if !d.is_empty() && d.len() <= 20 && d.chars().all(|c| c.is_ascii_digit()))
}

/// Join a validated name onto the recordings directory.
pub fn recording_path(recordings_dir: &Path, name: &str) -> Option<PathBuf> {
    if !is_valid_recording_name(name) {
        return None;
    }
    let path = recordings_dir.join(name);
    // Defence in depth: the joined path's parent must be exactly the
    // recordings directory.
    if path.parent() != Some(recordings_dir) {
        return None;
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_app_names() {
        for n in ["typist-1700000000.wav", "handy-1.wav", "my_clip-2.WAV"] {
            assert!(is_valid_recording_name(n), "{n}");
        }
        assert!(is_app_generated_recording_name("typist-1700000000.wav"));
        assert!(is_app_generated_recording_name("handy-42.wav"));
    }

    #[test]
    fn rejects_traversal_and_foreign_names() {
        for n in [
            "",
            "../settings_store.json",
            "..\\history.db",
            "../../etc/passwd.wav",
            "/etc/passwd.wav",
            "C:\\Windows\\x.wav",
            "sub/dir.wav",
            ".hidden.wav",
            "a..b.wav",
            "history.db",
            "x.wav\0",
            "clip.wav.exe",
            "%2e%2e.wav",
        ] {
            assert!(!is_valid_recording_name(n), "{n:?}");
            assert!(
                recording_path(Path::new("/data/recordings"), n).is_none(),
                "{n:?}"
            );
        }
        for n in [
            "notes.wav",
            "typist-.wav",
            "typist-12a.wav",
            "typist-1.wav.bak",
        ] {
            assert!(!is_app_generated_recording_name(n), "{n}");
        }
    }

    #[test]
    fn recording_path_stays_in_dir() {
        let dir = Path::new("/data/recordings");
        assert_eq!(
            recording_path(dir, "typist-1.wav").unwrap(),
            PathBuf::from("/data/recordings/typist-1.wav")
        );
    }
}
