//! Keeping the microphone and the computer's audio apart.
//!
//! When a meeting records system audio, each source is chunked and
//! transcribed on its own, so overlapping speech is not lost to whichever
//! voice is louder and every segment knows who spoke: the microphone is the
//! user ("you"), the system audio is the other people on the call
//! ("others"). This module holds the pure parts of that, unit-tested:
//! - [`ClockAligner`] keeps the two sources' clocks together when one stops
//!   delivering (WASAPI loopback sends nothing while nothing plays);
//! - [`next_job`] picks the next transcription from the queue, merging
//!   queued chunks of one source when the worker has fallen behind;
//! - [`EchoGuard`] drops a microphone segment that only repeats what the
//!   speakers played (the user is not on headphones).

use super::chunker::AudioChunk;
use super::types::{MeetingSegment, SPEAKER_OTHERS, SPEAKER_YOU};
use log::debug;
use std::collections::{HashSet, VecDeque};

/// Where a chunk of audio came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Mic,
    System,
}

impl Source {
    /// The speaker stored with a segment from this source. Mic-only
    /// meetings leave it unset: in a room, everyone talks into the one
    /// microphone, so calling it all "you" would be wrong.
    pub fn speaker(self, separate_sources: bool) -> Option<String> {
        if !separate_sources {
            return None;
        }
        Some(
            match self {
                Source::Mic => SPEAKER_YOU,
                Source::System => SPEAKER_OTHERS,
            }
            .to_string(),
        )
    }
}

/// Tracks how many samples each source has delivered and says when one has
/// fallen more than `max_lag` behind the other, so it can be padded with
/// silence. Without this a stalled source's clock would stop, its later
/// segments would carry offsets that are too early, and the echo guard
/// would wait on it for ever.
#[derive(Debug)]
pub struct ClockAligner {
    max_lag: u64,
    mic: u64,
    system: u64,
}

impl ClockAligner {
    pub fn new(max_lag: usize) -> Self {
        Self {
            max_lag: max_lag as u64,
            mic: 0,
            system: 0,
        }
    }

    pub fn record(&mut self, source: Source, samples: usize) {
        match source {
            Source::Mic => self.mic += samples as u64,
            Source::System => self.system += samples as u64,
        }
    }

    /// The source to pad and by how many samples of silence (bringing it
    /// level with the other), or `None` while both are within `max_lag`.
    /// The padding is counted as delivered.
    pub fn take_gap(&mut self) -> Option<(Source, usize)> {
        if self.mic > self.system + self.max_lag {
            let gap = self.mic - self.system;
            self.system = self.mic;
            Some((Source::System, usize::try_from(gap).unwrap_or(usize::MAX)))
        } else if self.system > self.mic + self.max_lag {
            let gap = self.system - self.mic;
            self.mic = self.system;
            Some((Source::Mic, usize::try_from(gap).unwrap_or(usize::MAX)))
        } else {
            None
        }
    }
}

/// A chunk with the source it was cut from.
#[derive(Debug, Clone, PartialEq)]
pub struct SourcedChunk {
    pub source: Source,
    pub chunk: AudioChunk,
}

/// What the chunking thread sends the transcription worker.
#[derive(Debug, Clone, PartialEq)]
pub enum QueueItem {
    Chunk(SourcedChunk),
    /// All system audio before this offset (ms) has been cut and sent, so
    /// microphone segments ending by then can be checked for echo.
    SystemCommitted(u64),
}

/// Take the next item off the queue. Normally that is just the front item.
/// When more than `backlog_samples` of audio is waiting behind it, a chunk
/// at the front absorbs the queued chunks of the same source that follow it
/// (in order, skipping the other source's), up to `max_merge_samples`, so
/// one transcription call catches up on several. Nothing is dropped: the
/// other source's chunks, and anything past the cap, stay queued in order.
pub fn next_job(
    queue: &mut VecDeque<QueueItem>,
    backlog_samples: usize,
    max_merge_samples: usize,
) -> Option<QueueItem> {
    let first = queue.pop_front()?;
    let QueueItem::Chunk(mut job) = first else {
        return Some(first);
    };
    let queued: usize = queue
        .iter()
        .map(|item| match item {
            QueueItem::Chunk(c) => c.chunk.samples.len(),
            QueueItem::SystemCommitted(_) => 0,
        })
        .sum();
    if queued <= backlog_samples {
        return Some(QueueItem::Chunk(job));
    }

    let mut i = 0;
    while i < queue.len() {
        let same_source_len = match &queue[i] {
            QueueItem::Chunk(next) if next.source == job.source => Some(next.chunk.samples.len()),
            _ => None,
        };
        match same_source_len {
            None => i += 1,
            Some(len) if job.chunk.samples.len() + len > max_merge_samples => break,
            Some(_) => {
                if let Some(QueueItem::Chunk(next)) = queue.remove(i) {
                    job.chunk.samples.extend(next.chunk.samples);
                    job.chunk.end_ms = next.chunk.end_ms;
                }
            }
        }
    }
    Some(QueueItem::Chunk(job))
}

/// A microphone segment is dropped as echo when it overlaps system segments
/// in time and its words are at least this similar (token Jaccard) to them.
pub const ECHO_SIMILARITY: f32 = 0.6;

/// How long system segments are kept for comparison after they end.
const SYSTEM_KEEP_MS: u64 = 60_000;

/// The distinct lower-case words of `text`, punctuation ignored.
pub fn tokens(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Size of the intersection over size of the union (0 when both are empty).
pub fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f32 {
    let union = a.union(b).count();
    if union == 0 {
        return 0.0;
    }
    a.intersection(b).count() as f32 / union as f32
}

fn overlaps(a: &MeetingSegment, b: &MeetingSegment) -> bool {
    a.start_ms < b.end_ms && b.start_ms < a.end_ms
}

/// Whether `mic` repeats system audio it overlaps. The two sources are cut
/// at different places, so the mic text is compared with each overlapping
/// system segment and with all of them together; the best match counts.
pub fn is_echo(mic: &MeetingSegment, system: &[MeetingSegment]) -> bool {
    let mic_tokens = tokens(&mic.text);
    if mic_tokens.is_empty() {
        return false;
    }
    let overlapping: Vec<HashSet<String>> = system
        .iter()
        .filter(|s| overlaps(mic, s))
        .map(|s| tokens(&s.text))
        .collect();
    if overlapping.is_empty() {
        return false;
    }
    let combined: HashSet<String> = overlapping.iter().flatten().cloned().collect();
    overlapping
        .iter()
        .chain(std::iter::once(&combined))
        .any(|sys| jaccard(&mic_tokens, sys) >= ECHO_SIMILARITY)
}

/// Holds microphone segments back until the system audio covering them has
/// been transcribed, then lets through the ones that are not echo.
#[derive(Debug, Default)]
pub struct EchoGuard {
    held: Vec<MeetingSegment>,
    system: Vec<MeetingSegment>,
    committed_ms: u64,
}

impl EchoGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Remember a transcribed system segment for comparison.
    pub fn add_system(&mut self, segment: MeetingSegment) {
        self.system.push(segment);
    }

    /// Hold a transcribed mic segment; returns whatever can be released now.
    pub fn hold_mic(&mut self, segment: MeetingSegment) -> Vec<MeetingSegment> {
        self.held.push(segment);
        self.release()
    }

    /// System audio up to `ms` has been transcribed; returns the mic
    /// segments that are now safe to keep.
    pub fn system_committed(&mut self, ms: u64) -> Vec<MeetingSegment> {
        self.committed_ms = self.committed_ms.max(ms);
        self.release()
    }

    /// The meeting is over: release everything still held.
    pub fn finish(&mut self) -> Vec<MeetingSegment> {
        self.committed_ms = u64::MAX;
        self.release()
    }

    fn release(&mut self) -> Vec<MeetingSegment> {
        let committed = self.committed_ms;
        let (ready, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|s| s.end_ms <= committed);
        self.held = waiting;

        let mut kept = Vec::with_capacity(ready.len());
        for segment in ready {
            if is_echo(&segment, &self.system) {
                debug!(
                    "Dropping mic segment {}ms..{}ms as echo of system audio",
                    segment.start_ms, segment.end_ms
                );
            } else {
                kept.push(segment);
            }
        }

        let horizon = self
            .held
            .iter()
            .map(|s| s.start_ms)
            .min()
            .unwrap_or(committed)
            .min(committed);
        self.system
            .retain(|s| s.end_ms.saturating_add(SYSTEM_KEEP_MS) >= horizon);
        kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(source: Source, start_ms: u64, end_ms: u64) -> QueueItem {
        let samples = vec![0.1; ((end_ms - start_ms) * 16) as usize];
        QueueItem::Chunk(SourcedChunk {
            source,
            chunk: AudioChunk {
                start_ms,
                end_ms,
                samples,
            },
        })
    }

    fn seg(start_ms: u64, end_ms: u64, text: &str) -> MeetingSegment {
        MeetingSegment {
            id: 0,
            meeting_id: 1,
            start_ms,
            end_ms,
            text: text.to_string(),
            speaker: None,
            speaker_id: None,
        }
    }

    #[test]
    fn speaker_is_only_set_when_sources_are_separate() {
        assert_eq!(Source::Mic.speaker(true).as_deref(), Some("you"));
        assert_eq!(Source::System.speaker(true).as_deref(), Some("others"));
        assert_eq!(Source::Mic.speaker(false), None);
    }

    #[test]
    fn aligner_pads_the_stalled_source() {
        let mut a = ClockAligner::new(100);
        a.record(Source::Mic, 100);
        assert_eq!(a.take_gap(), None, "within the lag budget");
        a.record(Source::Mic, 1);
        assert_eq!(a.take_gap(), Some((Source::System, 101)));
        assert_eq!(a.take_gap(), None, "padding is counted");
        a.record(Source::System, 250);
        assert_eq!(a.take_gap(), Some((Source::Mic, 250)));
    }

    #[test]
    fn next_job_takes_the_front_without_a_backlog() {
        let mut q = VecDeque::from([
            chunk(Source::Mic, 0, 3_000),
            chunk(Source::Mic, 3_000, 6_000),
        ]);
        let job = next_job(&mut q, 16_000 * 20, 16_000 * 30).unwrap();
        assert_eq!(job, chunk(Source::Mic, 0, 3_000));
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn next_job_merges_same_source_chunks_when_behind() {
        let mut q = VecDeque::from([
            chunk(Source::Mic, 0, 4_000),
            chunk(Source::System, 1_000, 5_000),
            QueueItem::SystemCommitted(5_000),
            chunk(Source::Mic, 4_000, 8_000),
            chunk(Source::Mic, 9_000, 12_000),
            chunk(Source::Mic, 12_000, 20_000),
        ]);
        // Behind (more than 5 s queued), merge cap 12 s.
        let job = next_job(&mut q, 16_000 * 5, 16_000 * 12).unwrap();
        let QueueItem::Chunk(job) = job else {
            panic!("expected a chunk")
        };
        assert_eq!(job.source, Source::Mic);
        assert_eq!((job.chunk.start_ms, job.chunk.end_ms), (0, 12_000));
        assert_eq!(job.chunk.samples.len(), 11_000 * 16, "audio is joined");
        // Nothing was dropped: the system chunk and watermark stay in order,
        // and the chunk past the cap is still queued.
        assert_eq!(
            q,
            VecDeque::from([
                chunk(Source::System, 1_000, 5_000),
                QueueItem::SystemCommitted(5_000),
                chunk(Source::Mic, 12_000, 20_000),
            ])
        );
    }

    #[test]
    fn next_job_passes_watermarks_through() {
        let mut q = VecDeque::from([QueueItem::SystemCommitted(3_000)]);
        assert_eq!(
            next_job(&mut q, 0, 0),
            Some(QueueItem::SystemCommitted(3_000))
        );
        assert_eq!(next_job(&mut q, 0, 0), None);
    }

    #[test]
    fn similarity_ignores_case_and_punctuation() {
        let a = tokens("Hello, WORLD! Hello?");
        assert_eq!(a, tokens("hello world"));
        assert_eq!(jaccard(&a, &tokens("world hello")), 1.0);
        assert_eq!(jaccard(&tokens(""), &tokens("")), 0.0);
        assert!((jaccard(&tokens("a b c d"), &tokens("a b")) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn echo_needs_both_overlap_and_similar_text() {
        let system = [seg(0, 5_000, "We should ship the release on Friday.")];
        // The mic heard the speakers.
        assert!(is_echo(
            &seg(500, 5_500, "we should ship the release on friday"),
            &system
        ));
        // Same words, but not at the same time.
        assert!(!is_echo(
            &seg(6_000, 9_000, "we should ship the release on friday"),
            &system
        ));
        // At the same time, but the user said something else.
        assert!(!is_echo(&seg(1_000, 4_000, "sounds good to me"), &system));
        assert!(!is_echo(&seg(1_000, 4_000, "   "), &system));
    }

    #[test]
    fn echo_spanning_two_system_segments_is_caught() {
        let system = [
            seg(0, 3_000, "the budget is approved"),
            seg(3_000, 6_000, "and hiring starts next month"),
        ];
        assert!(is_echo(
            &seg(
                1_000,
                6_000,
                "the budget is approved and hiring starts next month"
            ),
            &system
        ));
    }

    #[test]
    fn guard_holds_mic_until_system_is_committed() {
        let mut g = EchoGuard::new();
        assert!(g.hold_mic(seg(0, 4_000, "hi there everyone")).is_empty());
        assert!(
            g.system_committed(3_000).is_empty(),
            "system not past 4 s yet"
        );
        let out = g.system_committed(4_500);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].text, "hi there everyone");

        // Already committed past it: released straight away.
        assert_eq!(g.hold_mic(seg(1_000, 4_000, "again")).len(), 1);
    }

    #[test]
    fn guard_drops_echo_and_keeps_real_speech() {
        let mut g = EchoGuard::new();
        g.add_system(seg(0, 5_000, "can everyone see my screen"));
        assert!(g
            .hold_mic(seg(200, 5_200, "Can everyone see my screen?"))
            .is_empty());
        assert!(g.hold_mic(seg(5_200, 7_000, "yes I can")).is_empty());
        let out = g.system_committed(7_000);
        let texts: Vec<_> = out.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["yes I can"]);
    }

    #[test]
    fn guard_finish_releases_everything_held() {
        let mut g = EchoGuard::new();
        g.hold_mic(seg(0, 4_000, "one"));
        g.hold_mic(seg(4_000, 8_000, "two"));
        assert_eq!(g.finish().len(), 2);
        assert!(g.finish().is_empty());
    }
}
