//! Scratchpad data model and its pure operations: notes, tabs, and the
//! per-note version history (snapshot on a pause in typing, keep the newest).

use serde::{Deserialize, Serialize};
use specta::Type;

/// Versions kept per note; older ones are pruned first.
pub const MAX_VERSIONS: usize = 50;

// One saved state of a note.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Type)]
pub struct ScratchpadVersion {
    pub id: String,
    pub content: String,
    pub created_at: i64,
}

// A Scratchpad tab.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Type)]
pub struct ScratchpadNote {
    pub id: String,
    pub title: String,
    pub content: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub versions: Vec<ScratchpadVersion>,
}

// Everything the Scratchpad window shows.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq, Type)]
pub struct ScratchpadData {
    pub notes: Vec<ScratchpadNote>,
    pub active_note_id: Option<String>,
}

impl ScratchpadNote {
    pub fn new(id: String, now: i64) -> Self {
        ScratchpadNote {
            id,
            title: String::new(),
            content: String::new(),
            created_at: now,
            updated_at: now,
            versions: Vec::new(),
        }
    }
}

/// A snapshot is worth keeping when the note has content and differs from
/// the newest saved version.
pub fn should_snapshot(versions: &[ScratchpadVersion], content: &str) -> bool {
    if content.trim().is_empty() {
        return false;
    }
    match versions.last() {
        Some(latest) => latest.content != content,
        None => true,
    }
}

/// Drop the oldest versions so at most `max` remain. Versions are stored
/// oldest first.
pub fn prune_versions(versions: &mut Vec<ScratchpadVersion>, max: usize) {
    if versions.len() > max {
        let excess = versions.len() - max;
        versions.drain(..excess);
    }
}

/// Record the note's current content as a version if it changed since the
/// last one. Returns whether a version was added.
pub fn snapshot(note: &mut ScratchpadNote, version_id: String, now: i64) -> bool {
    if !should_snapshot(&note.versions, &note.content) {
        return false;
    }
    note.versions.push(ScratchpadVersion {
        id: version_id,
        content: note.content.clone(),
        created_at: now,
    });
    prune_versions(&mut note.versions, MAX_VERSIONS);
    true
}

/// Restore a version's content. The current content is snapshotted first so
/// a restore can itself be undone. Returns false if the version is unknown.
pub fn restore(note: &mut ScratchpadNote, version_id: &str, backup_id: String, now: i64) -> bool {
    let found = note.versions.iter().find(|v| v.id == version_id);
    let Some(content) = found.map(|v| v.content.clone()) else {
        return false;
    };
    snapshot(note, backup_id, now);
    note.content = content;
    note.updated_at = now;
    true
}

/// Remove a note and pick the tab to show next: the one that took its place,
/// or the new last tab.
pub fn remove_note(data: &mut ScratchpadData, id: &str) -> bool {
    let Some(index) = data.notes.iter().position(|n| n.id == id) else {
        return false;
    };
    data.notes.remove(index);
    if data.active_note_id.as_deref() == Some(id) {
        let next = data.notes.get(index).or_else(|| data.notes.last());
        data.active_note_id = next.map(|n| n.id.clone());
    }
    true
}

/// Make sure there is a tab to show: create a first note when there are
/// none, and point the active tab at an existing note. Returns whether
/// anything changed.
pub fn ensure_active_note(data: &mut ScratchpadData, fallback_id: String, now: i64) -> bool {
    let mut changed = false;
    if data.notes.is_empty() {
        data.notes.push(ScratchpadNote::new(fallback_id, now));
        changed = true;
    }
    let active_exists = match &data.active_note_id {
        Some(id) => data.notes.iter().any(|n| &n.id == id),
        None => false,
    };
    if !active_exists {
        data.active_note_id = data.notes.first().map(|n| n.id.clone());
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(id: &str, content: &str) -> ScratchpadVersion {
        ScratchpadVersion {
            id: id.to_string(),
            content: content.to_string(),
            created_at: 0,
        }
    }

    fn note_with(content: &str) -> ScratchpadNote {
        let mut note = ScratchpadNote::new("n1".to_string(), 1);
        note.content = content.to_string();
        note
    }

    #[test]
    fn snapshots_skip_empty_and_unchanged_content() {
        assert!(!should_snapshot(&[], "   "));
        assert!(should_snapshot(&[], "hello"));
        let versions = vec![version("v1", "hello")];
        assert!(!should_snapshot(&versions, "hello"));
        assert!(should_snapshot(&versions, "hello world"));
    }

    #[test]
    fn pruning_keeps_the_newest_versions() {
        let mut versions: Vec<ScratchpadVersion> = (0..8)
            .map(|i| version(&format!("v{i}"), &format!("c{i}")))
            .collect();
        prune_versions(&mut versions, 3);
        let ids: Vec<&str> = versions.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, vec!["v5", "v6", "v7"]);
        prune_versions(&mut versions, 10);
        assert_eq!(versions.len(), 3);
        prune_versions(&mut versions, 0);
        assert!(versions.is_empty());
    }

    #[test]
    fn snapshot_adds_a_version_only_when_content_changed() {
        let mut note = note_with("draft");
        assert!(snapshot(&mut note, "v1".to_string(), 10));
        assert!(!snapshot(&mut note, "v2".to_string(), 11));
        note.content = "draft two".to_string();
        assert!(snapshot(&mut note, "v3".to_string(), 12));
        assert_eq!(note.versions.len(), 2);
        assert_eq!(note.versions[1].created_at, 12);
    }

    #[test]
    fn snapshot_history_is_capped() {
        let mut note = note_with("");
        for i in 0..(MAX_VERSIONS + 5) {
            note.content = format!("content {i}");
            snapshot(&mut note, format!("v{i}"), i as i64);
        }
        assert_eq!(note.versions.len(), MAX_VERSIONS);
        assert_eq!(note.versions[0].id, "v5");
    }

    #[test]
    fn restore_brings_back_content_and_keeps_the_current_one() {
        let mut note = note_with("first");
        snapshot(&mut note, "v1".to_string(), 1);
        note.content = "second".to_string();
        assert!(restore(&mut note, "v1", "v2".to_string(), 5));
        assert_eq!(note.content, "first");
        assert_eq!(note.updated_at, 5);
        let contents: Vec<&str> = note.versions.iter().map(|v| v.content.as_str()).collect();
        assert_eq!(contents, vec!["first", "second"]);
        assert!(!restore(&mut note, "missing", "v3".to_string(), 6));
    }

    #[test]
    fn there_is_always_an_active_note() {
        let mut data = ScratchpadData::default();
        assert!(ensure_active_note(&mut data, "first".to_string(), 3));
        assert_eq!(data.notes.len(), 1);
        assert_eq!(data.active_note_id.as_deref(), Some("first"));
        assert!(!ensure_active_note(&mut data, "unused".to_string(), 4));
        data.active_note_id = Some("gone".to_string());
        assert!(ensure_active_note(&mut data, "unused".to_string(), 5));
        assert_eq!(data.active_note_id.as_deref(), Some("first"));
        assert_eq!(data.notes.len(), 1);
    }

    #[test]
    fn removing_the_active_note_selects_a_neighbour() {
        let mut data = ScratchpadData::default();
        for id in ["a", "b", "c"] {
            data.notes.push(ScratchpadNote::new(id.to_string(), 0));
        }
        data.active_note_id = Some("b".to_string());
        assert!(remove_note(&mut data, "b"));
        assert_eq!(data.active_note_id.as_deref(), Some("c"));
        assert!(remove_note(&mut data, "c"));
        assert_eq!(data.active_note_id.as_deref(), Some("a"));
        assert!(!remove_note(&mut data, "missing"));
        assert!(remove_note(&mut data, "a"));
        assert_eq!(data.active_note_id, None);
    }
}
