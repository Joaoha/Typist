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

pub const KIND_SCREENSHOT: &str = "screenshot";
pub const MIME_PNG: &str = "image/png";

/// Longest caption kept, in characters.
pub const MAX_CAPTION_CHARS: usize = 500;

/// An asset row before its absolute path is resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetRow {
    pub id: i64,
    pub meeting_id: i64,
    pub kind: String,
    pub file_name: String,
    pub mime: String,
    pub caption: Option<String>,
    pub offset_ms: u64,
    pub created_at: i64,
}

impl AssetRow {
    pub fn into_asset(self, meetings_root: &Path) -> MeetingAsset {
        let file_path = asset_path(meetings_root, self.meeting_id, &self.file_name)
            .unwrap_or_else(|| meeting_dir(meetings_root, self.meeting_id));
        MeetingAsset {
            id: self.id,
            meeting_id: self.meeting_id,
            kind: self.kind,
            file_path: file_path.to_string_lossy().to_string(),
            mime: self.mime,
            caption: self.caption,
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
    pub caption: Option<&'a str>,
    pub offset_ms: u64,
    pub created_at: i64,
}

pub fn insert_asset(conn: &Connection, new: NewAsset<'_>) -> Result<AssetRow> {
    if !is_plain_file_name(new.file_name) {
        return Err(anyhow!("Invalid asset file name"));
    }
    let caption = normalise_caption(new.caption);
    conn.execute(
        "INSERT INTO meeting_assets
            (meeting_id, kind, file_name, mime, caption, offset_ms, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            new.meeting_id,
            new.kind,
            new.file_name,
            new.mime,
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
        caption,
        offset_ms: new.offset_ms,
        created_at: new.created_at,
    })
}

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssetRow> {
    Ok(AssetRow {
        id: row.get(0)?,
        meeting_id: row.get(1)?,
        kind: row.get(2)?,
        file_name: row.get(3)?,
        mime: row.get(4)?,
        caption: row.get(5)?,
        offset_ms: to_u64(row.get(6)?),
        created_at: row.get(7)?,
    })
}

const SELECT_COLUMNS: &str =
    "SELECT id, meeting_id, kind, file_name, mime, caption, offset_ms, created_at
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
        Text(u64, &'a str),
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
            items.push(Item::Text(segment.start_ms, text));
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
        Item::Text(ms, _) | Item::Note(ms, _) | Item::Image(ms, _) => *ms,
    });

    out.push_str("\n## Transcript\n\n");
    if items.is_empty() {
        out.push_str("_No speech was transcribed in this meeting._\n");
        return out;
    }
    for item in items {
        match item {
            Item::Text(ms, text) => {
                out.push_str(&format!("**[{}]** {}\n\n", format_offset(ms), text));
            }
            Item::Note(ms, text) => {
                out.push_str(&note_markdown(&format_offset(ms), text));
                out.push_str("\n\n");
            }
            Item::Image(ms, asset) => {
                let caption = asset.caption.as_deref().unwrap_or("").trim();
                let alt = if caption.is_empty() {
                    format!("Screenshot at {}", format_offset(ms))
                } else {
                    escape_alt(caption)
                };
                out.push_str(&format!("![{}]({})\n", alt, image_link(asset)));
                if caption.is_empty() {
                    out.push_str(&format!("_[{}] Screenshot_\n\n", format_offset(ms)));
                } else {
                    out.push_str(&format!(
                        "_[{}] {}_\n\n",
                        format_offset(ms),
                        caption.split_whitespace().collect::<Vec<_>>().join(" ")
                    ));
                }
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
    use crate::managers::meeting::types::MeetingSegment;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(MEETINGS_MIGRATION).expect("migrate");
        conn.execute_batch(MEETING_ASSETS_MIGRATION)
            .expect("migrate assets");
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
            caption: None,
            offset_ms: 61_250,
            created_at: 9,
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
            meeting_id: 1,
            start_ms,
            end_ms: start_ms + 1000,
            text: text.to_string(),
        }
    }

    fn shot(id: i64, offset_seconds: f64, caption: Option<&str>) -> MeetingAsset {
        MeetingAsset {
            id,
            meeting_id: 1,
            kind: KIND_SCREENSHOT.to_string(),
            file_path: format!("/x/{id}.png"),
            mime: MIME_PNG.to_string(),
            caption: caption.map(str::to_string),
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
    fn markdown_without_content() {
        let meeting = MeetingDetail {
            id: 1,
            title: " ".to_string(),
            started_at: 0,
            duration_secs: 0,
            system_audio: false,
            segments: vec![],
            summary: None,
        };
        let md = build_meeting_markdown(&meeting, "d", &[], &[], |_| String::new());
        assert!(md.starts_with("# Meeting\n"));
        assert!(!md.contains("## Summary"));
        assert!(md.ends_with("_No speech was transcribed in this meeting._\n"));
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
