//! Markdown body and request for one transcript send. Pure, so it is unit
//! tested without the app.
//!
//! Layout: title, date and duration, the summary when present, then the
//! transcript. Meeting transcripts keep segment time offsets, and attached
//! images are placed in the timeline at their offset as
//! `![Title: caption](typist-image:<ref>)`, so the title a user gave a
//! screenshot sits beside its reference. The user's typed notes are placed
//! there too, as blockquotes marked `User note`.

use super::contract::TranscriptRequest;
use super::images::ImageAttachment;
use super::types::{AgentSystemError, AgentSystemTranscriptKind};
use crate::managers::meeting::assets::{note_markdown, speaker_markdown};
use chrono::{DateTime, SecondsFormat, Utc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftSegment {
    pub start_ms: u64,
    pub text: String,
    /// Meetings only: who spoke, as it should read (a name, `You` or
    /// `Others`), when known.
    pub speaker: Option<String>,
}

/// A note the user typed, placed in the timeline at its offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftNote {
    pub offset_ms: u64,
    pub text: String,
}

/// Everything about a local item that goes into a send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptDraft {
    pub kind: AgentSystemTranscriptKind,
    pub local_id: i64,
    pub title: String,
    /// Unix seconds.
    pub recorded_at: i64,
    pub duration_seconds: u64,
    pub summary: Option<String>,
    pub segments: Vec<DraftSegment>,
    /// Meetings only: the user's typed notes (empty when they are left out).
    pub notes: Vec<DraftNote>,
    /// Dictation only: the raw transcription when the cleaned text differs.
    pub original_text: Option<String>,
    /// Meetings only: who was invited (from the matched calendar event),
    /// leaving out those who declined. Listed in the header and sent as
    /// `participants`.
    pub participants: Vec<String>,
}

impl TranscriptDraft {
    pub fn has_content(&self) -> bool {
        self.segments.iter().any(|s| !s.text.trim().is_empty())
    }
}

/// `typist:<installId>:<kind>:<localId>`; the server upserts on this key.
pub fn external_key(install_id: &str, kind: AgentSystemTranscriptKind, local_id: i64) -> String {
    format!("typist:{}:{}:{}", install_id, kind.as_str(), local_id)
}

fn to_utc(unix_secs: i64) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(unix_secs, 0).unwrap_or_default()
}

/// ISO 8601 / RFC 3339 in UTC, e.g. `2026-11-27T09:30:00Z`.
pub fn recorded_at_iso(unix_secs: i64) -> String {
    to_utc(unix_secs).to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// `1h 02m 03s`, `12m 05s` or `45s`.
pub fn format_duration(total_secs: u64) -> String {
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{}h {:02}m {:02}s", h, m, s)
    } else if m > 0 {
        format!("{}m {:02}s", m, s)
    } else {
        format!("{}s", s)
    }
}

/// `[mm:ss]` or `[h:mm:ss]`.
pub fn format_offset(ms: u64) -> String {
    let total = ms / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Participant names on one line each, blanks and repeats dropped.
fn clean_participants(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names.iter().map(|n| single_line(n)) {
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

// Server-side limits, mirrored so a send fails (or is trimmed) before upload.
pub const MAX_TITLE_CHARS: usize = 500;
pub const MAX_SUMMARY_CHARS: usize = 20_000;
pub const MAX_CAPTION_CHARS: usize = 500;
pub const MAX_MARKDOWN_CHARS: usize = 800_000;

/// The first `max` characters of `text` (never splits a character).
pub fn truncate_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((idx, _)) => text[..idx].to_string(),
        None => text.to_string(),
    }
}

/// The title on one line, within the server's 1-500 character range. A blank
/// title falls back to the item kind so the server never sees an empty one.
fn clean_title(title: &str, kind: AgentSystemTranscriptKind) -> String {
    let title = truncate_chars(&single_line(title), MAX_TITLE_CHARS);
    if !title.is_empty() {
        return title;
    }
    match kind {
        AgentSystemTranscriptKind::Meeting => "Meeting".to_string(),
        AgentSystemTranscriptKind::Dictation => "Dictation".to_string(),
    }
}

fn clean_summary(summary: Option<&str>) -> Option<String> {
    summary
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, MAX_SUMMARY_CHARS).trim_end().to_string())
}

/// Caption text safe inside `![...]`.
fn image_alt(caption: Option<&str>) -> String {
    let alt: String = single_line(caption.unwrap_or(""))
        .chars()
        .filter(|c| !matches!(c, '[' | ']' | '\\'))
        .collect();
    if alt.is_empty() {
        "Screenshot".to_string()
    } else {
        alt
    }
}

fn image_markdown(image: &ImageAttachment) -> String {
    format!(
        "![{}](typist-image:{})",
        image_alt(image.label().as_deref()),
        image.ref_id
    )
}

/// Summary headings are nested under the `## Summary` section.
fn nest_headings(markdown: &str) -> String {
    markdown
        .lines()
        .map(|line| {
            let hashes = line.chars().take_while(|c| *c == '#').count();
            if (1..3).contains(&hashes) && line[hashes..].starts_with(' ') {
                format!("###{}", &line[hashes..])
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Something placed in the transcript between segments.
enum TimelineExtra<'a> {
    Note(&'a DraftNote),
    Image(&'a ImageAttachment),
}

fn extra_markdown(extra: &TimelineExtra<'_>) -> String {
    match extra {
        TimelineExtra::Note(note) => {
            note_markdown(&format_offset(note.offset_ms), note.text.trim())
        }
        TimelineExtra::Image(image) => image_markdown(image),
    }
}

/// The markdown body for a draft and its images.
pub fn build_markdown(draft: &TranscriptDraft, images: &[ImageAttachment]) -> String {
    let mut out = String::new();
    let title = clean_title(&draft.title, draft.kind);
    out.push_str(&format!("# {}\n\n", title));
    let date = to_utc(draft.recorded_at).format("%Y-%m-%d %H:%M UTC");
    out.push_str(&format!(
        "**Date:** {} · **Duration:** {}\n",
        date,
        format_duration(draft.duration_seconds)
    ));
    let participants = clean_participants(&draft.participants);
    if !participants.is_empty() {
        out.push_str(&format!("**Attendees:** {}\n", participants.join(", ")));
    }

    if let Some(summary) = clean_summary(draft.summary.as_deref()) {
        out.push_str("\n## Summary\n\n");
        out.push_str(&nest_headings(&summary));
        out.push('\n');
    }

    // Images with an offset go into the timeline in order; the rest follow
    // the transcript.
    let mut timed: Vec<&ImageAttachment> = images
        .iter()
        .filter(|i| i.offset_seconds.is_some())
        .collect();
    timed.sort_by(|a, b| {
        let a = a.offset_seconds.unwrap_or(0.0);
        let b = b.offset_seconds.unwrap_or(0.0);
        a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
    });
    let untimed: Vec<&ImageAttachment> = images
        .iter()
        .filter(|i| i.offset_seconds.is_none())
        .collect();

    // Notes and timed images share one timeline. The sort is stable, so at
    // the same offset a note comes before an image.
    let mut extras: Vec<(u64, TimelineExtra)> = Vec::new();
    for note in draft.notes.iter().filter(|n| !n.text.trim().is_empty()) {
        extras.push((note.offset_ms, TimelineExtra::Note(note)));
    }
    for image in timed {
        let offset_ms = (image.offset_seconds.unwrap_or(0.0) * 1000.0) as u64;
        extras.push((offset_ms, TimelineExtra::Image(image)));
    }
    extras.sort_by_key(|(offset_ms, _)| *offset_ms);
    let mut next_extra = 0;

    out.push_str("\n## Transcript\n\n");
    let with_offsets = draft.kind == AgentSystemTranscriptKind::Meeting;
    for segment in draft.segments.iter().filter(|s| !s.text.trim().is_empty()) {
        while next_extra < extras.len() && extras[next_extra].0 <= segment.start_ms {
            out.push_str(&extra_markdown(&extras[next_extra].1));
            out.push_str("\n\n");
            next_extra += 1;
        }
        if with_offsets {
            out.push_str(&format!("**[{}]** ", format_offset(segment.start_ms)));
            if let Some(speaker) = segment.speaker.as_deref() {
                out.push_str(&speaker_markdown(speaker));
            }
            out.push_str(segment.text.trim());
            out.push_str("\n\n");
        } else {
            out.push_str(segment.text.trim());
            out.push_str("\n\n");
        }
    }
    for (_, extra) in &extras[next_extra..] {
        out.push_str(&extra_markdown(extra));
        out.push_str("\n\n");
    }
    for image in untimed {
        out.push_str(&image_markdown(image));
        out.push_str("\n\n");
    }

    if let Some(original) = draft.original_text.as_deref().map(str::trim) {
        if !original.is_empty() {
            out.push_str("## Original transcript\n\n");
            out.push_str(original);
            out.push_str("\n\n");
        }
    }

    let trimmed_len = out.trim_end().len();
    out.truncate(trimmed_len);
    out.push('\n');
    out
}

/// The `POST /transcripts` body for a draft. Title and summary are trimmed
/// to the server limits; a markdown body over the limit fails fast.
pub fn build_transcript_request(
    draft: &TranscriptDraft,
    project_id: &str,
    install_id: &str,
    images: &[ImageAttachment],
) -> Result<TranscriptRequest, AgentSystemError> {
    let markdown = build_markdown(draft, images);
    if markdown.chars().count() > MAX_MARKDOWN_CHARS {
        return Err(AgentSystemError::PayloadTooLarge);
    }
    let wire_images: Vec<_> = images.iter().map(ImageAttachment::to_wire).collect();
    Ok(TranscriptRequest {
        project_id: project_id.to_string(),
        kind: draft.kind,
        title: clean_title(&draft.title, draft.kind),
        markdown,
        recorded_at: recorded_at_iso(draft.recorded_at),
        duration_seconds: draft.duration_seconds,
        external_key: external_key(install_id, draft.kind, draft.local_id),
        summary: clean_summary(draft.summary.as_deref()),
        participants: {
            let names = clean_participants(&draft.participants);
            (!names.is_empty()).then_some(names)
        },
        images: if wire_images.is_empty() {
            None
        } else {
            Some(wire_images)
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meeting() -> TranscriptDraft {
        TranscriptDraft {
            kind: AgentSystemTranscriptKind::Meeting,
            local_id: 7,
            title: "Weekly\nsync".into(),
            // 2026-11-27 09:30:00 UTC
            recorded_at: 1_795_771_800,
            duration_seconds: 725,
            summary: Some("# Overview\nShipped it.\n## Action items\n- Ada: docs".into()),
            segments: vec![
                DraftSegment {
                    start_ms: 0,
                    text: "Hello all.".into(),
                    speaker: None,
                },
                DraftSegment {
                    start_ms: 65_000,
                    text: "  ".into(),
                    speaker: None,
                },
                DraftSegment {
                    start_ms: 90_500,
                    text: "Next item.".into(),
                    speaker: None,
                },
            ],
            notes: Vec::new(),
            original_text: None,
            participants: Vec::new(),
        }
    }

    fn image(ref_id: &str, caption: Option<&str>, offset: Option<f64>) -> ImageAttachment {
        ImageAttachment::new(
            ref_id,
            "image/png",
            vec![1, 2, 3],
            caption.map(str::to_string),
            offset,
        )
        .unwrap()
    }

    #[test]
    fn helpers_format_as_expected() {
        assert_eq!(
            external_key("inst", AgentSystemTranscriptKind::Dictation, 12),
            "typist:inst:dictation:12"
        );
        assert_eq!(recorded_at_iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_duration(45), "45s");
        assert_eq!(format_duration(725), "12m 05s");
        assert_eq!(format_duration(3723), "1h 02m 03s");
        assert_eq!(format_offset(90_500), "01:30");
        assert_eq!(format_offset(3_723_000), "1:02:03");
    }

    #[test]
    fn meeting_markdown_layout() {
        let md = build_markdown(&meeting(), &[]);
        let expected = "# Weekly sync\n\n\
**Date:** 2026-11-27 09:30 UTC · **Duration:** 12m 05s\n\n\
## Summary\n\n\
### Overview\nShipped it.\n### Action items\n- Ada: docs\n\n\
## Transcript\n\n\
**[00:00]** Hello all.\n\n\
**[01:30]** Next item.\n";
        assert_eq!(md, expected);
    }

    #[test]
    fn meeting_segments_carry_their_speaker() {
        let mut draft = meeting();
        draft.segments[0].speaker = Some("You".into());
        draft.segments[2].speaker = Some("Priya *Shah*".into());
        let md = build_markdown(&draft, &[]);
        let transcript = md.split("## Transcript\n\n").nth(1).unwrap();
        assert_eq!(
            transcript,
            "**[00:00]** **You:** Hello all.\n\n**[01:30]** **Priya Shah:** Next item.\n"
        );
    }

    #[test]
    fn attendees_are_listed_in_the_header_and_sent() {
        let mut draft = meeting();
        draft.participants = vec![
            "Sam Example".into(),
            "Priya\nShah".into(),
            " ".into(),
            "Sam Example".into(),
        ];
        let md = build_markdown(&draft, &[]);
        assert!(md.contains(
            "**Duration:** 12m 05s\n**Attendees:** Sam Example, Priya Shah\n\n## Summary"
        ));
        let request = build_transcript_request(&draft, "p", "i", &[]).unwrap();
        assert_eq!(
            request.participants,
            Some(vec!["Sam Example".to_string(), "Priya Shah".to_string()])
        );
        assert_eq!(
            build_transcript_request(&meeting(), "p", "i", &[])
                .unwrap()
                .participants,
            None
        );
    }

    #[test]
    fn images_are_placed_in_the_timeline() {
        let images = vec![
            image("late", None, Some(120.0)),
            image("mid", Some("Slide [2]"), Some(30.0)),
            image("start", Some("Agenda"), Some(0.0)),
            image("loose", None, None),
        ];
        let md = build_markdown(&meeting(), &images);
        let transcript = md.split("## Transcript\n\n").nth(1).unwrap();
        let expected = "![Agenda](typist-image:start)\n\n\
**[00:00]** Hello all.\n\n\
![Slide 2](typist-image:mid)\n\n\
**[01:30]** Next item.\n\n\
![Screenshot](typist-image:late)\n\n\
![Screenshot](typist-image:loose)\n";
        assert_eq!(transcript, expected);
    }

    #[test]
    fn image_titles_sit_beside_the_reference() {
        let images = vec![
            image("a", Some("Draft from Tuesday"), Some(30.0))
                .with_title(Some("Pricing [table]".into())),
            image("b", None, Some(120.0)).with_title(Some("Roadmap".into())),
        ];
        let md = build_markdown(&meeting(), &images);
        assert!(
            md.contains("![Pricing table: Draft from Tuesday](typist-image:a)"),
            "{md}"
        );
        assert!(md.contains("![Roadmap](typist-image:b)"), "{md}");

        // The same label is the caption of the uploaded image.
        let request =
            build_transcript_request(&meeting(), "p1", "install", &images).expect("request builds");
        let wire = request.images.expect("images are attached");
        assert_eq!(
            wire[0].caption.as_deref(),
            Some("Pricing [table]: Draft from Tuesday")
        );
        assert_eq!(wire[1].caption.as_deref(), Some("Roadmap"));
    }

    fn note(offset_ms: u64, text: &str) -> DraftNote {
        DraftNote {
            offset_ms,
            text: text.into(),
        }
    }

    #[test]
    fn notes_segments_and_images_share_one_timeline() {
        let mut draft = meeting();
        // Listed out of order on purpose; the blank note is left out.
        draft.notes = vec![
            note(725_000, "Wrap up"),
            note(30_000, "Check the\nbudget"),
            note(0, "Agenda agreed"),
            note(90_500, "Same time as speech"),
            note(45_000, "  "),
        ];
        let images = vec![
            image("late", None, Some(120.0)),
            image("mid", Some("Slide"), Some(30.0)),
            image("loose", None, None),
        ];
        let md = build_markdown(&draft, &images);
        let transcript = md.split("## Transcript\n\n").nth(1).unwrap();
        let expected = "> **[00:00] User note:** Agenda agreed\n\n\
**[00:00]** Hello all.\n\n\
> **[00:30] User note:** Check the\n> budget\n\n\
![Slide](typist-image:mid)\n\n\
> **[01:30] User note:** Same time as speech\n\n\
**[01:30]** Next item.\n\n\
![Screenshot](typist-image:late)\n\n\
> **[12:05] User note:** Wrap up\n\n\
![Screenshot](typist-image:loose)\n";
        assert_eq!(transcript, expected);
    }

    #[test]
    fn send_options_leave_out_notes_or_screenshots() {
        let mut with_notes = meeting();
        with_notes.notes = vec![note(10_000, "Remember this")];
        let images = vec![image("shot", None, Some(20.0))];

        // Everything: the note and the image are both in the request.
        let all = build_transcript_request(&with_notes, "p", "i", &images).unwrap();
        assert!(all.markdown.contains("User note:** Remember this"));
        assert!(all.markdown.contains("typist-image:shot"));
        assert_eq!(all.images.as_ref().map(Vec::len), Some(1));

        // Notes off: the draft is loaded without them.
        let no_notes = build_transcript_request(&meeting(), "p", "i", &images).unwrap();
        assert!(!no_notes.markdown.contains("User note"));
        assert!(!no_notes.markdown.contains("Remember this"));
        assert!(no_notes.markdown.contains("typist-image:shot"));
        assert!(no_notes.markdown.contains("Hello all."));

        // Screenshots off: no image data and no image reference is sent.
        let no_shots = build_transcript_request(&with_notes, "p", "i", &[]).unwrap();
        assert!(no_shots.images.is_none());
        assert!(!no_shots.markdown.contains("typist-image:"));
        assert!(no_shots.markdown.contains("User note:** Remember this"));
        assert!(no_shots.markdown.contains("Hello all."));
    }

    #[test]
    fn notes_alone_are_not_a_transcript() {
        let mut draft = meeting();
        draft.segments.clear();
        draft.notes = vec![note(0, "typed")];
        assert!(!draft.has_content());
    }

    #[test]
    fn dictation_markdown_has_no_offsets_and_keeps_the_original() {
        let draft = TranscriptDraft {
            kind: AgentSystemTranscriptKind::Dictation,
            local_id: 3,
            title: "Note".into(),
            recorded_at: 0,
            duration_seconds: 4,
            summary: None,
            segments: vec![DraftSegment {
                start_ms: 0,
                text: "Cleaned text.".into(),
                speaker: None,
            }],
            notes: Vec::new(),
            original_text: Some("cleaned text um".into()),
            participants: Vec::new(),
        };
        let md = build_markdown(&draft, &[]);
        let expected = "# Note\n\n\
**Date:** 1970-01-01 00:00 UTC · **Duration:** 4s\n\n\
## Transcript\n\n\
Cleaned text.\n\n\
## Original transcript\n\n\
cleaned text um\n";
        assert_eq!(md, expected);
        assert!(!md.contains("## Summary"));
    }

    #[test]
    fn request_carries_key_summary_and_images() {
        let draft = meeting();
        let images = vec![image("a", None, Some(1.0))];
        let req = build_transcript_request(&draft, "proj", "inst", &images).unwrap();
        assert_eq!(req.project_id, "proj");
        assert_eq!(req.kind, AgentSystemTranscriptKind::Meeting);
        assert_eq!(req.title, "Weekly sync");
        assert_eq!(req.external_key, "typist:inst:meeting:7");
        assert_eq!(req.recorded_at, "2026-11-27T09:30:00Z");
        assert_eq!(req.duration_seconds, 725);
        assert!(req.summary.as_deref().unwrap().starts_with("# Overview"));
        assert_eq!(req.images.as_ref().map(Vec::len), Some(1));
        assert!(req.markdown.contains("typist-image:a"));

        let no_images = build_transcript_request(&draft, "proj", "inst", &[]).unwrap();
        assert!(no_images.images.is_none());
    }

    #[test]
    fn server_limits_are_enforced() {
        assert_eq!(truncate_chars("héllo", 2), "hé");
        assert_eq!(truncate_chars("abc", 10), "abc");

        let mut draft = meeting();
        draft.title = "t".repeat(MAX_TITLE_CHARS + 50);
        draft.summary = Some("s".repeat(MAX_SUMMARY_CHARS + 50));
        let req = build_transcript_request(&draft, "p", "i", &[]).unwrap();
        assert_eq!(req.title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(req.summary.unwrap().chars().count(), MAX_SUMMARY_CHARS);
        assert!(!req.markdown.contains(&"t".repeat(MAX_TITLE_CHARS + 1)));

        draft.title = " \n ".into();
        let req = build_transcript_request(&draft, "p", "i", &[]).unwrap();
        assert_eq!(req.title, "Meeting");
        assert!(req.markdown.starts_with("# Meeting\n"));

        draft.segments = vec![DraftSegment {
            start_ms: 0,
            text: "x".repeat(MAX_MARKDOWN_CHARS + 1),
            speaker: None,
        }];
        assert_eq!(
            build_transcript_request(&draft, "p", "i", &[]).err(),
            Some(AgentSystemError::PayloadTooLarge)
        );
    }

    #[test]
    fn empty_drafts_have_no_content() {
        let mut draft = meeting();
        assert!(draft.has_content());
        draft.segments.retain(|s| s.text.trim().is_empty());
        assert!(!draft.has_content());
    }
}
