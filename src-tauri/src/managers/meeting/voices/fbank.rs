//! Log mel filterbank features for the speaker embedding model, computed the
//! way Kaldi's `compute-fbank-feats` (and `torchaudio.compliance.kaldi.fbank`)
//! does.
//!
//! The parameters are the ones 3D-Speaker trains and runs CAM++ with:
//! `Kaldi.fbank(wav, num_mel_bins=80, sample_frequency=16000, dither=0)` on
//! samples in [-1, 1], then the mean of each mel bin over the utterance is
//! subtracted (`speakerlab/process/processor.py`, `FBank(mean_nor=True)`, in
//! modelscope/3D-Speaker). Everything else is the Kaldi default: 25 ms
//! frames every 10 ms with `snip_edges` (no partial frames), DC offset
//! removed, pre-emphasis 0.97, Povey window, 512-point FFT, power spectrum,
//! mel bins from 20 Hz to the Nyquist frequency, `ln(max(energy, f32::EPSILON))`.

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// Sample rate the features (and the model) expect.
pub const SAMPLE_RATE: usize = 16_000;
/// Mel bins per frame: the model's input width.
pub const NUM_MEL_BINS: usize = 80;
/// 25 ms at 16 kHz.
pub const FRAME_LENGTH: usize = 400;
/// 10 ms at 16 kHz.
pub const FRAME_SHIFT: usize = 160;
/// `FRAME_LENGTH` rounded up to a power of two.
const FFT_SIZE: usize = 512;
const PREEMPHASIS: f32 = 0.97;
const LOW_FREQ: f32 = 20.0;
/// Kaldi's `high_freq = 0` means the Nyquist frequency.
const HIGH_FREQ: f32 = SAMPLE_RATE as f32 / 2.0;

fn mel(freq: f32) -> f32 {
    1127.0 * (1.0 + freq / 700.0).ln()
}

/// One triangular mel filter: the first FFT bin it covers and its weights.
struct MelFilter {
    first: usize,
    weights: Vec<f32>,
}

/// Reusable fbank extractor (the FFT plan, window and mel filters are built
/// once).
pub struct Fbank {
    window: Vec<f32>,
    filters: Vec<MelFilter>,
    fft: Arc<dyn Fft<f32>>,
}

impl Default for Fbank {
    fn default() -> Self {
        Self::new()
    }
}

impl Fbank {
    pub fn new() -> Self {
        // Povey window: a Hann window raised to 0.85.
        let window = (0..FRAME_LENGTH)
            .map(|n| {
                let x = 2.0 * std::f64::consts::PI * n as f64 / (FRAME_LENGTH - 1) as f64;
                (0.5 - 0.5 * x.cos()).powf(0.85) as f32
            })
            .collect();

        // Kaldi `MelBanks`: filters equally spaced on the mel scale, over the
        // FFT bins below Nyquist.
        let fft_bins = FFT_SIZE / 2;
        let bin_width = SAMPLE_RATE as f32 / FFT_SIZE as f32;
        let mel_low = mel(LOW_FREQ);
        let mel_high = mel(HIGH_FREQ);
        let delta = (mel_high - mel_low) / (NUM_MEL_BINS + 1) as f32;
        let filters = (0..NUM_MEL_BINS)
            .map(|b| {
                let left = mel_low + b as f32 * delta;
                let center = left + delta;
                let right = center + delta;
                let mut first = None;
                let mut weights = Vec::new();
                for i in 0..fft_bins {
                    let m = mel(bin_width * i as f32);
                    if m > left && m < right {
                        let w = if m <= center {
                            (m - left) / (center - left)
                        } else {
                            (right - m) / (right - center)
                        };
                        first.get_or_insert(i);
                        weights.push(w);
                    } else if first.is_some() {
                        break;
                    }
                }
                MelFilter {
                    first: first.unwrap_or(0),
                    weights,
                }
            })
            .collect();

        let fft = FftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);
        Self {
            window,
            filters,
            fft,
        }
    }

    /// Frames Kaldi cuts from `samples` samples (`snip_edges`: whole frames
    /// only).
    pub fn num_frames(samples: usize) -> usize {
        if samples < FRAME_LENGTH {
            0
        } else {
            1 + (samples - FRAME_LENGTH) / FRAME_SHIFT
        }
    }

    /// Log mel energies of 16 kHz `samples` in [-1, 1], row-major:
    /// `num_frames(samples.len())` rows of [`NUM_MEL_BINS`].
    pub fn compute(&self, samples: &[f32]) -> Vec<f32> {
        let frames = Self::num_frames(samples.len());
        let mut out = Vec::with_capacity(frames * NUM_MEL_BINS);
        let mut frame = vec![0f32; FRAME_LENGTH];
        let mut buf = vec![Complex::new(0f32, 0f32); FFT_SIZE];
        let mut power = vec![0f32; FFT_SIZE / 2 + 1];

        for f in 0..frames {
            let start = f * FRAME_SHIFT;
            frame.copy_from_slice(&samples[start..start + FRAME_LENGTH]);

            let mean = frame.iter().sum::<f32>() / FRAME_LENGTH as f32;
            frame.iter_mut().for_each(|s| *s -= mean);
            for i in (1..FRAME_LENGTH).rev() {
                frame[i] -= PREEMPHASIS * frame[i - 1];
            }
            frame[0] -= PREEMPHASIS * frame[0];

            for (i, c) in buf.iter_mut().enumerate() {
                let v = if i < FRAME_LENGTH {
                    frame[i] * self.window[i]
                } else {
                    0.0
                };
                *c = Complex::new(v, 0.0);
            }
            self.fft.process(&mut buf);
            for (p, c) in power.iter_mut().zip(buf.iter()) {
                *p = c.norm_sqr();
            }

            for filter in &self.filters {
                let energy: f32 = filter
                    .weights
                    .iter()
                    .zip(&power[filter.first..])
                    .map(|(w, p)| w * p)
                    .sum();
                out.push(energy.max(f32::EPSILON).ln());
            }
        }
        out
    }

    /// [`Self::compute`] followed by subtracting each bin's mean over the
    /// frames, as the model was trained.
    pub fn compute_normalised(&self, samples: &[f32]) -> Vec<f32> {
        let mut features = self.compute(samples);
        subtract_mean(&mut features, NUM_MEL_BINS);
        features
    }
}

/// Subtract each column's mean from a row-major matrix `width` wide.
pub fn subtract_mean(features: &mut [f32], width: usize) {
    if width == 0 || features.len() < width {
        return;
    }
    let rows = features.len() / width;
    let mut means = vec![0f32; width];
    for row in features.chunks_exact(width) {
        for (m, v) in means.iter_mut().zip(row) {
            *m += v;
        }
    }
    means.iter_mut().for_each(|m| *m /= rows as f32);
    for row in features.chunks_exact_mut(width) {
        for (v, m) in row.iter_mut().zip(&means) {
            *v -= m;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, samples: usize) -> Vec<f32> {
        (0..samples)
            .map(|i| {
                0.5 * (2.0 * std::f32::consts::PI * freq * i as f32 / SAMPLE_RATE as f32).sin()
            })
            .collect()
    }

    #[test]
    fn frame_count_follows_kaldi_snip_edges() {
        assert_eq!(Fbank::num_frames(0), 0);
        assert_eq!(Fbank::num_frames(399), 0);
        assert_eq!(Fbank::num_frames(400), 1);
        assert_eq!(Fbank::num_frames(559), 1);
        assert_eq!(Fbank::num_frames(560), 2);
        // One second: 98 frames, as Kaldi and torchaudio give.
        assert_eq!(Fbank::num_frames(16_000), 98);
    }

    #[test]
    fn features_have_eighty_bins_per_frame() {
        let fbank = Fbank::new();
        let samples = tone(440.0, 24_000);
        let features = fbank.compute(&samples);
        assert_eq!(features.len(), Fbank::num_frames(24_000) * NUM_MEL_BINS);
        assert_eq!(features.len(), 148 * 80);
        assert!(features.iter().all(|v| v.is_finite()));
        assert!(fbank.compute(&samples[..100]).is_empty());
    }

    #[test]
    fn every_filter_covers_some_bins() {
        let fbank = Fbank::new();
        assert_eq!(fbank.filters.len(), NUM_MEL_BINS);
        assert!(fbank.filters.iter().all(|f| !f.weights.is_empty()));
        assert!(fbank
            .filters
            .iter()
            .all(|f| f.first + f.weights.len() <= FFT_SIZE / 2));
    }

    #[test]
    fn a_tone_peaks_in_its_own_mel_bin() {
        let fbank = Fbank::new();
        let low = fbank.compute(&tone(300.0, 4_000));
        let high = fbank.compute(&tone(3_000.0, 4_000));
        let argmax = |row: &[f32]| {
            row.iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| i)
                .unwrap()
        };
        assert!(argmax(&low[..80]) < argmax(&high[..80]));
    }

    #[test]
    fn silence_hits_the_log_floor() {
        let fbank = Fbank::new();
        let features = fbank.compute(&vec![0.0; 1_000]);
        assert!(features
            .iter()
            .all(|v| (*v - f32::EPSILON.ln()).abs() < 1e-4));
    }

    #[test]
    fn mean_subtraction_centres_each_bin() {
        let fbank = Fbank::new();
        let features = fbank.compute_normalised(&tone(500.0, 8_000));
        let rows = features.len() / NUM_MEL_BINS;
        for bin in 0..NUM_MEL_BINS {
            let mean: f32 = (0..rows)
                .map(|r| features[r * NUM_MEL_BINS + bin])
                .sum::<f32>()
                / rows as f32;
            assert!(mean.abs() < 1e-3, "bin {bin} mean {mean}");
        }
    }
}
