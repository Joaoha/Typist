//! Mixes the microphone and system-audio streams (both already 16 kHz mono)
//! into one stream for the chunker.
//!
//! Pure logic, unit-tested. The two sources arrive in independently sized
//! bursts, so each is queued and samples are emitted only once both sides
//! have them. A source can also stop delivering entirely: WASAPI loopback
//! sends no packets while nothing is playing. When one side runs more than
//! `max_lag` samples ahead, its backlog is emitted with silence for the other
//! side so the transcript never stalls behind a quiet source.

use std::collections::VecDeque;

/// Sum two samples and clamp to the valid range. Summing (rather than
/// averaging) keeps a lone speaker at full level when the other side is
/// silent, which matters more for recognition than the rare clip.
pub fn mix_sample(a: f32, b: f32) -> f32 {
    (a + b).clamp(-1.0, 1.0)
}

#[derive(Debug)]
pub struct StreamMixer {
    mic: VecDeque<f32>,
    /// `None` when the meeting records the microphone only.
    system: Option<VecDeque<f32>>,
    max_lag: usize,
}

impl StreamMixer {
    pub fn new(with_system: bool, max_lag: usize) -> Self {
        Self {
            mic: VecDeque::new(),
            system: with_system.then(VecDeque::new),
            max_lag,
        }
    }

    pub fn push_mic(&mut self, samples: &[f32]) {
        self.mic.extend(samples.iter().copied());
    }

    /// Ignored for mic-only meetings.
    pub fn push_system(&mut self, samples: &[f32]) {
        if let Some(sys) = self.system.as_mut() {
            sys.extend(samples.iter().copied());
        }
    }

    /// Emit every sample that is ready: the overlap of both queues, plus a
    /// leading source's backlog once it exceeds `max_lag`.
    pub fn drain(&mut self) -> Vec<f32> {
        let Some(sys) = self.system.as_mut() else {
            return self.mic.drain(..).collect();
        };

        let n = self.mic.len().min(sys.len());
        let mut out: Vec<f32> = self
            .mic
            .drain(..n)
            .zip(sys.drain(..n))
            .map(|(m, s)| mix_sample(m, s))
            .collect();

        // At most one queue is non-empty now.
        if self.mic.len() > self.max_lag {
            out.extend(self.mic.drain(..).map(|m| mix_sample(m, 0.0)));
        } else if sys.len() > self.max_lag {
            out.extend(sys.drain(..).map(|s| mix_sample(0.0, s)));
        }
        out
    }

    /// Emit everything left, padding the shorter side with silence.
    pub fn flush(&mut self) -> Vec<f32> {
        let mut out = self.drain();
        out.extend(self.mic.drain(..).map(|m| mix_sample(m, 0.0)));
        if let Some(sys) = self.system.as_mut() {
            out.extend(sys.drain(..).map(|s| mix_sample(0.0, s)));
        }
        out
    }

    /// Samples currently queued (mic, system).
    #[cfg(test)]
    pub fn pending(&self) -> (usize, usize) {
        (self.mic.len(), self.system.as_ref().map_or(0, |s| s.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_sample_sums_and_clamps() {
        assert_eq!(mix_sample(0.25, 0.5), 0.75);
        assert_eq!(mix_sample(0.9, 0.9), 1.0);
        assert_eq!(mix_sample(-0.9, -0.9), -1.0);
        assert_eq!(mix_sample(0.3, 0.0), 0.3);
    }

    #[test]
    fn mic_only_passes_through() {
        let mut m = StreamMixer::new(false, 100);
        m.push_mic(&[0.1, 0.2, 0.3]);
        m.push_system(&[0.9; 10]); // ignored
        assert_eq!(m.drain(), vec![0.1, 0.2, 0.3]);
        assert_eq!(m.pending(), (0, 0));
        assert!(m.flush().is_empty());
    }

    #[test]
    fn mixes_only_the_overlap() {
        let mut m = StreamMixer::new(true, 100);
        m.push_mic(&[0.1, 0.1, 0.1, 0.1]);
        m.push_system(&[0.2, 0.2]);
        let out = m.drain();
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|&s| (s - 0.3).abs() < 1e-6));
        assert_eq!(m.pending(), (2, 0));

        m.push_system(&[0.5, 0.5, 0.5]);
        let out = m.drain();
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|&s| (s - 0.6).abs() < 1e-6));
        assert_eq!(m.pending(), (0, 1));
    }

    #[test]
    fn leading_source_flushes_with_silence_after_max_lag() {
        let mut m = StreamMixer::new(true, 4);
        m.push_mic(&[0.1; 4]);
        assert!(m.drain().is_empty(), "within lag budget: wait for system");
        m.push_mic(&[0.1]);
        let out = m.drain();
        assert_eq!(out, vec![0.1; 5], "over budget: emit mic alone");
        assert_eq!(m.pending(), (0, 0));

        // Works the other way round too (mic stalled, system playing).
        m.push_system(&[0.2; 6]);
        assert_eq!(m.drain(), vec![0.2; 6]);
    }

    #[test]
    fn flush_pads_the_shorter_side() {
        let mut m = StreamMixer::new(true, 1000);
        m.push_mic(&[0.1, 0.1, 0.1]);
        m.push_system(&[0.2]);
        let out = m.flush();
        assert_eq!(out.len(), 3);
        assert!((out[0] - 0.3).abs() < 1e-6);
        assert!((out[1] - 0.1).abs() < 1e-6);
        assert_eq!(m.pending(), (0, 0));
    }

    #[test]
    fn total_length_is_preserved() {
        let mut m = StreamMixer::new(true, 50);
        let mut emitted = 0;
        for i in 0..100 {
            m.push_mic(&vec![0.0; 7 + i % 5]);
            if i % 3 == 0 {
                m.push_system(&[0.0; 20]);
            }
            emitted += m.drain().len();
        }
        emitted += m.flush().len();
        let mic_total: usize = (0..100).map(|i| 7 + i % 5).sum();
        let sys_total: usize = (0..100).filter(|i| i % 3 == 0).count() * 20;
        // Overlapping samples are merged, so output length is at least the
        // longer stream and at most the sum of both.
        assert!(emitted >= mic_total.max(sys_total));
        assert!(emitted <= mic_total + sys_total);
    }
}
