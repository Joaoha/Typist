//! Splits a continuous 16 kHz mono meeting stream into transcription chunks.
//!
//! Pure logic (no audio devices, no threads) so it can be unit-tested. The
//! rules, from the meeting-mode spec:
//! - once a chunk is at least `min_secs` long, cut at the first quiet stretch
//!   (`quiet_secs` of frames whose RMS is below `quiet_rms`);
//! - if no quiet stretch shows up, hard-cut at `max_secs`;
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
    /// A chunk may be cut at a quiet stretch once it is at least this long.
    pub min_secs: f32,
    /// A chunk is always cut at this length.
    pub max_secs: f32,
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
            min_secs: 25.0,
            max_secs: 45.0,
            quiet_secs: 0.6,
            quiet_rms: 0.01,
            min_voiced_secs: 0.3,
        }
    }
}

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
    /// How many samples of `buf` have been analysed (always whole frames).
    analysed: usize,
    /// Absolute sample offset of `buf[0]` from the start of the meeting.
    chunk_start: u64,
    /// Length of the quiet run ending at `analysed`, in samples.
    quiet_run: usize,
    /// Non-quiet samples seen in the current chunk.
    voiced: usize,
}

impl Chunker {
    pub fn new(cfg: ChunkerConfig) -> Self {
        assert!(cfg.frame_len > 0, "frame_len must be > 0");
        assert!(cfg.sample_rate > 0, "sample_rate must be > 0");
        Self {
            cfg,
            buf: Vec::new(),
            analysed: 0,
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

    /// Total samples pushed so far (including those already emitted).
    #[cfg(test)]
    pub fn position_samples(&self) -> u64 {
        self.chunk_start + self.buf.len() as u64
    }

    /// Feed samples; returns any chunks that became complete.
    pub fn push(&mut self, samples: &[f32]) -> Vec<AudioChunk> {
        self.buf.extend_from_slice(samples);
        let mut out = Vec::new();

        let frame = self.cfg.frame_len;
        let min_len = self.secs_to_samples(self.cfg.min_secs);
        let max_len = self.secs_to_samples(self.cfg.max_secs).max(frame);
        let quiet_len = self.secs_to_samples(self.cfg.quiet_secs);

        while self.analysed + frame <= self.buf.len() {
            let level = rms(&self.buf[self.analysed..self.analysed + frame]);
            self.analysed += frame;
            if level < self.cfg.quiet_rms {
                self.quiet_run += frame;
            } else {
                self.quiet_run = 0;
                self.voiced += frame;
            }

            let len = self.analysed;
            let pause = len >= min_len && self.quiet_run >= quiet_len;
            if pause || len >= max_len {
                if let Some(chunk) = self.cut(len) {
                    out.push(chunk);
                }
            }
        }
        out
    }

    /// Flush whatever is buffered (the meeting has ended).
    pub fn finish(&mut self) -> Option<AudioChunk> {
        // Account for a trailing partial frame.
        if self.analysed < self.buf.len() {
            let tail = &self.buf[self.analysed..];
            if rms(tail) >= self.cfg.quiet_rms {
                self.voiced += tail.len();
            }
            self.analysed = self.buf.len();
        }
        if self.buf.is_empty() {
            return None;
        }
        let len = self.buf.len();
        self.cut(len)
    }

    /// Remove the first `len` samples as a chunk. Returns `None` (but still
    /// advances the clock) when the chunk is effectively silent.
    fn cut(&mut self, len: usize) -> Option<AudioChunk> {
        let samples: Vec<f32> = self.buf.drain(..len).collect();
        let start = self.chunk_start;
        let end = start + len as u64;
        self.chunk_start = end;
        self.analysed -= len;
        let voiced = self.voiced;
        self.quiet_run = 0;
        self.voiced = 0;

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
        // 10 s speech, pause (too early to cut), 20 s speech, pause, 5 s speech
        let chunks = push_all(
            &mut c,
            &[
                tone(10.0),
                silence(1.0),
                tone(20.0),
                silence(1.0),
                tone(5.0),
            ],
        );
        assert_eq!(chunks.len(), 1, "one cut at the pause after 25 s");
        let first = &chunks[0];
        assert_eq!(first.start_ms, 0);
        // Cut lands inside the second pause (31 s .. 32 s), after quiet_secs.
        assert!(
            first.end_ms > 31_000 && first.end_ms <= 32_000,
            "end_ms = {}",
            first.end_ms
        );
        assert_eq!(first.samples.len() as u64, first.end_ms * 16);

        let tail = c.finish().expect("tail with speech");
        assert_eq!(tail.start_ms, first.end_ms);
        assert_eq!(tail.end_ms, 37_000);
    }

    #[test]
    fn hard_cuts_at_max_length_without_pauses() {
        let mut c = Chunker::new(ChunkerConfig::default());
        let chunks = push_all(&mut c, &[tone(100.0)]);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].start_ms, 0);
        assert_eq!(chunks[0].end_ms, 45_000);
        assert_eq!(chunks[1].start_ms, 45_000);
        assert_eq!(chunks[1].end_ms, 90_000);
        let tail = c.finish().expect("10 s tail");
        assert_eq!((tail.start_ms, tail.end_ms), (90_000, 100_000));
    }

    #[test]
    fn drops_silent_chunks_but_keeps_the_clock() {
        let mut c = Chunker::new(ChunkerConfig::default());
        // 60 s of silence: cut after 25 s + pause, then again, all dropped.
        let chunks = push_all(&mut c, &[silence(60.0), tone(3.0)]);
        assert!(chunks.is_empty(), "silent chunks are dropped");
        let tail = c.finish().expect("speech tail");
        assert!(tail.end_ms == 63_000, "end_ms = {}", tail.end_ms);
        assert!(
            tail.start_ms >= 25_000,
            "clock advanced past dropped chunks"
        );
        assert_eq!(
            tail.samples.len() as u64,
            (tail.end_ms - tail.start_ms) * 16
        );
    }

    #[test]
    fn finish_on_silence_returns_none() {
        let mut c = Chunker::new(ChunkerConfig::default());
        assert!(c.push(&silence(5.0)).is_empty());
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
}
