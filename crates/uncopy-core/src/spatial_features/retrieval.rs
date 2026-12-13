//! Approximate, page-local descriptor postings. Never evidence by themselves.
use super::comparison::{FrameProfile, PreparedFrame};
use std::collections::{BTreeMap, BTreeSet};

const MAX_POSTING_FRAMES: usize = 64;
const BANDS: usize = 4;
const BITS: usize = 12;

pub(super) fn keys(frame: &PreparedFrame<'_>) -> BTreeSet<u32> {
    let mut keys = BTreeSet::new();
    for (profile_index, profile) in [FrameProfile::Upright, FrameProfile::GradientOriented]
        .into_iter()
        .enumerate()
    {
        for feature in frame.features(profile) {
            for band in 0..BANDS {
                let mut key = 0u32;
                // Four deterministic interleaved sign sketches. The band
                // and descriptor profile occupy separate key namespaces.
                for bit in 0..BITS {
                    let i = (band * 13 + bit * 17) % 64;
                    key |= u32::from(feature.descriptor[i] >= 0) << bit;
                }
                keys.insert(key | ((band as u32) << BITS) | ((profile_index as u32) << 14));
            }
        }
    }
    keys
}

pub(super) struct RankedStarts {
    pub starts: Vec<usize>,
    pub suppressed_keys: usize,
    pub ranks: Option<Vec<usize>>,
}

/// Score eligible time offsets by shared distinct frame-level keys from
/// three query anchors. Common keys are suppressed; rare keys receive
/// greater weight. A bounded top-k is a heuristic, not a recall guarantee.
pub(super) fn rank_starts(
    query: &[PreparedFrame<'_>],
    target: &[PreparedFrame<'_>],
    anchors: &[usize],
    limit: usize,
) -> RankedStarts {
    let eligible = target.len() - query.len() + 1;
    if limit >= eligible {
        return RankedStarts {
            starts: (0..eligible).collect(),
            suppressed_keys: 0,
            ranks: None,
        };
    }
    let mut index: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (frame_index, frame) in target.iter().enumerate() {
        for key in keys(frame) {
            let postings = index.entry(key).or_default();
            if postings.len() <= MAX_POSTING_FRAMES {
                postings.push(frame_index);
            }
        }
    }
    let mut scores = vec![0u32; eligible];
    let mut suppressed_keys = 0;
    for &anchor in anchors {
        for key in keys(&query[anchor]) {
            let Some(postings) = index.get(&key) else {
                continue;
            };
            if postings.len() > MAX_POSTING_FRAMES {
                suppressed_keys += 1;
                continue;
            }
            let weight = (MAX_POSTING_FRAMES / postings.len()) as u32;
            for &position in postings {
                if let Some(start) = position.checked_sub(anchor)
                    && start < eligible
                {
                    scores[start] += weight;
                }
            }
        }
    }
    let mut starts: Vec<_> = (0..eligible).collect();
    starts.sort_unstable_by_key(|&start| (std::cmp::Reverse(scores[start]), start));
    let mut ranks = vec![0; eligible];
    for (rank, &start) in starts.iter().enumerate() {
        ranks[start] = rank + 1;
    }
    starts.truncate(limit);
    // Keep result ordering identical to the exhaustive reference.
    starts.sort_unstable();
    RankedStarts {
        starts,
        suppressed_keys,
        ranks: Some(ranks),
    }
}

// Independent coarse proposal ranking. This scans cheap 8x8 luminance
// sketches, not local correspondences. All anchors share one geometry.
use super::{
    SpatialFrame, correspondence::Similarity, discovery::TimedFrame, verification::bilinear,
};

const GRID: usize = 8;
type Sketch = [f64; GRID * GRID];

pub(super) fn sketch(
    frame: &SpatialFrame,
    width: usize,
    height: usize,
    model: Similarity,
) -> Option<Sketch> {
    let mut values = [0.0; GRID * GRID];
    for (i, value) in values.iter_mut().enumerate() {
        for dy in [0.25, 0.75] {
            for dx in [0.25, 0.75] {
                let x = (i % GRID) as f64 + dx;
                let y = (i / GRID) as f64 + dy;
                let (u, v) = model.map(
                    x * (width - 1) as f64 / GRID as f64,
                    y * (height - 1) as f64 / GRID as f64,
                );
                *value += bilinear(frame, u, v)? * 0.25;
            }
        }
    }
    Some(values)
}

pub(super) fn normalized(mut values: Sketch) -> Option<Sketch> {
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    for x in &mut values {
        *x -= mean;
    }
    let energy = values.iter().map(|x| x * x).sum::<f64>();
    if energy < 16.0 * values.len() as f64 {
        return None;
    }
    let norm = energy.sqrt();
    for x in &mut values {
        *x /= norm;
    }
    Some(values)
}

fn difference(a: &Sketch, b: &Sketch) -> Option<Sketch> {
    normalized(std::array::from_fn(|i| b[i] - a[i]))
}

fn dot(a: &Sketch, b: &Sketch) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Rank all eligible starts using a fixed set of centered containment
/// hypotheses: four quarter turns at scales 0.5, 0.625, 0.8 and 1.0.
/// Both frame appearance and changes between anchors contribute. This
/// is intentionally approximate (no arbitrary translation or affine
/// search), and scores are never match evidence. Return finite scores
/// only, ordered best-first, ties by earlier start.
pub(super) fn rank_coarse_starts(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    anchors: [usize; 3],
) -> Vec<usize> {
    let eligible = target.len() - query.len() + 1;
    let q = query[0].frame;
    let t = target[0].frame;
    let (qw, qh) = (q.width(), q.height());
    let identity = Similarity {
        a: 1.0,
        b: 0.0,
        tx: 0.0,
        ty: 0.0,
    };
    let raw = anchors.map(|i| sketch(query[i].frame, qw, qh, identity).unwrap());
    let appearance = raw.map(normalized);
    if appearance.iter().any(Option::is_none) {
        return Vec::new();
    }
    let motion = [difference(&raw[0], &raw[1]), difference(&raw[1], &raw[2])];
    let weight = 3 + motion.iter().filter(|m| m.is_some()).count();
    let mut scores = vec![f64::NEG_INFINITY; eligible];
    let ratio = t.width().max(t.height()) as f64 / qw.max(qh) as f64;
    let (cx, cy) = ((qw - 1) as f64 / 2.0, (qh - 1) as f64 / 2.0);
    for scale in [0.5, 0.625, 0.8, 1.0] {
        for (a, b) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
            let (a, b) = (a * scale * ratio, b * scale * ratio);
            let model = Similarity {
                a,
                b,
                tx: (t.width() - 1) as f64 / 2.0 - a * cx + b * cy,
                ty: (t.height() - 1) as f64 / 2.0 - b * cx - a * cy,
            };
            let sketches: Option<Vec<_>> = target
                .iter()
                .map(|s| sketch(s.frame, qw, qh, model))
                .collect();
            let Some(sketches) = sketches else {
                continue;
            };
            let unit: Vec<_> = sketches.iter().copied().map(normalized).collect();
            for (start, score) in scores.iter_mut().enumerate() {
                let positions = anchors.map(|i| start + i);
                let mut sum = 0.0;
                for (i, &j) in positions.iter().enumerate() {
                    sum += unit[j]
                        .as_ref()
                        .map_or(-1.0, |v| dot(appearance[i].as_ref().unwrap(), v));
                }
                for (i, m) in motion.iter().enumerate() {
                    if let Some(qm) = m {
                        sum += difference(&sketches[positions[i]], &sketches[positions[i + 1]])
                            .map_or(-1.0, |tm| dot(qm, &tm));
                    }
                }
                *score = score.max(sum / weight as f64);
            }
        }
    }
    let mut starts: Vec<_> = (0..eligible).filter(|&i| scores[i].is_finite()).collect();
    starts.sort_unstable_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(a.cmp(&b)));
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(seed: u32) -> SpatialFrame {
        let mut state = seed;
        let values: Vec<_> = (0..81)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect();
        let grid = SpatialFrame::new(9, 9, values).unwrap();
        let pixels = (0..64)
            .flat_map(|y| {
                (0..64).map({
                    let grid = &grid;
                    move |x| {
                        bilinear(grid, x as f64 / 8.0, y as f64 / 8.0)
                            .unwrap()
                            .round() as u8
                    }
                })
            })
            .collect();
        SpatialFrame::new(64, 64, pixels).unwrap()
    }

    #[test]
    fn coarse_rank_recovers_center_crop_and_quarter_turn() {
        let target: Vec<_> = (0..40).map(|i| texture(42 + i * 97)).collect();
        for (a, b) in [(0.8, 0.0), (0.0, -0.8)] {
            let model = Similarity {
                a,
                b,
                tx: 31.5 - a * 31.5 + b * 31.5,
                ty: 31.5 - b * 31.5 - a * 31.5,
            };
            let query: Vec<_> = target[17..25]
                .iter()
                .map(|frame| {
                    let pixels = (0..64)
                        .flat_map(|y| {
                            (0..64).map(move |x| {
                                let (u, v) = model.map(x as f64, y as f64);
                                bilinear(frame, u, v).unwrap().round() as u8
                            })
                        })
                        .collect();
                    SpatialFrame::new(64, 64, pixels).unwrap()
                })
                .collect();
            let q: Vec<_> = query
                .iter()
                .enumerate()
                .map(|(i, frame)| TimedFrame {
                    seconds: i as f64 * 0.25,
                    frame,
                })
                .collect();
            let t: Vec<_> = target
                .iter()
                .enumerate()
                .map(|(i, frame)| TimedFrame {
                    seconds: i as f64 * 0.25,
                    frame,
                })
                .collect();
            let ranked = rank_coarse_starts(&q, &t, [0, 4, 7]);
            assert_eq!(ranked[0], 17);
        }
    }
}
