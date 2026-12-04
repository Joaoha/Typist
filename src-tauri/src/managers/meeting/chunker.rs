//! Splits a continuous 16 kHz mono meeting stream into transcription chunks.
//!
//! Pure logic (no audio devices, no threads) so it can be unit-tested. The
//! rules are tuned for a transcript that reads as live, a few seconds behind
//! the speaker:
//! - once a chunk is at least `min_secs` long, cut at the first pause
//!   (`quiet_secs` of frames whose RMS is below `quiet_rms`);
//! - if no pause shows up, hard-cut by `max_secs`, at the quietest frame of
//!   the last `hard_cut_lookback_secs` so the cut falls between words rather
//!   than through one;
//! - drop chunks that are effectively silent (less than `min_voiced_secs` of
//!   non-quiet audio), so the model is not asked to transcribe silence (which
//!   makes Whisper hallucinate "Thank you." and friends).
//!
//! Time stamps are derived from the sample count, so a dropped silent chunk
//! still advances the clock and later segments keep their real offsets.

/// Tuning knobs for [`Chunker`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChunkerConfig {
    pub sample_rate: u32,
    /// Analysis frame length in samples (30 ms at 16 kHz = 480).
    pub frame_len: usize,
    /// A chunk may be cut at a pause once it is at least this long.
    pub min_secs: f32,
    /// A chunk is always cut by this length.
    pub max_secs: f32,
    /// How far back from `max_secs` a hard cut looks for the quietest frame.
    pub hard_cut_lookback_secs: f32,
    /// How long the audio must stay quiet to count as a pause.
    pub quiet_secs: f32,
    /// Frames with RMS below this are "quiet".
    pub quiet_rms: f32,
    /// Chunks with less non-quiet audio than this are dropped as silent.
    pub min_voiced_secs: f32,
}

impl Default for ChunkerConfig {
    fn default() -> Self {
        Self {
            sample_rate: 16_000,
            frame_len: 480,
            min_secs: 3.0,
            max_secs: 12.0,
            hard_cut_lookback_secs: 1.5,
            quiet_secs: 0.35,
            quiet_rms: 0.01,
            min_voiced_secs: 0.3,
        }
    }
}

/// On a hard cut, an earlier frame is only preferred over a later one when
/// it is clearly quieter (by this factor), so steady audio is cut at
/// `max_secs` rather than wherever rounding noise happens to dip.
const HARD_CUT_PREFERENCE: f32 = 0.9;

/// A finished chunk of audio with its position in the meeting.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioChunk {
    pub start_ms: u64,
    pub end_ms: u64,
    pub samples: Vec<f32>,
}

/// Root-mean-square level of a block of samples (0.0 for an empty block).
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    (sum / samples.len() as f32).sqrt()
}

#[derive(Debug)]
pub struct Chunker {
    cfg: ChunkerConfig,
    /// Samples of the chunk currently being built.
    buf: Vec<f32>,
    /// RMS of each analysed frame of `buf` (`levels.len() * frame_len`
    /// samples have been analysed).
    levels: Vec<f32>,
    /// Absolute sample offset of `buf[0]` from the start of the meeting.
    chunk_start: u64,
    /// Length of the quiet run ending at the last analysed frame, in samples.
    quiet_run: usize,
    /// Non-quiet samples among the analysed frames of the current chunk.
    voiced: usize,
}

impl Chunker {
    pub fn new(cfg: ChunkerConfig) -> Self {
        assert!(cfg.frame_len > 0, "frame_len must be > 0");
        assert!(cfg.sample_rate > 0, "sample_rate must be > 0");
        Self {
            cfg,
            buf: Vec::new(),
            levels: Vec::new(),
            chunk_start: 0,
            quiet_run: 0,
            voiced: 0,
        }
    }

    fn secs_to_samples(&self, secs: f32) -> usize {
        (secs * self.cfg.sample_rate as f32).round() as usize
    }

    fn samples_to_ms(&self, samples: u64) -> u64 {
        samples * 1000 / self.cfg.sample_rate as u64
    }

    fn is_quiet(&self, level: f32) -> bool {
        level < self.cfg.quiet_rms
    }

    /// Total samples pushed so far (including those already emitted).
    #[cfg(test)]
    pub fn position_samples(&self) -> u64 {
        self.chunk_start + self.buf.len() as u64
    }

    /// Everything before this offset (ms) has been cut, either emitted as a
    /// chunk or dropped as silence. No later chunk starts before it.
    pub fn committed_ms(&self) -> u64 {
        self.samples_to_ms(self.chunk_start)
    }

    /// Feed samples; returns any chunks that became complete.
    pub fn push(&mut self, samples: &[f32]) -> Vec<AudioChunk> {
        self.buf.extend_from_slice(samples);
        let mut out = Vec::new();

        let frame = self.cfg.frame_len;
        let min_len = self.secs_to_samples(self.cfg.min_secs);
        let max_len = self.secs_to_samples(self.cfg.max_secs).max(frame);
        let quiet_len = self.secs_to_samples(self.cfg.quiet_secs);

        while (self.levels.len() + 1) * frame <= self.buf.len() {
            let at = self.levels.len() * frame;
            let level = rms(&self.buf[at..at + frame]);
            self.levels.push(level);
            if self.is_quiet(level) {
                self.quiet_run += frame;
            } else {
                self.quiet_run = 0;
                self.voiced += frame;
            }

            let len = self.levels.len() * frame;
            if len >= min_len && self.quiet_run >= quiet_len {
                out.extend(self.cut_frames(self.levels.len()));
            } else if len >= max_len {
                let frames = self.hard_cut_frames();
                out.extend(self.cut_frames(frames));
            }
        }
        out
    }

    /// How many frames a hard cut keeps: up to and including the quietest
    /// frame in the lookback window (the latest frame unless an earlier one
    /// is clearly quieter).
    fn hard_cut_frames(&self) -> usize {
        let n = self.levels.len();
        let lookback = self
            .secs_to_samples(self.cfg.hard_cut_lookback_secs)
            .div_ceil(self.cfg.frame_len);
        let first = n.saturating_sub(lookback.max(1));
        let mut best = n - 1;
        for i in (first..n - 1).rev() {
            if self.levels[i] < self.levels[best] * HARD_CUT_PREFERENCE {
                best = i;
            }
        }
        best + 1
    }

    /// Flush whatever is buffered (the meeting has ended).
    pub fn finish(&mut self) -> Option<AudioChunk> {
        if self.buf.is_empty() {
            return None;
        }
        // Account for a trailing partial frame.
        let analysed = self.levels.len() * self.cfg.frame_len;
        let tail = &self.buf[analysed..];
        let tail_voiced = if !tail.is_empty() && !self.is_quiet(rms(tail)) {
            tail.len()
        } else {
            0
        };
        let voiced = self.voiced + tail_voiced;
        let samples = std::mem::take(&mut self.buf);
        self.levels.clear();
        self.quiet_run = 0;
        self.voiced = 0;
        self.emit(samples, voiced)
    }

    /// Remove the first `frames` analysed frames as a chunk, and carry the
    /// analysis of the frames after the cut over to the next chunk.
    fn cut_frames(&mut self, frames: usize) -> Option<AudioChunk> {
        let len = frames * self.cfg.frame_len;
        let samples: Vec<f32> = self.buf.drain(..len).collect();
        let cut_levels: Vec<f32> = self.levels.drain(..frames).collect();
        let voiced = cut_levels.iter().filter(|&&l| !self.is_quiet(l)).count() * self.cfg.frame_len;

        self.voiced =
            self.levels.iter().filter(|&&l| !self.is_quiet(l)).count() * self.cfg.frame_len;
        self.quiet_run = self
            .levels
            .iter()
            .rev()
            .take_while(|&&l| self.is_quiet(l))
            .count()
            * self.cfg.frame_len;
        self.emit(samples, voiced)
    }

    /// Advance the clock past `samples` and return them as a chunk, or
    /// `None` when they are effectively silent.
    fn emit(&mut self, samples: Vec<f32>, voiced: usize) -> Option<AudioChunk> {
        let start = self.chunk_start;
        let end = start + samples.len() as u64;
        self.chunk_start = end;
        if voiced < self.secs_to_samples(self.cfg.min_voiced_secs) {
            return None;
        }
        Some(AudioChunk {
            start_ms: self.samples_to_ms(start),
            end_ms: self.samples_to_ms(end),
            samples,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: usize = 16_000;

    fn tone(secs: f32) -> Vec<f32> {
        let n = (secs * SR as f32) as usize;
        (0..n)
            .map(|i| 0.3 * (i as f32 * 440.0 * std::f32::consts::TAU / SR as f32).sin())
            .collect()
    }

    fn silence(secs: f32) -> Vec<f32> {
        vec![0.0; (secs * SR as f32) as usize]
    }

    fn push_all(c: &mut Chunker, parts: &[Vec<f32>]) -> Vec<AudioChunk> {
        let mut out = Vec::new();
        for p in parts {
            // Feed in odd-sized blocks to exercise partial-frame handling.
            for block in p.chunks(1234) {
                out.extend(c.push(block));
            }
        }
        out
    }

    #[test]
    fn rms_of_empty_and_constant() {
        assert_eq!(rms(&[]), 0.0);
        assert!((rms(&[0.5, -0.5, 0.5, -0.5]) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn cuts_at_first_pause_after_min_length() {
        let mut c = Chunker::new(ChunkerConfig::default());
        // 1 s speech, pause (too early to cut), 3 s speech, pause, 2 s speech
        let chunks = push_all(
            &mut c,
            &[tone(1.0), silence(1.0), tone(3.0), silence(1.0), tone(2.0)],
        );
        assert_eq!(chunks.len(), 1, "one cut at the pause after 3 s");
        let first = &chunks[0];
        assert_eq!(first.start_ms, 0);
        // Cut lands inside the second pause (5 s .. 6 s), after quiet_secs.
        assert!(
            first.end_ms >= 5_350 && first.end_ms < 5_500,
            "end_ms = {}",
            first.end_ms
        );
        assert_eq!(first.samples.len() as u64, first.end_ms * 16);

        let tail = c.finish().expect("tail with speech");
        assert_eq!(tail.start_ms, first.end_ms);
        assert_eq!(tail.end_ms, 8_000);
    }

    #[test]
    fn hard_cuts_at_max_length_without_pauses() {
        let mut c = Chunker::new(ChunkerConfig::default());
        let chunks = push_all(&mut c, &[tone(30.0)]);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].start_ms, 0);
        assert_eq!(chunks[0].end_ms, 12_000);
        assert_eq!(chunks[1].start_ms, 12_000);
        assert_eq!(chunks[1].end_ms, 24_000);
        let tail = c.finish().expect("6 s tail");
        assert_eq!((tail.start_ms, tail.end_ms), (24_000, 30_000));
    }

    #[test]
    fn hard_cut_prefers_the_quietest_frame_near_the_limit() {
        let mut c = Chunker::new(ChunkerConfig::default());
        // Speech with a dip too short to count as a pause at 11.0 .. 11.15 s:
        // the hard cut lands in the dip instead of at 12 s, mid-word.
        let quiet: Vec<f32> = tone(0.15).iter().map(|s| s * 0.01).collect();
        let chunks = push_all(&mut c, &[tone(11.0), quiet, tone(10.0)]);
        assert_eq!(chunks.len(), 1);
        let first = &chunks[0];
        assert!(
            first.end_ms > 11_000 && first.end_ms <= 11_180,
            "end_ms = {}",
            first.end_ms
        );
        assert_eq!(first.samples.len() as u64, first.end_ms * 16);

        // The frames after the cut were carried over, not lost.
        let tail = c.finish().expect("tail");
        assert_eq!(tail.start_ms, first.end_ms);
        assert_eq!(tail.end_ms, 21_150);
        assert_eq!(c.committed_ms(), 21_150);
    }

    #[test]
    fn hard_cut_never_looks_back_past_the_lookback_window() {
        let mut c = Chunker::new(ChunkerConfig::default());
        // A dip at 5 s is outside the last 1.5 s before 12 s, so it is ignored.
        let quiet: Vec<f32> = tone(0.15).iter().map(|s| s * 0.01).collect();
        let chunks = push_all(&mut c, &[tone(5.0), quiet, tone(10.0)]);
        assert_eq!(chunks[0].end_ms, 12_000);
    }

    #[test]
    fn drops_silent_chunks_but_keeps_the_clock() {
        let mut c = Chunker::new(ChunkerConfig::default());
        // 10 s of silence: cut every 3 s, all dropped.
        let chunks = push_all(&mut c, &[silence(10.0), tone(3.0)]);
        assert!(chunks.is_empty(), "silent chunks are dropped");
        assert_eq!(c.committed_ms(), 9_000, "dropped chunks still advance");
        let tail = c.finish().expect("speech tail");
        assert_eq!(tail.end_ms, 13_000);
        assert_eq!(tail.start_ms, 9_000, "clock advanced past dropped chunks");
        assert_eq!(
            tail.samples.len() as u64,
            (tail.end_ms - tail.start_ms) * 16
        );
    }

    #[test]
    fn short_utterance_is_emitted_within_min_length_and_a_pause() {
        let mut c = Chunker::new(ChunkerConfig::default());
        let chunks = push_all(&mut c, &[tone(1.0), silence(3.0)]);
        assert_eq!(
            chunks.len(),
            1,
            "a lone 'yes' does not wait for more speech"
        );
        assert_eq!(chunks[0].start_ms, 0);
        assert!(chunks[0].end_ms <= 3_030, "end_ms = {}", chunks[0].end_ms);
    }

    #[test]
    fn finish_on_silence_returns_none() {
        let mut c = Chunker::new(ChunkerConfig::default());
        assert!(c.push(&silence(2.0)).is_empty());
        assert!(c.finish().is_none());
        assert!(c.finish().is_none(), "finish is idempotent");
    }

    #[test]
    fn finish_counts_partial_frame() {
        let mut c = Chunker::new(ChunkerConfig {
            min_voiced_secs: 0.0,
            ..ChunkerConfig::default()
        });
        assert!(c.push(&tone(0.01)).is_empty()); // 160 samples < one frame
        let tail = c.finish().expect("short tail kept");
        assert_eq!(tail.samples.len(), 160);
        assert_eq!(tail.end_ms, 10);
    }

    #[test]
    fn position_tracks_all_samples() {
        let mut c = Chunker::new(ChunkerConfig::default());
        push_all(&mut c, &[tone(50.0)]);
        assert_eq!(c.position_samples(), 50 * SR as u64);
    }

    #[test]
    fn every_sample_lands_in_exactly_one_chunk() {
        let mut c = Chunker::new(ChunkerConfig {
            min_voiced_secs: 0.0,
            ..ChunkerConfig::default()
        });
        let quiet: Vec<f32> = tone(0.1).iter().map(|s| s * 0.01).collect();
        let parts = [
            tone(11.2),
            quiet.clone(),
            tone(7.0),
            silence(0.5),
            tone(13.0),
            quiet,
            tone(0.7),
        ];
        let total: usize = parts.iter().map(Vec::len).sum();
        let mut chunks = push_all(&mut c, &parts);
        chunks.extend(c.finish());
        let mut at = 0;
        for chunk in &chunks {
            assert_eq!(chunk.start_ms, at, "chunks are contiguous");
            assert!(chunk.end_ms - chunk.start_ms <= 12_000);
            at = chunk.end_ms;
        }
        let emitted: usize = chunks.iter().map(|ch| ch.samples.len()).sum();
        assert_eq!(emitted, total);
    }
}
