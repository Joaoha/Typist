//! Online clustering of speaker embeddings: each new embedding joins the
//! most similar voice heard so far, or starts a new one.
//!
//! Similarity is the cosine of the angle between two embeddings (what
//! sherpa-onnx's `SpeakerEmbeddingManager` and 3D-Speaker's verification
//! pipeline use). A voice's centroid is the sum of its L2-normalised
//! embeddings, so every chunk weighs the same and the centroid's direction
//! is their mean.

use std::collections::HashSet;

/// Shortest system-audio chunk that is embedded (1.5 s at 16 kHz). Shorter
/// chunks ("yes", "mm") give embeddings too noisy to place, so their segment
/// keeps the speaker it has.
pub const MIN_VOICE_SAMPLES: usize = 24_000;

/// Longest stretch of a chunk that is embedded (20 s). The meeting worker
/// can merge a backlog into chunks of up to 30 s; the first 20 s say enough
/// about the voice and keep one inference short.
pub const MAX_VOICE_SAMPLES: usize = 320_000;

/// Cosine similarity at or above which a chunk is the same voice as an
/// existing one.
///
/// 0.5 is the decision threshold ModelScope ships for this model
/// (`yesOrno_thr` in iic/speech_campplus_sv_en_voxceleb_16k's
/// `configuration.json`) and sherpa-onnx's default clustering threshold
/// (cosine distance 0.5). Call audio is compressed and short chunks are
/// noisier than verification trials, so a lower value merges different
/// people and a higher one splits one person into several speakers. Tune it
/// here.
pub const SAME_VOICE_THRESHOLD: f32 = 0.5;

/// Cosine similarity at or above which a voice in this meeting is taken to
/// be a remembered voice, and named after it. Stricter than
/// [`SAME_VOICE_THRESHOLD`] (sherpa-onnx's speaker-identification examples
/// use 0.6 for this; the extra margin is because a wrong name is worse than
/// "Speaker n").
pub const REMEMBERED_VOICE_THRESHOLD: f32 = 0.65;

/// Most distinct voices told apart in one meeting. Past this, a chunk joins
/// the closest voice instead of starting a ninth.
pub const MAX_VOICES: usize = 8;

/// `v` scaled to unit length; `None` for a zero (or non-finite) vector.
pub fn normalise(v: &[f32]) -> Option<Vec<f32>> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !norm.is_finite() || norm <= f32::EPSILON {
        return None;
    }
    Some(v.iter().map(|x| x / norm).collect())
}

/// Cosine similarity of two vectors (0 when either is zero or the lengths
/// differ).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na <= f32::EPSILON || nb <= f32::EPSILON {
        return 0.0;
    }
    dot / (na * nb)
}

/// One voice: the running sum of its unit embeddings.
#[derive(Clone, Debug)]
struct Voice {
    sum: Vec<f32>,
    count: u32,
}

/// Where an embedding was placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Index of the voice (0-based, in the order voices were first heard).
    pub index: usize,
    /// The embedding started this voice.
    pub created: bool,
    /// Similarity to the voice it joined (1 for a new voice).
    pub similarity: f32,
}

/// The voices of one meeting.
#[derive(Clone, Debug)]
pub struct VoiceClusters {
    voices: Vec<Voice>,
    threshold: f32,
    max_voices: usize,
}

impl Default for VoiceClusters {
    fn default() -> Self {
        Self::new(SAME_VOICE_THRESHOLD, MAX_VOICES)
    }
}

impl VoiceClusters {
    pub fn new(threshold: f32, max_voices: usize) -> Self {
        Self {
            voices: Vec::new(),
            threshold,
            max_voices: max_voices.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.voices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.voices.is_empty()
    }

    /// How many embeddings voice `index` has absorbed.
    pub fn count(&self, index: usize) -> u32 {
        self.voices.get(index).map_or(0, |v| v.count)
    }

    /// Voice `index`'s centroid, unit length.
    pub fn centroid(&self, index: usize) -> Option<Vec<f32>> {
        normalise(&self.voices.get(index)?.sum)
    }

    /// The most similar voice to `unit` and its similarity.
    fn closest(&self, unit: &[f32]) -> Option<(usize, f32)> {
        self.voices
            .iter()
            .enumerate()
            .map(|(i, v)| (i, cosine(unit, &v.sum)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Place `embedding`: join the closest voice when it is similar enough
    /// (or when no new voice may start), else start a new one. `None` for
    /// an unusable (zero) embedding or one of another dimension.
    pub fn assign(&mut self, embedding: &[f32]) -> Option<Placement> {
        let unit = normalise(embedding)?;
        if let Some(first) = self.voices.first() {
            if first.sum.len() != unit.len() {
                return None;
            }
        }
        match self.closest(&unit) {
            Some((index, similarity))
                if similarity >= self.threshold || self.voices.len() >= self.max_voices =>
            {
                let voice = &mut self.voices[index];
                voice.sum.iter_mut().zip(&unit).for_each(|(s, u)| *s += u);
                voice.count += 1;
                Some(Placement {
                    index,
                    created: false,
                    similarity,
                })
            }
            _ => {
                self.voices.push(Voice {
                    sum: unit,
                    count: 1,
                });
                Some(Placement {
                    index: self.voices.len() - 1,
                    created: true,
                    similarity: 1.0,
                })
            }
        }
    }
}

/// The remembered voice (`(id, centroid)`) most similar to `centroid`, when
/// it reaches `threshold`. Ids in `taken` (already given to another voice in
/// this meeting) are skipped.
pub fn best_match(
    centroid: &[f32],
    remembered: &[(i64, Vec<f32>)],
    threshold: f32,
    taken: &HashSet<i64>,
) -> Option<(i64, f32)> {
    remembered
        .iter()
        .filter(|(id, _)| !taken.contains(id))
        .map(|(id, c)| (*id, cosine(centroid, c)))
        .filter(|(_, s)| *s >= threshold)
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// Fold `centroid` (from `count` chunks) into a remembered voice's
/// `existing` centroid (from `existing_count` chunks). Earlier meetings
/// weigh at most [`MERGE_WEIGHT_CAP`] chunks, so a voice keeps adapting.
pub fn merge_centroids(
    existing: &[f32],
    existing_count: u32,
    centroid: &[f32],
    count: u32,
) -> Vec<f32> {
    if existing.len() != centroid.len() {
        return normalise(centroid).unwrap_or_else(|| centroid.to_vec());
    }
    let a = existing_count.clamp(1, MERGE_WEIGHT_CAP) as f32;
    let b = count.max(1) as f32;
    let mixed: Vec<f32> = existing
        .iter()
        .zip(centroid)
        .map(|(x, y)| x * a + y * b)
        .collect();
    normalise(&mixed).unwrap_or_else(|| centroid.to_vec())
}

/// Most chunks a remembered voice's earlier meetings count for when a new
/// meeting's centroid is folded in.
pub const MERGE_WEIGHT_CAP: u32 = 50;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A deterministic pseudo-random unit-ish vector for voice `seed`.
    pub(crate) fn voice(seed: u64, dim: usize) -> Vec<f32> {
        let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (0..dim)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((state >> 33) as f32 / (1u64 << 31) as f32) - 0.5
            })
            .collect()
    }

    /// `base` plus `amount` of noise from `seed`.
    pub(crate) fn jitter(base: &[f32], seed: u64, amount: f32) -> Vec<f32> {
        let unit = normalise(base).unwrap();
        let noise = normalise(&voice(seed + 10_000, base.len())).unwrap();
        unit.iter()
            .zip(&noise)
            .map(|(b, n)| b + amount * n)
            .collect()
    }

    #[test]
    fn cosine_basics() {
        assert!((cosine(&[1.0, 0.0], &[2.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 3.0]).abs() < 1e-6);
        assert!((cosine(&[1.0, 0.0], &[-1.0, 0.0]) + 1.0).abs() < 1e-6);
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
        assert_eq!(cosine(&[1.0], &[1.0, 0.0]), 0.0);
        assert!(normalise(&[0.0, 0.0]).is_none());
    }

    #[test]
    fn chunks_of_two_voices_form_two_clusters() {
        let (a, b) = (voice(1, 512), voice(2, 512));
        assert!(cosine(&a, &b).abs() < 0.2, "test voices must differ");
        let mut clusters = VoiceClusters::default();
        let mut placed = Vec::new();
        for i in 0..6 {
            let base = if i % 3 == 2 { &b } else { &a };
            placed.push(clusters.assign(&jitter(base, i, 0.4)).unwrap());
        }
        let indexes: Vec<_> = placed.iter().map(|p| p.index).collect();
        assert_eq!(indexes, [0, 0, 1, 0, 0, 1]);
        assert!(placed[0].created && placed[2].created);
        assert!(!placed[1].created && !placed[5].created);
        assert_eq!(clusters.len(), 2);
        assert_eq!(clusters.count(0), 4);
        assert_eq!(clusters.count(1), 2);
        // The centroid stays close to the voice it learnt.
        assert!(cosine(&clusters.centroid(0).unwrap(), &a) > 0.9);
        assert!(cosine(&clusters.centroid(1).unwrap(), &b) > 0.9);
    }

    #[test]
    fn the_threshold_decides_between_joining_and_starting() {
        let base = voice(7, 64);
        let unit = normalise(&base).unwrap();
        // A vector at a chosen cosine to `base`.
        let other = normalise(&voice(8, 64)).unwrap();
        let dot: f32 = unit.iter().zip(&other).map(|(x, y)| x * y).sum();
        let ortho = normalise(
            &other
                .iter()
                .zip(&unit)
                .map(|(o, u)| o - dot * u)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let at = |c: f32| -> Vec<f32> {
            let s = (1.0 - c * c).sqrt();
            unit.iter()
                .zip(&ortho)
                .map(|(u, o)| c * u + s * o)
                .collect()
        };

        let mut clusters = VoiceClusters::new(0.5, 8);
        clusters.assign(&base).unwrap();
        let near = clusters.assign(&at(0.55)).unwrap();
        assert!(!near.created);
        assert!((near.similarity - 0.55).abs() < 1e-3);

        let mut clusters = VoiceClusters::new(0.5, 8);
        clusters.assign(&base).unwrap();
        let far = clusters.assign(&at(0.45)).unwrap();
        assert!(far.created);
        assert_eq!(far.index, 1);

        // A stricter threshold splits what the default would merge.
        let mut strict = VoiceClusters::new(0.6, 8);
        strict.assign(&base).unwrap();
        assert!(strict.assign(&at(0.55)).unwrap().created);
    }

    #[test]
    fn no_more_than_the_cap_of_voices() {
        let mut clusters = VoiceClusters::new(0.5, 3);
        for seed in 0..3 {
            assert!(clusters.assign(&voice(100 + seed, 128)).unwrap().created);
        }
        let fourth = voice(200, 128);
        let placed = clusters.assign(&fourth).unwrap();
        assert!(!placed.created);
        assert!(placed.index < 3);
        assert_eq!(clusters.len(), 3);
        assert_eq!(MAX_VOICES, 8);
    }

    #[test]
    fn unusable_embeddings_are_ignored() {
        let mut clusters = VoiceClusters::default();
        assert!(clusters.assign(&[0.0; 16]).is_none());
        clusters.assign(&voice(1, 16)).unwrap();
        assert!(clusters.assign(&voice(1, 8)).is_none());
        assert_eq!(clusters.len(), 1);
    }

    #[test]
    fn remembered_voices_match_only_above_the_stricter_threshold() {
        let known = voice(42, 512);
        let remembered = vec![(1, normalise(&known).unwrap()), (2, voice(43, 512))];
        let none = HashSet::new();

        let same = jitter(&known, 1, 0.3);
        let (id, score) =
            best_match(&same, &remembered, REMEMBERED_VOICE_THRESHOLD, &none).unwrap();
        assert_eq!(id, 1);
        assert!(score >= REMEMBERED_VOICE_THRESHOLD);

        // Similar enough to cluster with, not enough to be named.
        let unit = normalise(&known).unwrap();
        let other = normalise(&voice(44, 512)).unwrap();
        // cos = 1 / sqrt(1 + 1.4²) ≈ 0.58 (the two voices are near orthogonal).
        let mix: Vec<f32> = unit.iter().zip(&other).map(|(u, o)| u + 1.4 * o).collect();
        let s = cosine(&mix, &known);
        assert!(
            (SAME_VOICE_THRESHOLD..REMEMBERED_VOICE_THRESHOLD).contains(&s),
            "{s}"
        );
        assert!(best_match(&mix, &remembered, REMEMBERED_VOICE_THRESHOLD, &none).is_none());

        // A voice already given to someone in this meeting is not reused.
        let taken: HashSet<i64> = [1].into_iter().collect();
        assert!(best_match(&same, &remembered, REMEMBERED_VOICE_THRESHOLD, &taken).is_none());
    }

    #[test]
    fn merging_keeps_a_unit_centroid_between_the_two() {
        let (a, b) = (
            normalise(&voice(1, 32)).unwrap(),
            normalise(&voice(2, 32)).unwrap(),
        );
        let merged = merge_centroids(&a, 1, &b, 1);
        let norm: f32 = merged.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4);
        assert!((cosine(&merged, &a) - cosine(&merged, &b)).abs() < 1e-4);
        // Many earlier chunks pull towards the existing voice, up to the cap.
        let heavy = merge_centroids(&a, 1_000, &b, 1);
        assert!(cosine(&heavy, &a) > cosine(&heavy, &b));
    }
}
