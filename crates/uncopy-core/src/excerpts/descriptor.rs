//! Exact lower bounds for the original RGB distance, plus motion diagnostics.
use super::*;

/// Each entry is the sum of one RGB channel over a 4x4 pixel cell.
/// By the triangle inequality, sum(abs(cell sums A - cell sums B))
/// never exceeds the full pixel-wise L1 distance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Blocks(pub(super) [u16; 48]);

impl Blocks {
    pub(super) fn new(frame: &Frame) -> Self {
        let mut sums = [0; 48];
        for y in 0..SIDE {
            for x in 0..SIDE {
                let p = (y * SIDE + x) * 3;
                let b = ((y / 4) * 4 + x / 4) * 3;
                for c in 0..3 {
                    sums[b + c] += u16::from(frame[p + c]);
                }
            }
        }
        Self(sums)
    }

    pub(super) fn oriented(self, transform: VisualTransform) -> Self {
        if transform == VisualTransform::Identity {
            return self;
        }
        let mut sums = [0; 48];
        for y in 0..4 {
            for x in 0..4 {
                let (sx, sy) = match transform {
                    VisualTransform::Identity => (x, y),
                    VisualTransform::Rotate90Clockwise => (y, 3 - x),
                    VisualTransform::Rotate180 => (3 - x, 3 - y),
                    VisualTransform::Rotate270Clockwise => (3 - y, x),
                    VisualTransform::ReflectHorizontal => (3 - x, y),
                    VisualTransform::ReflectVertical => (x, 3 - y),
                    VisualTransform::ReflectMainDiagonal => (y, x),
                    VisualTransform::ReflectAntiDiagonal => (3 - y, 3 - x),
                };
                let from = (sy * 4 + sx) * 3;
                let to = (y * 4 + x) * 3;
                sums[to..to + 3].copy_from_slice(&self.0[from..from + 3]);
            }
        }
        Self(sums)
    }

    pub(super) fn keys(self) -> [u16; 4] {
        let cells: [u32; 16] = std::array::from_fn(|i| {
            2 * u32::from(self.0[3 * i])
                + 5 * u32::from(self.0[3 * i + 1])
                + u32::from(self.0[3 * i + 2])
        });
        std::array::from_fn(|band| {
            let mut key = (band as u16) << 12;
            for bit in 0..12 {
                let a = (bit * 7 + band * 3) % 16;
                let b = (a + 1 + (bit * 5 + band * 2) % 15) % 16;
                if cells[a] > cells[b] {
                    key |= 1 << bit;
                }
            }
            key
        })
    }

    pub(super) fn lower_bound(&self, other: &Self) -> u32 {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: feature checked, exactly 48 u16 values in each array.
            return unsafe { bound_avx2(&self.0, &other.0) };
        }
        self.0
            .iter()
            .zip(other.0)
            .map(|(a, b)| u32::from(a.abs_diff(b)))
            .sum()
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn bound_avx2(a: &[u16; 48], b: &[u16; 48]) -> u32 {
    use std::arch::x86_64::*;
    let mut total = _mm256_setzero_si256();
    let ones = _mm256_set1_epi16(1);
    for (x, y) in a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0) {
        // SAFETY: each block contains 32 bytes, unaligned loads allowed.
        let (x, y) = unsafe {
            (
                _mm256_loadu_si256(x.as_ptr().cast()),
                _mm256_loadu_si256(y.as_ptr().cast()),
            )
        };
        let diff = _mm256_or_si256(_mm256_subs_epu16(x, y), _mm256_subs_epu16(y, x));
        // Cell sums are <= 4080, so differences fit signed i16.
        total = _mm256_add_epi32(total, _mm256_madd_epi16(diff, ones));
    }
    let mut lanes = [0_u32; 8];
    // SAFETY: destination contains 32 bytes.
    unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().cast(), total) };
    lanes.into_iter().sum()
}

/// Signed cell-change evidence at a particular temporal scale.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotionScaleEvidence {
    pub transitions: usize,
    pub mean_change: f64,
    pub relative_error: Option<f64>,
}

/// Adjacent and longer-lag signed changes, not a probability or a filter.
/// Static/low-motion scenes can have little discriminating evidence.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotionEvidence {
    pub transitions: usize,
    /// Mean absolute change of cell-average RGB, in channel units.
    pub mean_change: f64,
    /// 0 is perfect agreement; 1 is maximally inconsistent. None if static.
    pub relative_error: Option<f64>,
    /// Approximately 0.5 s apart on the mean of the two timelines.
    pub half_second: MotionScaleEvidence,
    /// Approximately 1 s apart; absent support is not negative evidence.
    pub one_second: MotionScaleEvidence,
}

#[derive(Default)]
struct ChangeStats {
    activity: u64,
    residual: u64,
    transitions: usize,
}

impl ChangeStats {
    fn add(&mut self, a: Blocks, b: Blocks, c: Blocks, d: Blocks) {
        for n in 0..48 {
            let da = i32::from(b.0[n]) - i32::from(a.0[n]);
            let db = i32::from(d.0[n]) - i32::from(c.0[n]);
            self.activity += u64::from(da.unsigned_abs()) + u64::from(db.unsigned_abs());
            self.residual += u64::from((da - db).unsigned_abs());
        }
        self.transitions += 1;
    }

    fn finish(self) -> MotionScaleEvidence {
        MotionScaleEvidence {
            transitions: self.transitions,
            mean_change: if self.transitions == 0 {
                0.0
            } else {
                self.activity as f64 / (self.transitions as f64 * 2.0 * BYTES as f64)
            },
            relative_error: if self.activity == 0 {
                None
            } else {
                Some(self.residual as f64 / self.activity as f64)
            },
        }
    }
}

pub(super) fn motion(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    transform: VisualTransform,
    run: &[(usize, usize)],
) -> MotionEvidence {
    // Prepare each orientation once, even when comparing multiple lags.
    let points: Vec<_> = run
        .iter()
        .map(|&(i, j)| {
            let time = (left.samples[i].time + right.samples[j].time) * 0.5;
            (time, left.blocks[i].oriented(transform), right.blocks[j])
        })
        .collect();
    let mut adjacent = ChangeStats::default();
    for pair in points.windows(2) {
        adjacent.add(pair[0].1, pair[1].1, pair[0].2, pair[1].2);
    }
    let at_lag = |lag: f64| {
        let mut stats = ChangeStats::default();
        for (i, &(time, a, c)) in points.iter().enumerate() {
            let rest = &points[i + 1..];
            let j = rest.partition_point(|p| p.0 - time < lag);
            let best = [j.checked_sub(1).and_then(|k| rest.get(k)), rest.get(j)]
                .into_iter()
                .flatten()
                .min_by(|x, y| ((x.0 - time - lag).abs()).total_cmp(&(y.0 - time - lag).abs()));
            if let Some(&(t, b, d)) = best
                && (t - time - lag).abs() <= lag * 0.25
            {
                stats.add(a, b, c, d);
            }
        }
        stats.finish()
    };
    let adjacent = adjacent.finish();
    MotionEvidence {
        transitions: adjacent.transitions,
        mean_change: adjacent.mean_change,
        relative_error: adjacent.relative_error,
        half_second: at_lag(0.5),
        one_second: at_lag(1.0),
    }
}

// Signed full-thumbnail temporal residual over the exact aligned sample
// indices (not a timestamp re-lookup). For each channel transition,
// |a-b| <= |a|+|b|. Requiring 2*residual <= activity means at least half the
// total change magnitude is shared in the same direction. This conservative
// replay-only gate is not proof of content identity; strong compression
// noise or changed motion can make genuine footage inconclusive.
pub(super) fn shared_fine_motion(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    transform: VisualTransform,
    run: &[(usize, usize)],
) -> bool {
    let Some(&(i, j)) = run.first() else {
        return false;
    };
    let mut previous_left = transform.apply(&left.samples[i].frame);
    let mut previous_right = &right.samples[j].frame;
    let mut activity = 0_u64;
    let mut residual = 0_u64;
    for &(i, j) in &run[1..] {
        let next_left = transform.apply(&left.samples[i].frame);
        let next_right = &right.samples[j].frame;
        for k in 0..BYTES {
            let a = i16::from(next_left[k]) - i16::from(previous_left[k]);
            let b = i16::from(next_right[k]) - i16::from(previous_right[k]);
            activity += u64::from(a.unsigned_abs()) + u64::from(b.unsigned_abs());
            residual += u64::from((a - b).unsigned_abs());
        }
        previous_left = next_left;
        previous_right = next_right;
    }
    activity != 0 && residual <= activity / 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fine_motion_majority_boundary_and_static_behavior() {
        let clip = |a, b| Clip {
            path: "x".into(),
            duration: 1.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: vec![
                Sample {
                    time: 0.0,
                    frame: [a; BYTES],
                },
                Sample {
                    time: 0.125,
                    frame: [b; BYTES],
                },
            ],
        };
        let left = clip(20, 50);
        let boundary = clip(20, 30); // A=40, R=20 per channel
        let below = clip(20, 29); // A=39, R=21
        let opposite = clip(50, 20);
        let static_pair = clip(20, 20);
        let l = ClipView::new(&left, DENSE_HZ, DENSE_HZ);
        let run = [(0, 0), (1, 1)];
        let test = |r: &Clip| {
            shared_fine_motion(
                &l,
                &ClipView::new(r, DENSE_HZ, DENSE_HZ),
                VisualTransform::Identity,
                &run,
            )
        };
        assert!(test(&boundary));
        assert!(!test(&below));
        assert!(!test(&opposite));
        assert!(test(&left));
        let s = ClipView::new(&static_pair, DENSE_HZ, DENSE_HZ);
        assert!(!shared_fine_motion(&s, &s, VisualTransform::Identity, &run));
    }

    #[test]
    fn exact_bound_and_keys_under_all_transforms() {
        let mut state = 0x1234_5678_u32;
        let mut next = || {
            std::array::from_fn(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
        };
        for _ in 0..128 {
            let a = next();
            let b = next();
            let bb = Blocks::new(&b);
            for t in VisualTransform::ALL {
                let frame = t.apply(&a);
                let ab = Blocks::new(&a).oriented(t);
                assert_eq!(ab, Blocks::new(&frame));
                assert_eq!(ab.keys(), keys(&frame));
                let scalar: u32 =
                    ab.0.iter()
                        .zip(bb.0)
                        .map(|(a, b)| u32::from(a.abs_diff(b)))
                        .sum();
                assert_eq!(ab.lower_bound(&bb), scalar);
                assert!(scalar <= distance(&frame, &b));
            }
        }
        let a = [0; BYTES];
        let b = [255; BYTES];
        assert_eq!(
            Blocks::new(&a).lower_bound(&Blocks::new(&b)),
            255 * BYTES as u32
        );
    }
    #[test]
    fn temporal_changes_distinguish_agreement_from_opposite_motion() {
        let make = |path: &str, values: [u8; 3]| Clip {
            path: path.into(),
            duration: 0.75,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: values
                .into_iter()
                .enumerate()
                .map(|(i, value)| Sample {
                    time: i as f64 * 0.25,
                    frame: [value; BYTES],
                })
                .collect(),
        };
        let a = make("a", [20, 40, 60]);
        let b = make("b", [30, 50, 70]);
        let c = make("c", [70, 50, 30]);
        let still = make("d", [20, 20, 20]);
        let a = ClipView::new(&a, 4, 4);
        let b = ClipView::new(&b, 4, 4);
        let c = ClipView::new(&c, 4, 4);
        let still = ClipView::new(&still, 4, 4);
        let run = [(0, 0), (1, 1), (2, 2)];
        let same = motion(&a, &b, VisualTransform::Identity, &run);
        assert_eq!(same.mean_change, 20.0);
        assert_eq!(same.relative_error, Some(0.0));
        assert_eq!(same.half_second.relative_error, Some(0.0));
        assert_eq!(same.half_second.transitions, 1);
        assert_eq!(same.one_second.transitions, 0);
        assert_eq!(
            motion(&a, &c, VisualTransform::Identity, &run).relative_error,
            Some(1.0)
        );
        assert_eq!(
            motion(&still, &still, VisualTransform::Identity, &run).relative_error,
            None
        );
    }
}
