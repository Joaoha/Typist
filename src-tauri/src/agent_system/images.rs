//! Images attached to a transcript send (meeting screenshots).
//!
//! The send path takes an optional list of [`ImageAttachment`]s. Each one is
//! sent in `images[]` and referenced from the markdown as
//! `![caption](typist-image:<ref>)`; the server stores the image and rewrites
//! the reference to an authenticated URL.

use super::codec::base64_encode;
use super::contract::WireImage;
use super::markdown::{truncate_chars, MAX_CAPTION_CHARS};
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
    // Used by the S3 integration point below once it is wired up.
    #[allow(dead_code)]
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
            caption,
            offset_seconds,
        })
    }

    pub fn to_wire(&self) -> WireImage {
        WireImage {
            ref_id: self.ref_id.clone(),
            mime_type: self.mime_type.clone(),
            data_base64: base64_encode(&self.bytes),
            caption: self.caption.clone(),
            offset_seconds: self.offset_seconds,
        }
    }
}

// ===========================================================================
// INTEGRATION POINT (S3, meeting screenshots / `MeetingAsset`)
//
// Returns the screenshots to attach when meeting `meeting_id` is sent to an
// Agent System project. Until S3's `MeetingAsset` model lands this returns no
// images, and meetings are sent as text only.
//
// To wire it up (S3 or the merge): list the meeting's assets of kind
// "screenshot", read each file's bytes and map every asset to
//
//     ImageAttachment::new(
//         &format!("asset-{}", asset.id),
//         &asset.mime,
//         bytes,
//         asset.caption.clone(),
//         Some(asset.offset_seconds as f64),
//     )
//
// skipping any that return `None` or fail to read. Nothing else in the send
// path needs to change: the markdown builder places each image in the
// transcript timeline by `offset_seconds`, and the request carries them in
// `images[]`.
// ===========================================================================
pub fn meeting_images(_app: &AppHandle, _meeting_id: i64) -> Vec<ImageAttachment> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
