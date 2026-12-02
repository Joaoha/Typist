//! Files captured during a meeting (screenshots), and the meeting's markdown
//! rendering that places them in the transcript.
//!
//! Each meeting keeps its files in `<app data>/meetings/<meeting id>/`. The
//! database stores only the file name, so moving the data directory (portable
//! installs) keeps working; [`MeetingAsset::file_path`] is resolved on read.

use super::types::{MeetingAsset, MeetingDetail, MeetingNote};
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

/// Migration that creates the meeting assets table. Appended to the history
/// DB's migration list after [`super::store::MEETINGS_MIGRATION`]; never edit
/// it once released.
pub const MEETING_ASSETS_MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS meeting_assets (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    meeting_id INTEGER NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    file_name TEXT NOT NULL,
    mime TEXT NOT NULL,
    caption TEXT,
    offset_ms INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_meeting_assets_meeting
    ON meeting_assets(meeting_id, offset_ms);
";

/// Migration that gives each asset a title, and lets a screenshot be
/// annotated without losing the original: `annotations` holds the drawing as
/// JSON (image pixel coordinates) and `rendered_file_name` names the
/// flattened image shown in its place. Appended to the history DB's migration
/// list after [`super::notes::MEETING_NOTES_MIGRATION`]; never edit it once
/// released.
pub const MEETING_ASSET_TITLE_MIGRATION: &str = "
ALTER TABLE meeting_assets ADD COLUMN title TEXT;
ALTER TABLE meeting_assets ADD COLUMN annotations TEXT;
ALTER TABLE meeting_assets ADD COLUMN rendered_file_name TEXT;
";

pub const KIND_SCREENSHOT: &str = "screenshot";
pub const MIME_PNG: &str = "image/png";

/// Longest caption kept, in characters.
pub const MAX_CAPTION_CHARS: usize = 500;

/// Longest title kept, in characters. A title is one short line.
pub const MAX_TITLE_CHARS: usize = 120;

/// An asset row before its absolute path is resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetRow {
    pub id: i64,
    pub meeting_id: i64,
    pub kind: String,
    /// The file as it was captured. Never rewritten.
    pub file_name: String,
    pub mime: String,
    pub title: Option<String>,
    pub caption: Option<String>,
    pub offset_ms: u64,
    pub created_at: i64,
    /// The flattened, annotated image, when the asset has annotations.
    pub rendered_file_name: Option<String>,
}

impl AssetRow {
    /// The file to show, export and send: the annotated image when there is
    /// one, else the original.
    pub fn display_file_name(&self) -> &str {
        self.rendered_file_name
            .as_deref()
            .unwrap_or(&self.file_name)
    }

    /// Every file this asset may have on disk: the original, the annotated
    /// image and the thumbnail.
    pub fn file_names(&self) -> Vec<String> {
        let mut names = vec![self.file_name.clone(), thumbnail_name(&self.file_name)];
        if let Some(rendered) = &self.rendered_file_name {
            names.push(rendered.clone());
        }
        names
    }

    pub fn into_asset(self, meetings_root: &Path) -> MeetingAsset {
        let file_path = asset_path(meetings_root, self.meeting_id, self.display_file_name())
            .unwrap_or_else(|| meeting_dir(meetings_root, self.meeting_id));
        MeetingAsset {
            id: self.id,
            meeting_id: self.meeting_id,
            kind: self.kind,
            file_path: file_path.to_string_lossy().to_string(),
            mime: self.mime,
            title: self.title,
            caption: self.caption,
            annotated: self.rendered_file_name.is_some(),
            offset_seconds: self.offset_ms as f64 / 1000.0,
            created_at: self.created_at,
        }
    }
}

/// `<meetings root>/<meeting id>`.
pub fn meeting_dir(meetings_root: &Path, meeting_id: i64) -> PathBuf {
    meetings_root.join(meeting_id.to_string())
}

/// True for a bare file name: no separators, no `..`, not empty.
pub fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && Path::new(name).file_name().and_then(|n| n.to_str()) == Some(name)
}

/// Path of an asset file inside its meeting directory, refusing anything
/// that is not a bare file name.
pub fn asset_path(meetings_root: &Path, meeting_id: i64, file_name: &str) -> Option<PathBuf> {
    is_plain_file_name(file_name).then(|| meeting_dir(meetings_root, meeting_id).join(file_name))
}

/// File name of the thumbnail stored beside an asset file.
pub fn thumbnail_name(file_name: &str) -> String {
    match file_name.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}.thumb.{ext}"),
        None => format!("{file_name}.thumb"),
    }
}

/// File name of the annotated image stored beside an asset file. `stamp`
/// makes each save a new file, so a viewer never shows a stale one.
pub fn annotated_name(file_name: &str, stamp: i64) -> String {
    match file_name.rsplit_once('.') {
        Some((stem, _)) => format!("{stem}.annotated-{stamp}.png"),
        None => format!("{file_name}.annotated-{stamp}.png"),
    }
}

/// Remove every file of an asset from its meeting directory. Files that are
/// already gone are ignored; other failures are returned with their path.
pub fn remove_row_files(meetings_root: &Path, row: &AssetRow) -> Vec<(PathBuf, std::io::Error)> {
    let mut failures = Vec::new();
    for name in row.file_names() {
        let Some(path) = asset_path(meetings_root, row.meeting_id, &name) else {
            continue;
        };
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => failures.push((path, e)),
        }
    }
    failures
}

/// File name for a screenshot taken `offset_ms` into a meeting.
pub fn screenshot_file_name(offset_ms: u64, created_at_ms: i64) -> String {
    format!("screenshot-{offset_ms:010}-{created_at_ms}.png")
}

/// Trim a caption; blank captions become `None` and long ones are cut.
pub fn normalise_caption(caption: Option<&str>) -> Option<String> {
    let trimmed = caption?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(MAX_CAPTION_CHARS).collect())
}

/// A title on one line: whitespace runs (line breaks included) become one
/// space; blank titles become `None` and long ones are cut.
pub fn normalise_title(title: Option<&str>) -> Option<String> {
    let flat = title?.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.is_empty() {
        return None;
    }
    let cut: String = flat.chars().take(MAX_TITLE_CHARS).collect();
    Some(cut.trim_end().to_string())
}

/// What a screenshot is called in a transcript: `Title: caption`, or
/// whichever of the two it has, on one line. `None` when it has neither.
pub fn asset_label(title: Option<&str>, caption: Option<&str>) -> Option<String> {
    let flat = |text: Option<&str>| {
        let line = text?.split_whitespace().collect::<Vec<_>>().join(" ");
        (!line.is_empty()).then_some(line)
    };
    match (flat(title), flat(caption)) {
        (Some(title), Some(caption)) => Some(format!("{title}: {caption}")),
        (Some(only), None) | (None, Some(only)) => Some(only),
        (None, None) => None,
    }
}

fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn to_u64(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

/// A new asset row, before it has an id.
#[derive(Clone, Copy, Debug)]
pub struct NewAsset<'a> {
    pub meeting_id: i64,
    pub kind: &'a str,
    pub file_name: &'a str,
    pub mime: &'a str,
    pub title: Option<&'a str>,
    pub caption: Option<&'a str>,
    pub offset_ms: u64,
    pub created_at: i64,
}

pub fn insert_asset(conn: &Connection, new: NewAsset<'_>) -> Result<AssetRow> {
    if !is_plain_file_name(new.file_name) {
        return Err(anyhow!("Invalid asset file name"));
    }
    let title = normalise_title(new.title);
    let caption = normalise_caption(new.caption);
    conn.execute(
        "INSERT INTO meeting_assets
            (meeting_id, kind, file_name, mime, title, caption, offset_ms, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            new.meeting_id,
            new.kind,
            new.file_name,
            new.mime,
            title,
            caption,
            to_i64(new.offset_ms),
            new.created_at
        ],
    )?;
    Ok(AssetRow {
        id: conn.last_insert_rowid(),
        meeting_id: new.meeting_id,
        kind: new.kind.to_string(),
        file_name: new.file_name.to_string(),
        mime: new.mime.to_string(),
        title,
        caption,
        offset_ms: new.offset_ms,
        created_at: new.created_at,
        rendered_file_name: None,
    })
}

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssetRow> {
    Ok(AssetRow {
        id: row.get(0)?,
        meeting_id: row.get(1)?,
        kind: row.get(2)?,
        file_name: row.get(3)?,
        mime: row.get(4)?,
        title: row.get(8)?,
        caption: row.get(5)?,
        offset_ms: to_u64(row.get(6)?),
        created_at: row.get(7)?,
        rendered_file_name: row.get(9)?,
    })
}

// The annotations are left out: they can be large and only the editor
// reads them (see `get_annotations`).
const SELECT_COLUMNS: &str =
    "SELECT id, meeting_id, kind, file_name, mime, caption, offset_ms, created_at,
            title, rendered_file_name
     FROM meeting_assets";

/// Assets of a meeting in time order.
pub fn list_assets(conn: &Connection, meeting_id: i64) -> Result<Vec<AssetRow>> {
    let mut stmt = conn.prepare(&format!(
        "{SELECT_COLUMNS} WHERE meeting_id = ?1 ORDER BY offset_ms, id"
    ))?;
    let rows = stmt.query_map(params![meeting_id], map_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_asset(conn: &Connection, asset_id: i64) -> Result<Option<AssetRow>> {
    Ok(conn
        .query_row(
            &format!("{SELECT_COLUMNS} WHERE id = ?1"),
            params![asset_id],
            map_row,
        )
        .optional()?)
}

pub fn set_caption(conn: &Connection, asset_id: i64, caption: Option<&str>) -> Result<()> {
    let caption = normalise_caption(caption);
    let updated = conn.execute(
        "UPDATE meeting_assets SET caption = ?2 WHERE id = ?1",
        params![asset_id, caption],
    )?;
    if updated == 0 {
        return Err(anyhow!("Meeting asset {} not found", asset_id));
    }
    Ok(())
}

pub fn set_title(conn: &Connection, asset_id: i64, title: Option<&str>) -> Result<()> {
    let title = normalise_title(title);
    let updated = conn.execute(
        "UPDATE meeting_assets SET title = ?2 WHERE id = ?1",
        params![asset_id, title],
    )?;
    if updated == 0 {
        return Err(anyhow!("Meeting asset {} not found", asset_id));
    }
    Ok(())
}

/// The stored annotations of an asset (JSON), if it has any.
pub fn get_annotations(conn: &Connection, asset_id: i64) -> Result<Option<String>> {
    let found = conn
        .query_row(
            "SELECT annotations FROM meeting_assets WHERE id = ?1",
            params![asset_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?;
    Ok(found.flatten())
}

/// What the screenshot editor saves in one step.
#[derive(Clone, Copy, Debug)]
pub struct AssetEdit<'a> {
    pub title: Option<&'a str>,
    pub caption: Option<&'a str>,
    /// Annotations as JSON, with the flattened image they were rendered to.
    /// Both `None` when the screenshot has no annotations.
    pub annotations: Option<&'a str>,
    pub rendered_file_name: Option<&'a str>,
}

/// Store an editor save and return the updated row.
pub fn apply_edit(conn: &Connection, asset_id: i64, edit: AssetEdit<'_>) -> Result<AssetRow> {
    if edit.annotations.is_some() != edit.rendered_file_name.is_some() {
        return Err(anyhow!(
            "Annotations and the annotated image must be saved together"
        ));
    }
    if edit
        .rendered_file_name
        .is_some_and(|name| !is_plain_file_name(name))
    {
        return Err(anyhow!("Invalid asset file name"));
    }
    let updated = conn.execute(
        "UPDATE meeting_assets
         SET title = ?2, caption = ?3, annotations = ?4, rendered_file_name = ?5
         WHERE id = ?1",
        params![
            asset_id,
            normalise_title(edit.title),
            normalise_caption(edit.caption),
            edit.annotations,
            edit.rendered_file_name
        ],
    )?;
    if updated == 0 {
        return Err(anyhow!("Meeting asset {} not found", asset_id));
    }
    get_asset(conn, asset_id)?.ok_or_else(|| anyhow!("Meeting asset {} not found", asset_id))
}

/// Delete one asset row and return it (so the caller can remove its files).
pub fn delete_asset(conn: &Connection, asset_id: i64) -> Result<Option<AssetRow>> {
    let row = get_asset(conn, asset_id)?;
    if row.is_some() {
        conn.execute(
            "DELETE FROM meeting_assets WHERE id = ?1",
            params![asset_id],
        )?;
    }
    Ok(row)
}

/// Clock label for an offset: `m:ss`, or `h:mm:ss` from an hour on (the same
/// format the meeting UI uses).
pub fn format_offset(offset_ms: u64) -> String {
    let secs = offset_ms / 1000;
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Make text safe inside markdown image alt text (`![...]`).
fn escape_alt(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

/// Label that marks a typed note in a meeting's markdown.
pub const NOTE_LABEL: &str = "User note";

/// A speaker's name leading a transcript line: `**Priya Shah:** `. The name
/// is kept on one line and loses `*`, so it cannot break the bold markers.
pub fn speaker_markdown(name: &str) -> String {
    let name = name
        .replace('*', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() {
        String::new()
    } else {
        format!("**{name}:** ")
    }
}

/// A typed note as a markdown blockquote, marked as the user's note so it is
/// never mistaken for speech: `> **[1:05] User note:** text`. Every line of
/// the note stays inside the quote.
pub fn note_markdown(offset_label: &str, text: &str) -> String {
    let mut out = format!("> **[{offset_label}] {NOTE_LABEL}:**");
    for (i, line) in text.trim().lines().enumerate() {
        let line = line.trim_end();
        if i == 0 {
            out.push(' ');
        } else if line.is_empty() {
            out.push_str("\n>");
        } else {
            out.push_str("\n> ");
        }
        out.push_str(line);
    }
    out
}

/// Render a meeting as markdown: title, date and duration, the summary, then
/// the transcript with each note and asset placed at its time offset.
///
/// `image_link` returns the link target for an asset (a relative path for a
/// folder export, `typist-image:<ref>` when sending to Agent System).
pub fn build_meeting_markdown<F>(
    meeting: &MeetingDetail,
    date_label: &str,
    notes: &[MeetingNote],
    assets: &[MeetingAsset],
    image_link: F,
) -> String
where
    F: Fn(&MeetingAsset) -> String,
{
    enum Item<'a> {
        Text(u64, Option<String>, &'a str),
        Note(u64, &'a str),
        Image(u64, &'a MeetingAsset),
    }
    let to_ms = |seconds: f64| (seconds.max(0.0) * 1000.0).round() as u64;

    let title = meeting.title.trim();
    let mut out = String::new();
    out.push_str(&format!(
        "# {}\n\n",
        if title.is_empty() { "Meeting" } else { title }
    ));
    out.push_str(&format!("- Date: {date_label}\n"));
    out.push_str(&format!(
        "- Duration: {}\n",
        format_offset(meeting.duration_secs.saturating_mul(1000))
    ));
    let attendees = meeting.attendee_names();
    if !attendees.is_empty() {
        out.push_str(&format!("- Attendees: {}\n", attendees.join(", ")));
    }

    if let Some(summary) = meeting.summary.as_deref().map(str::trim) {
        if !summary.is_empty() {
            out.push_str("\n## Summary\n\n");
            out.push_str(summary);
            out.push('\n');
        }
    }

    let mut items: Vec<Item> = Vec::new();
    for segment in &meeting.segments {
        let text = segment.text.trim();
        if !text.is_empty() {
            let speaker = meeting.speaker_label_for(segment);
            items.push(Item::Text(segment.start_ms, speaker, text));
        }
    }
    for note in notes {
        let text = note.text.trim();
        if !text.is_empty() {
            items.push(Item::Note(to_ms(note.offset_seconds), text));
        }
    }
    for asset in assets {
        items.push(Item::Image(to_ms(asset.offset_seconds), asset));
    }
    // Stable sort: at equal offsets speech comes first, then notes, then
    // images, and each kind keeps the order it was listed in.
    items.sort_by_key(|item| match item {
        Item::Text(ms, _, _) | Item::Note(ms, _) | Item::Image(ms, _) => *ms,
    });

    out.push_str("\n## Transcript\n\n");
    if items.is_empty() {
        out.push_str("_No speech was transcribed in this meeting._\n");
        return out;
    }
    for item in items {
        match item {
            Item::Text(ms, speaker, text) => {
                out.push_str(&format!("**[{}]** ", format_offset(ms)));
                if let Some(speaker) = speaker {
                    out.push_str(&speaker_markdown(&speaker));
                }
                out.push_str(text);
                out.push_str("\n\n");
            }
            Item::Note(ms, text) => {
                out.push_str(&note_markdown(&format_offset(ms), text));
                out.push_str("\n\n");
            }
            Item::Image(ms, asset) => {
                // The title (or failing that the caption) names the image;
                // the line under it carries both, as `Title: caption`.
                let label = asset_label(asset.title.as_deref(), asset.caption.as_deref());
                let name = asset_label(asset.title.as_deref(), None).or_else(|| label.clone());
                let alt = match &name {
                    Some(name) => escape_alt(name),
                    None => format!("Screenshot at {}", format_offset(ms)),
                };
                out.push_str(&format!("![{}]({})\n", alt, image_link(asset)));
                out.push_str(&format!(
                    "_[{}] {}_\n\n",
                    format_offset(ms),
                    label.as_deref().unwrap_or("Screenshot")
                ));
            }
        }
    }
    out
}

/// A file-system friendly folder name for a meeting export.
pub fn export_folder_name(title: &str, date: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = true;
    for c in title.chars() {
        if c.is_alphanumeric() {
            slug.extend(c.to_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
        if slug.chars().count() >= 60 {
            break;
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "meeting" } else { slug };
    format!("{slug}-{date}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::managers::meeting::store::{create_meeting, MEETINGS_MIGRATION};
    use crate::managers::meeting::types::{
        MeetingAttendee, MeetingSegment, MeetingSpeaker, SpeakerSource,
    };

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(MEETINGS_MIGRATION).expect("migrate");
        conn.execute_batch(MEETING_ASSETS_MIGRATION)
            .expect("migrate assets");
        conn.execute_batch(MEETING_ASSET_TITLE_MIGRATION)
            .expect("migrate asset titles");
        conn.execute_batch(crate::managers::meeting::store::MEETING_SEGMENT_SPEAKER_MIGRATION)
            .expect("migrate segment speakers");
        conn.execute_batch(crate::managers::meeting::speakers::MEETING_SPEAKERS_MIGRATION)
            .expect("migrate speakers");
        conn
    }

    fn new_asset<'a>(
        meeting_id: i64,
        file_name: &'a str,
        caption: Option<&'a str>,
        offset_ms: u64,
    ) -> NewAsset<'a> {
        NewAsset {
            meeting_id,
            kind: KIND_SCREENSHOT,
            file_name,
            mime: MIME_PNG,
            title: None,
            caption,
            offset_ms,
            created_at: 0,
        }
    }

    #[test]
    fn insert_list_caption_delete() {
        let c = conn();
        let m = create_meeting(&c, "M", 1, false).unwrap();
        let late = insert_asset(&c, new_asset(m, "b.png", None, 9_000)).unwrap();
        let early = insert_asset(&c, new_asset(m, "a.png", Some("  slide  "), 1_500)).unwrap();
        assert_eq!(early.caption.as_deref(), Some("slide"));

        let rows = list_assets(&c, m).unwrap();
        let ids: Vec<_> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, [early.id, late.id], "ordered by offset");

        set_caption(&c, late.id, Some("chart")).unwrap();
        assert_eq!(
            get_asset(&c, late.id).unwrap().unwrap().caption.as_deref(),
            Some("chart")
        );
        set_caption(&c, late.id, Some("   ")).unwrap();
        assert_eq!(get_asset(&c, late.id).unwrap().unwrap().caption, None);
        assert!(set_caption(&c, late.id + 100, None).is_err());

        assert_eq!(delete_asset(&c, early.id).unwrap().unwrap().id, early.id);
        assert!(delete_asset(&c, early.id).unwrap().is_none());
        assert_eq!(list_assets(&c, m).unwrap().len(), 1);
    }

    #[test]
    fn rejects_path_like_file_names() {
        let c = conn();
        let m = create_meeting(&c, "M", 1, false).unwrap();
        for bad in ["", "..", "../x.png", "a/b.png", "a\\b.png", "C:x.png"] {
            assert!(
                insert_asset(&c, new_asset(m, bad, None, 0)).is_err(),
                "{bad:?} must be rejected"
            );
            assert!(asset_path(Path::new("/root"), m, bad).is_none());
        }
        assert_eq!(
            asset_path(Path::new("/root"), 7, "s.png"),
            Some(Path::new("/root").join("7").join("s.png"))
        );
    }

    #[test]
    fn asset_resolves_path_and_offset() {
        let row = AssetRow {
            id: 3,
            meeting_id: 7,
            kind: KIND_SCREENSHOT.to_string(),
            file_name: "s.png".to_string(),
            mime: MIME_PNG.to_string(),
            title: None,
            caption: None,
            offset_ms: 61_250,
            created_at: 9,
            rendered_file_name: None,
        };
        let asset = row.into_asset(Path::new("/root"));
        assert_eq!(
            PathBuf::from(&asset.file_path),
            Path::new("/root").join("7").join("s.png")
        );
        assert!((asset.offset_seconds - 61.25).abs() < 1e-9);
    }

    #[test]
    fn names_and_captions() {
        assert_eq!(thumbnail_name("a.png"), "a.thumb.png");
        assert_eq!(thumbnail_name("a"), "a.thumb");
        assert_eq!(
            screenshot_file_name(1_500, 42),
            "screenshot-0000001500-42.png"
        );
        assert_eq!(normalise_caption(None), None);
        assert_eq!(normalise_caption(Some(" \n ")), None);
        let long = "x".repeat(MAX_CAPTION_CHARS + 10);
        assert_eq!(
            normalise_caption(Some(&long)).unwrap().chars().count(),
            MAX_CAPTION_CHARS
        );
        assert_eq!(format_offset(0), "0:00");
        assert_eq!(format_offset(61_999), "1:01");
        assert_eq!(format_offset(3_723_000), "1:02:03");
        assert_eq!(
            export_folder_name("Q3 Planning / Review!", "2026-11-27"),
            "q3-planning-review-2026-11-27"
        );
        assert_eq!(export_folder_name("  ", "2026-11-27"), "meeting-2026-11-27");
    }

    fn seg(start_ms: u64, text: &str) -> MeetingSegment {
        MeetingSegment {
            id: 0,
            meeting_id: 1,
            start_ms,
            end_ms: start_ms + 1000,
            text: text.to_string(),
            speaker: None,
            speaker_id: None,
        }
    }

    fn shot(id: i64, offset_seconds: f64, caption: Option<&str>) -> MeetingAsset {
        MeetingAsset {
            id,
            meeting_id: 1,
            kind: KIND_SCREENSHOT.to_string(),
            file_path: format!("/x/{id}.png"),
            mime: MIME_PNG.to_string(),
            title: None,
            caption: caption.map(str::to_string),
            annotated: false,
            offset_seconds,
            created_at: 0,
        }
    }

    #[test]
    fn markdown_interleaves_images_by_time() {
        let meeting = MeetingDetail {
            id: 1,
            title: "Standup".to_string(),
            started_at: 0,
            duration_secs: 125,
            system_audio: false,
            segments: vec![seg(0, "hello"), seg(60_000, "  "), seg(90_000, "bye")],
            summary: Some("  All good. ".to_string()),
            calendar_event_title: None,
            speakers: Vec::new(),
            attendees: Vec::new(),
        };
        let assets = [shot(2, 95.0, None), shot(1, 30.0, Some("The [roadmap]"))];
        let md = build_meeting_markdown(&meeting, "27 Nov 2026", &[], &assets, |a| {
            format!("images/{}.png", a.id)
        });
        let expected = "# Standup\n\n\
- Date: 27 Nov 2026\n\
- Duration: 2:05\n\
\n## Summary\n\nAll good.\n\
\n## Transcript\n\n\
**[0:00]** hello\n\n\
![The \\[roadmap\\]](images/1.png)\n\
_[0:30] The [roadmap]_\n\n\
**[1:30]** bye\n\n\
![Screenshot at 1:35](images/2.png)\n\
_[1:35] Screenshot_\n\n";
        assert_eq!(md, expected);
    }

    #[test]
    fn markdown_labels_speakers_in_time_order() {
        let spoken = |start_ms: u64, text: &str, speaker: &str| MeetingSegment {
            speaker: Some(speaker.to_string()),
            ..seg(start_ms, text)
        };
        let meeting = MeetingDetail {
            id: 1,
            title: "Call".to_string(),
            started_at: 0,
            duration_secs: 10,
            system_audio: true,
            // Listed out of order, as two sources can be saved.
            segments: vec![
                spoken(4_000, "Sounds good.", "others"),
                spoken(0, "Shall we start?", "you"),
                seg(8_000, "unlabelled"),
            ],
            summary: None,
            calendar_event_title: None,
            speakers: Vec::new(),
            attendees: Vec::new(),
        };
        let md = build_meeting_markdown(&meeting, "27 Nov 2026", &[], &[], |_| String::new());
        let transcript = md.split("## Transcript\n\n").nth(1).unwrap();
        assert_eq!(
            transcript,
            "**[0:00]** **You:** Shall we start?\n\n\
**[0:04]** **Others:** Sounds good.\n\n\
**[0:08]** unlabelled\n\n"
        );
    }

    #[test]
    fn markdown_uses_speaker_names_and_lists_attendees() {
        let speaker = |id: i64, key: &str, name: Option<&str>| MeetingSpeaker {
            id,
            meeting_id: 1,
            key: key.to_string(),
            display_name: name.map(str::to_string),
            source: SpeakerSource::Calendar,
            email: None,
        };
        let attendee = |name: &str, response: &str, is_self: bool| MeetingAttendee {
            id: 0,
            meeting_id: 1,
            name: name.to_string(),
            email: None,
            is_organizer: false,
            response: Some(response.to_string()),
            is_self,
        };
        let said = |start_ms: u64, text: &str, channel: &str, speaker_id: i64| MeetingSegment {
            speaker: Some(channel.to_string()),
            speaker_id: Some(speaker_id),
            ..seg(start_ms, text)
        };
        let meeting = MeetingDetail {
            id: 1,
            title: "1:1".to_string(),
            started_at: 0,
            duration_secs: 10,
            system_audio: true,
            segments: vec![
                said(0, "Hi Priya.", "you", 1),
                said(2_000, "Hi Sam.", "others", 2),
                said(4_000, "Quick one.", "others", 3),
            ],
            summary: None,
            calendar_event_title: Some("1:1".to_string()),
            speakers: vec![
                speaker(1, "you", Some("Sam Example")),
                speaker(2, "others", Some("Priya Shah")),
                // Moved by a later stream; no name yet.
                speaker(3, "voice:2", None),
            ],
            attendees: vec![
                attendee("Sam Example", "accepted", true),
                attendee("Priya Shah", "accepted", false),
                attendee("Lee Chan", "declined", false),
            ],
        };
        let md = build_meeting_markdown(&meeting, "d", &[], &[], |_| String::new());
        assert!(md.contains("- Duration: 0:10\n- Attendees: Sam Example, Priya Shah\n"));
        let transcript = md.split("## Transcript\n\n").nth(1).unwrap();
        assert_eq!(
            transcript,
            "**[0:00]** **Sam Example:** Hi Priya.\n\n\
**[0:02]** **Priya Shah:** Hi Sam.\n\n\
**[0:04]** **Speaker 2:** Quick one.\n\n"
        );
    }

    #[test]
    fn markdown_without_content() {
        let meeting = MeetingDetail {
            id: 1,
            title: " ".to_string(),
            started_at: 0,
            duration_secs: 0,
            system_audio: false,
            segments: vec![],
            summary: None,
            calendar_event_title: None,
            speakers: Vec::new(),
            attendees: Vec::new(),
        };
        let md = build_meeting_markdown(&meeting, "d", &[], &[], |_| String::new());
        assert!(md.starts_with("# Meeting\n"));
        assert!(!md.contains("## Summary"));
        assert!(md.ends_with("_No speech was transcribed in this meeting._\n"));
    }

    #[test]
    fn titles_are_one_short_line() {
        assert_eq!(normalise_title(None), None);
        assert_eq!(normalise_title(Some("  \n\t ")), None);
        assert_eq!(
            normalise_title(Some("  Q3 roadmap\r\n  slide  ")).as_deref(),
            Some("Q3 roadmap slide")
        );
        let long = "é".repeat(MAX_TITLE_CHARS + 30);
        assert_eq!(
            normalise_title(Some(&long)).unwrap().chars().count(),
            MAX_TITLE_CHARS
        );
        // A cut never leaves a trailing space.
        let spaced = format!("{} tail", "x".repeat(MAX_TITLE_CHARS - 1));
        assert_eq!(
            normalise_title(Some(&spaced)).unwrap(),
            "x".repeat(MAX_TITLE_CHARS - 1)
        );
    }

    #[test]
    fn labels_join_title_and_caption() {
        assert_eq!(asset_label(None, None), None);
        assert_eq!(asset_label(Some(" "), Some("")), None);
        assert_eq!(
            asset_label(Some("Roadmap"), None).as_deref(),
            Some("Roadmap")
        );
        assert_eq!(
            asset_label(None, Some("the\nslide")).as_deref(),
            Some("the slide")
        );
        assert_eq!(
            asset_label(Some("Roadmap"), Some("Q3 dates moved")).as_deref(),
            Some("Roadmap: Q3 dates moved")
        );
    }

    #[test]
    fn title_is_stored_edited_and_cleared() {
        let c = conn();
        let m = create_meeting(&c, "M", 1, false).unwrap();
        let mut new = new_asset(m, "a.png", Some("caption"), 0);
        new.title = Some("  Pricing   table ");
        let row = insert_asset(&c, new).unwrap();
        assert_eq!(row.title.as_deref(), Some("Pricing table"));
        assert_eq!(get_asset(&c, row.id).unwrap().unwrap(), row);

        set_title(&c, row.id, Some("New name")).unwrap();
        let read = get_asset(&c, row.id).unwrap().unwrap();
        assert_eq!(read.title.as_deref(), Some("New name"));
        assert_eq!(read.caption.as_deref(), Some("caption"), "caption is kept");
        set_title(&c, row.id, Some("  ")).unwrap();
        assert_eq!(get_asset(&c, row.id).unwrap().unwrap().title, None);
        assert!(set_title(&c, row.id + 100, Some("x")).is_err());
    }

    #[test]
    fn title_migration_keeps_existing_rows() {
        // A database from before titles: the table as first released.
        let c = Connection::open_in_memory().expect("open in-memory db");
        c.execute_batch(MEETINGS_MIGRATION).expect("migrate");
        c.execute_batch(MEETING_ASSETS_MIGRATION)
            .expect("migrate assets");
        let m = create_meeting(&c, "M", 1, false).unwrap();
        c.execute(
            "INSERT INTO meeting_assets
                 (meeting_id, kind, file_name, mime, caption, offset_ms, created_at)
             VALUES (?1, 'screenshot', 'old.png', 'image/png', 'old caption', 4200, 77)",
            [m],
        )
        .unwrap();

        c.execute_batch(MEETING_ASSET_TITLE_MIGRATION)
            .expect("migrate asset titles");

        let rows = list_assets(&c, m).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.file_name, "old.png");
        assert_eq!(row.caption.as_deref(), Some("old caption"));
        assert_eq!((row.offset_ms, row.created_at), (4200, 77));
        assert_eq!(row.title, None);
        assert_eq!(row.rendered_file_name, None);
        assert_eq!(row.display_file_name(), "old.png");
        assert_eq!(get_annotations(&c, row.id).unwrap(), None);
        // The new columns are usable on the old row.
        set_title(&c, row.id, Some("Named later")).unwrap();
        assert_eq!(
            get_asset(&c, row.id).unwrap().unwrap().title.as_deref(),
            Some("Named later")
        );
    }

    #[test]
    fn edit_stores_annotations_with_their_rendered_file() {
        let c = conn();
        let m = create_meeting(&c, "M", 1, false).unwrap();
        let row = insert_asset(&c, new_asset(m, "s.png", None, 0)).unwrap();
        let json = r#"{"version":1,"shapes":[{"type":"rect"}]}"#;
        let rendered = annotated_name("s.png", 5);
        assert_eq!(rendered, "s.annotated-5.png");

        let edited = apply_edit(
            &c,
            row.id,
            AssetEdit {
                title: Some(" Slide "),
                caption: Some("why it matters"),
                annotations: Some(json),
                rendered_file_name: Some(&rendered),
            },
        )
        .unwrap();
        assert_eq!(edited.title.as_deref(), Some("Slide"));
        assert_eq!(edited.caption.as_deref(), Some("why it matters"));
        assert_eq!(edited.file_name, "s.png", "the original is kept");
        assert_eq!(edited.display_file_name(), "s.annotated-5.png");
        assert_eq!(get_annotations(&c, row.id).unwrap().as_deref(), Some(json));
        let asset = edited.clone().into_asset(Path::new("/root"));
        assert!(asset.annotated);
        assert!(asset.file_path.ends_with("s.annotated-5.png"));

        // One without the other is refused, and so is a path.
        let half = AssetEdit {
            title: None,
            caption: None,
            annotations: Some(json),
            rendered_file_name: None,
        };
        assert!(apply_edit(&c, row.id, half).is_err());
        let path = AssetEdit {
            rendered_file_name: Some("../x.png"),
            ..half
        };
        assert!(apply_edit(&c, row.id, path).is_err());

        // Clearing the annotations goes back to the original.
        let cleared = AssetEdit {
            title: Some("Slide"),
            caption: None,
            annotations: None,
            rendered_file_name: None,
        };
        let plain = apply_edit(&c, row.id, cleared).unwrap();
        assert_eq!(plain.display_file_name(), "s.png");
        assert_eq!(get_annotations(&c, row.id).unwrap(), None);
        assert!(apply_edit(&c, row.id + 100, cleared).is_err());
    }

    #[test]
    fn deleting_an_asset_removes_all_of_its_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let row = AssetRow {
            id: 1,
            meeting_id: 7,
            kind: KIND_SCREENSHOT.to_string(),
            file_name: "s.png".to_string(),
            mime: MIME_PNG.to_string(),
            title: None,
            caption: None,
            offset_ms: 0,
            created_at: 0,
            rendered_file_name: Some("s.annotated-5.png".to_string()),
        };
        let meeting = meeting_dir(root, 7);
        std::fs::create_dir_all(&meeting).unwrap();
        let mine = ["s.png", "s.thumb.png", "s.annotated-5.png"];
        for name in mine.iter().chain(["other.png", "other.thumb.png"].iter()) {
            std::fs::write(meeting.join(name), b"x").unwrap();
        }

        assert!(remove_row_files(root, &row).is_empty());
        for name in mine {
            assert!(!meeting.join(name).exists(), "{name} must be removed");
        }
        assert!(meeting.join("other.png").exists(), "other assets are kept");
        assert!(meeting.join("other.thumb.png").exists());
        // Files that are already gone are not an error.
        assert!(remove_row_files(root, &row).is_empty());
    }

    #[test]
    fn markdown_puts_the_title_beside_the_image() {
        let meeting = MeetingDetail {
            id: 1,
            title: "Standup".to_string(),
            started_at: 0,
            duration_secs: 60,
            system_audio: false,
            segments: vec![seg(0, "hello")],
            summary: None,
            calendar_event_title: None,
            speakers: Vec::new(),
            attendees: Vec::new(),
        };
        let mut both = shot(1, 10.0, Some("Q3 dates\nmoved"));
        both.title = Some("The [roadmap]".to_string());
        let mut titled = shot(2, 20.0, None);
        titled.title = Some("Pricing table".to_string());
        let md = build_meeting_markdown(&meeting, "d", &[], &[both, titled], |a| {
            format!("images/{}.png", a.id)
        });
        let expected_tail = "**[0:00]** hello\n\n\
![The \\[roadmap\\]](images/1.png)\n\
_[0:10] The [roadmap]: Q3 dates moved_\n\n\
![Pricing table](images/2.png)\n\
_[0:20] Pricing table_\n\n";
        assert!(md.ends_with(expected_tail), "{md}");
    }

    fn note(id: i64, offset_seconds: f64, text: &str) -> MeetingNote {
        MeetingNote {
            id,
            meeting_id: 1,
            text: text.to_string(),
            offset_seconds,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn markdown_interleaves_notes_segments_and_images_by_time() {
        let meeting = MeetingDetail {
            id: 1,
            title: "Standup".to_string(),
            started_at: 0,
            duration_secs: 125,
            system_audio: false,
            segments: vec![seg(0, "hello"), seg(30_000, "mid"), seg(90_000, "bye")],
            summary: None,
            calendar_event_title: None,
            speakers: Vec::new(),
            attendees: Vec::new(),
        };
        // Listed out of order on purpose; a blank note is left out.
        let notes = [
            note(3, 125.0, "wrap up"),
            note(1, 30.0, "same time as speech and a screenshot"),
            note(2, 45.5, "first line\n\nthird line  "),
            note(4, 50.0, "   "),
        ];
        let assets = [shot(2, 95.0, None), shot(1, 30.0, Some("Roadmap"))];
        let md = build_meeting_markdown(&meeting, "27 Nov 2026", &notes, &assets, |a| {
            format!("images/{}.png", a.id)
        });
        let expected = "# Standup\n\n\
- Date: 27 Nov 2026\n\
- Duration: 2:05\n\
\n## Transcript\n\n\
**[0:00]** hello\n\n\
**[0:30]** mid\n\n\
> **[0:30] User note:** same time as speech and a screenshot\n\n\
![Roadmap](images/1.png)\n\
_[0:30] Roadmap_\n\n\
> **[0:45] User note:** first line\n>\n> third line\n\n\
**[1:30]** bye\n\n\
![Screenshot at 1:35](images/2.png)\n\
_[1:35] Screenshot_\n\n\
> **[2:05] User note:** wrap up\n\n";
        assert_eq!(md, expected);
    }

    #[test]
    fn markdown_with_only_notes_lists_them() {
        let meeting = MeetingDetail {
            id: 1,
            title: "Quiet".to_string(),
            started_at: 0,
            duration_secs: 10,
            system_audio: false,
            segments: vec![],
            summary: None,
            calendar_event_title: None,
            speakers: Vec::new(),
            attendees: Vec::new(),
        };
        let notes = [note(1, 4.0, "nobody spoke")];
        let md = build_meeting_markdown(&meeting, "d", &notes, &[], |_| String::new());
        assert!(md.ends_with("## Transcript\n\n> **[0:04] User note:** nobody spoke\n\n"));
        assert!(!md.contains("No speech was transcribed"));
    }

    #[test]
    fn note_markdown_keeps_every_line_in_the_quote() {
        assert_eq!(note_markdown("1:05", " hi "), "> **[1:05] User note:** hi");
        assert_eq!(
            note_markdown("0:00", "a\n# not a heading\n\nb"),
            "> **[0:00] User note:** a\n> # not a heading\n>\n> b"
        );
    }
}
