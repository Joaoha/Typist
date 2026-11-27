//! Images attached to a transcript send (meeting screenshots).
//!
//! The send path takes an optional list of [`ImageAttachment`]s. Each one is
//! sent in `images[]` and referenced from the markdown as
//! `![caption](typist-image:<ref>)`; the server stores the image and rewrites
//! the reference to an authenticated URL.
//!
//! The server's image has a caption but no title field. A screenshot's title
//! is therefore sent in front of its caption, as `Title: caption` (see
//! [`ImageAttachment::label`]), both in `images[].caption` and as the alt
//! text of the markdown reference, so a reader sees it beside the image.

use super::client::MAX_TRANSCRIPT_BODY_BYTES;
use super::codec::base64_encode;
use super::contract::WireImage;
use super::markdown::{truncate_chars, MAX_CAPTION_CHARS};
use crate::managers::history::HistoryManager;
use crate::managers::meeting::{assets, screenshot};
use tauri::AppHandle;

/// Image types the server accepts (it drops anything else, including gif).
const ALLOWED_MIME_TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];

/// Longest `ref` kept (refs only need to be unique within one transcript).
const MAX_REF_LEN: usize = 64;

#[derive(Clone, PartialEq)]
pub struct ImageAttachment {
    /// Unique within the transcript; `[A-Za-z0-9._-]` only.
    pub ref_id: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
    /// A short line that says what the image shows.
    pub title: Option<String>,
    pub caption: Option<String>,
    /// Position in the recording, used to place the image in the timeline.
    pub offset_seconds: Option<f64>,
}

impl std::fmt::Debug for ImageAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageAttachment")
            .field("ref_id", &self.ref_id)
            .field("mime_type", &self.mime_type)
            .field("bytes", &self.bytes.len())
            .field("offset_seconds", &self.offset_seconds)
            .finish()
    }
}

/// Keep only characters that are safe inside a markdown link target.
pub fn sanitize_ref(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(MAX_REF_LEN)
        .collect()
}

impl ImageAttachment {
    /// Build an attachment. Returns `None` for an unsupported image type,
    /// an empty file or a ref with no usable characters.
    pub fn new(
        ref_id: &str,
        mime_type: &str,
        bytes: Vec<u8>,
        caption: Option<String>,
        offset_seconds: Option<f64>,
    ) -> Option<Self> {
        let ref_id = sanitize_ref(ref_id);
        let mime_type = mime_type.trim().to_ascii_lowercase();
        if ref_id.is_empty()
            || bytes.is_empty()
            || !ALLOWED_MIME_TYPES.contains(&mime_type.as_str())
        {
            return None;
        }
        let caption = caption
            .map(|c| {
                truncate_chars(c.trim(), MAX_CAPTION_CHARS)
                    .trim_end()
                    .to_string()
            })
            .filter(|c| !c.is_empty());
        let offset_seconds = offset_seconds.filter(|o| o.is_finite() && *o >= 0.0);
        Some(Self {
            ref_id,
            mime_type,
            bytes,
            title: None,
            caption,
            offset_seconds,
        })
    }

    /// Give the image a title (one line; blank means none).
    pub fn with_title(mut self, title: Option<String>) -> Self {
        self.title = assets::normalise_title(title.as_deref());
        self
    }

    /// What the image is called where it is referenced: `Title: caption`,
    /// or whichever of the two it has, within the server's caption limit.
    pub fn label(&self) -> Option<String> {
        assets::asset_label(self.title.as_deref(), self.caption.as_deref())
            .map(|label| {
                truncate_chars(&label, MAX_CAPTION_CHARS)
                    .trim_end()
                    .to_string()
            })
            .filter(|label| !label.is_empty())
    }

    pub fn to_wire(&self) -> WireImage {
        WireImage {
            ref_id: self.ref_id.clone(),
            mime_type: self.mime_type.clone(),
            data_base64: base64_encode(&self.bytes),
            // The wire format has no title field: the title leads the caption.
            caption: self.label(),
            offset_seconds: self.offset_seconds,
        }
    }
}

/// Most images the server accepts on one transcript.
pub const MAX_IMAGES: usize = 50;

/// Room kept in the transcript body for the markdown and the JSON envelope;
/// images may use the rest of [`MAX_TRANSCRIPT_BODY_BYTES`].
const BODY_RESERVE_BYTES: usize = 4 * 1024 * 1024;

/// Bytes of the transcript body that images may use together.
const IMAGE_BUDGET_BYTES: usize = MAX_TRANSCRIPT_BODY_BYTES - BODY_RESERVE_BYTES;

/// Bytes an image adds to the JSON body: its base64 data plus its other
/// fields and the JSON punctuation around them.
fn wire_size(image: &ImageAttachment) -> usize {
    let base64_len = image.bytes.len().div_ceil(3) * 4;
    let caption_len = image.label().map_or(0, |c| c.len() * 2);
    base64_len + caption_len + image.ref_id.len() + image.mime_type.len() + 128
}

/// Keep images in the order given, skipping any that would take the total
/// over `budget` bytes, and stop after [`MAX_IMAGES`]. Lazy, so files past
/// the cap are never read.
pub fn take_within_limits(
    images: impl IntoIterator<Item = ImageAttachment>,
    budget: usize,
) -> Vec<ImageAttachment> {
    let mut kept = Vec::new();
    let mut used = 0usize;
    for image in images {
        if kept.len() >= MAX_IMAGES {
            break;
        }
        let size = wire_size(&image);
        if used + size > budget {
            log::warn!(
                "Skipping image {}: the transcript would exceed the server's size limit",
                image.ref_id
            );
            continue;
        }
        used += size;
        kept.push(image);
    }
    kept
}

/// The screenshots of meeting `meeting_id` to attach when it is sent, in
/// time order. Assets that are not screenshots, are not PNG/JPEG/WebP, or
/// whose file cannot be read are skipped; at most [`MAX_IMAGES`] are kept
/// and together they leave room for the markdown within the 30 MB body.
/// Blocking (database and file reads).
pub fn meeting_images(
    app: &AppHandle,
    history: &HistoryManager,
    meeting_id: i64,
) -> Vec<ImageAttachment> {
    let listed = history
        .open_connection()
        .and_then(|conn| assets::list_assets(&conn, meeting_id));
    let rows = match listed {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("Could not list the screenshots of meeting {meeting_id}: {e}");
            return Vec::new();
        }
    };
    let attachments = rows
        .into_iter()
        .filter(|row| row.kind == assets::KIND_SCREENSHOT)
        .filter_map(|row| {
            let path = screenshot::row_file_path(app, &row, false).ok()?;
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(e) => {
                    log::warn!("Skipping meeting asset {}: {e}", row.id);
                    return None;
                }
            };
            attachment_for_row(&row, bytes)
        });
    take_within_limits(attachments, IMAGE_BUDGET_BYTES)
}

/// The attachment for a screenshot row whose (annotated) image is `bytes`.
fn attachment_for_row(row: &assets::AssetRow, bytes: Vec<u8>) -> Option<ImageAttachment> {
    let image = ImageAttachment::new(
        &format!("asset-{}", row.id),
        &row.mime,
        bytes,
        row.caption.clone(),
        Some(row.offset_ms as f64 / 1000.0),
    )?;
    Some(image.with_title(row.title.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screenshot_title_leads_the_caption_on_the_wire() {
        let row = |title: Option<&str>, caption: Option<&str>| assets::AssetRow {
            id: 4,
            meeting_id: 1,
            kind: assets::KIND_SCREENSHOT.to_string(),
            file_name: "s.png".to_string(),
            mime: assets::MIME_PNG.to_string(),
            title: title.map(str::to_string),
            caption: caption.map(str::to_string),
            offset_ms: 12_500,
            created_at: 0,
            rendered_file_name: None,
        };
        let wire = |title: Option<&str>, caption: Option<&str>| {
            attachment_for_row(&row(title, caption), vec![1])
                .expect("valid attachment")
                .to_wire()
        };

        let both = wire(Some(" Pricing\ntable "), Some("Draft from Tuesday"));
        assert_eq!(both.ref_id, "asset-4");
        assert_eq!(both.offset_seconds, Some(12.5));
        assert_eq!(
            both.caption.as_deref(),
            Some("Pricing table: Draft from Tuesday")
        );
        assert_eq!(
            wire(Some("Pricing table"), None).caption.as_deref(),
            Some("Pricing table")
        );
        assert_eq!(wire(None, Some("Draft")).caption.as_deref(), Some("Draft"));
        assert_eq!(wire(None, None).caption, None);
        assert_eq!(wire(Some("  "), Some(" ")).caption, None);

        // Title and caption together still fit the server's caption limit.
        let long = wire(Some("T"), Some("c".repeat(900).as_str()));
        let caption = long.caption.unwrap();
        assert_eq!(caption.chars().count(), MAX_CAPTION_CHARS);
        assert!(caption.starts_with("T: ccc"));
    }

    #[test]
    fn refs_are_sanitized() {
        assert_eq!(sanitize_ref("asset-12"), "asset-12");
        assert_eq!(sanitize_ref("a b)(c]![x"), "abcx");
        assert_eq!(sanitize_ref(&"x".repeat(200)).len(), MAX_REF_LEN);
    }

    #[test]
    fn invalid_attachments_are_refused() {
        assert!(ImageAttachment::new("a", "image/png", vec![], None, None).is_none());
        assert!(ImageAttachment::new("a", "text/html", vec![1], None, None).is_none());
        assert!(ImageAttachment::new("a", "image/gif", vec![1], None, None).is_none());
        assert!(ImageAttachment::new("()", "image/png", vec![1], None, None).is_none());
    }

    #[test]
    fn attachments_encode_to_the_wire_format() {
        let img = ImageAttachment::new(
            "shot-1",
            "IMAGE/PNG",
            b"foo".to_vec(),
            Some("  Slide 3 ".into()),
            Some(-1.0),
        )
        .unwrap();
        let wire = img.to_wire();
        assert_eq!(wire.ref_id, "shot-1");
        assert_eq!(wire.mime_type, "image/png");
        assert_eq!(wire.data_base64, "Zm9v");
        assert_eq!(wire.caption.as_deref(), Some("Slide 3"));
        assert_eq!(wire.offset_seconds, None);

        let long = ImageAttachment::new("b", "image/webp", vec![1], Some("c".repeat(900)), None);
        let caption = long.unwrap().caption.unwrap();
        assert_eq!(caption.chars().count(), MAX_CAPTION_CHARS);
    }

    fn png(i: usize, len: usize) -> ImageAttachment {
        let id = format!("i{i}");
        let image = ImageAttachment::new(&id, "image/png", vec![0; len], None, None);
        image.expect("valid test image")
    }

    #[test]
    fn images_are_capped_by_count_and_body_size() {
        let many: Vec<_> = (0..80).map(|i| png(i, 3)).collect();
        let kept = take_within_limits(many, usize::MAX);
        assert_eq!(kept.len(), MAX_IMAGES);
        assert_eq!(kept[0].ref_id, "i0");
        assert_eq!(kept[MAX_IMAGES - 1].ref_id, format!("i{}", MAX_IMAGES - 1));

        // A too-large image is skipped; later ones that fit are still kept.
        let one = wire_size(&png(0, 300));
        let images = vec![png(0, 300), png(1, 3000), png(2, 300)];
        let kept = take_within_limits(images, one * 2);
        let refs: Vec<_> = kept.iter().map(|i| i.ref_id.as_str()).collect();
        assert_eq!(refs, ["i0", "i2"]);
    }
}
