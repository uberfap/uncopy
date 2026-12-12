//! Local signed luminance changes at recorded adjacent aligned timestamps.
//! No independent search over individual transitions.
use super::{DetailEvidence, DetailFrameCache, Geometry, SIDE, filter, median, spatial};
use crate::{IntervalMatch, VisualTransform};
use std::collections::BTreeSet;

const IDENTITY: Geometry = Geometry {
    dx: 0,
    dy: 0,
    scale_percent: 100,
};
const MARGIN: usize = 8;
const STRIDE: usize = 2;
const TILES: usize = 4;
const TILE_SIDE: usize = (SIDE - 2 * MARGIN) / TILES;
const MIN_RMS: f64 = 2.0;

#[derive(Clone, Debug)]
pub struct MotionMeasurement {
    pub left_rms: f64,
    pub right_rms: f64,
    pub cosine: Option<f64>,
    pub relative_residual: Option<f64>,
    pub median_tile_cosine: Option<f64>,
    pub joint_tiles: usize,
    pub one_sided_tiles: usize,
    pub quiet_tiles: usize,
}

#[derive(Debug)]
pub struct MotionTransition {
    pub left_times: [f64; 2],
    pub right_times: [f64; 2],
    pub baseline: Option<MotionMeasurement>,
    pub corrected: Option<MotionMeasurement>,
    pub issue: Option<String>,
}

#[derive(Debug)]
pub struct LocalMotionEvidence {
    pub geometry: Geometry,
    pub right_offset_seconds: f64,
    pub transitions: Vec<MotionTransition>,
    pub baseline_median_cosine: Option<f64>,
    pub corrected_median_cosine: Option<f64>,
    pub baseline_informative: usize,
    pub corrected_informative: usize,
    pub issue: Option<String>,
}

fn delta(first: &[u8], last: &[u8], g: Geometry) -> Vec<f64> {
    let a = spatial::luminance(first);
    let b = spatial::luminance(last);
    let scale = f64::from(g.scale_percent) / 100.0;
    let center = (SIDE as f64 - 1.0) / 2.0;
    let mut values = Vec::new();
    for y in (MARGIN..SIDE - MARGIN).step_by(STRIDE) {
        let ry = (y as f64 - center) * scale + center + f64::from(g.dy);
        for x in (MARGIN..SIDE - MARGIN).step_by(STRIDE) {
            let rx = (x as f64 - center) * scale + center + f64::from(g.dx);
            values.push(spatial::bilinear(&b, rx, ry) - spatial::bilinear(&a, rx, ry));
        }
    }
    // Remove uniform brightness changes, but retain local signed changes.
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    for v in &mut values {
        *v -= mean;
    }
    values
}

#[derive(Clone, Copy, Default)]
struct Energy {
    aa: f64,
    bb: f64,
    ab: f64,
    n: usize,
}

impl Energy {
    fn add(&mut self, a: f64, b: f64) {
        self.aa += a * a;
        self.bb += b * b;
        self.ab += a * b;
        self.n += 1;
    }

    fn rms(self) -> (f64, f64) {
        (
            (self.aa / self.n as f64).sqrt(),
            (self.bb / self.n as f64).sqrt(),
        )
    }

    fn cosine(self) -> Option<f64> {
        let (a, b) = self.rms();
        (a >= MIN_RMS && b >= MIN_RMS)
            .then(|| (self.ab / (self.aa * self.bb).sqrt()).clamp(-1.0, 1.0))
    }
}

fn compare(a0: &[u8], a1: &[u8], b0: &[u8], b1: &[u8], g: Geometry) -> MotionMeasurement {
    let a = delta(a0, a1, IDENTITY);
    let b = delta(b0, b1, g);
    let mut tiles = [Energy::default(); TILES * TILES];
    let mut total = Energy::default();
    let mut i = 0;
    for y in (MARGIN..SIDE - MARGIN).step_by(STRIDE) {
        for x in (MARGIN..SIDE - MARGIN).step_by(STRIDE) {
            let tile = ((y - MARGIN) / TILE_SIDE) * TILES + (x - MARGIN) / TILE_SIDE;
            tiles[tile].add(a[i], b[i]);
            total.add(a[i], b[i]);
            i += 1;
        }
    }
    let mut joint = Vec::new();
    let mut one_sided = 0;
    let mut quiet = 0;
    for tile in tiles {
        if let Some(cosine) = tile.cosine() {
            joint.push(cosine);
        } else {
            let (a, b) = tile.rms();
            if a >= MIN_RMS || b >= MIN_RMS {
                one_sided += 1;
            } else {
                quiet += 1;
            }
        }
    }
    let (left_rms, right_rms) = total.rms();
    let relative_residual = (left_rms >= MIN_RMS || right_rms >= MIN_RMS)
        .then(|| ((total.aa + total.bb - 2.0 * total.ab).max(0.0) / (total.aa + total.bb)).sqrt());
    MotionMeasurement {
        left_rms,
        right_rms,
        cosine: total.cosine(),
        relative_residual,
        median_tile_cosine: median(joint.iter().copied().map(Some)),
        joint_tiles: joint.len(),
        one_sided_tiles: one_sided,
        quiet_tiles: quiet,
    }
}

fn valid_transition(a: (f64, f64), b: (f64, f64), step: f64, rate: f64) -> bool {
    let dt = b.0 - a.0;
    let dr = (b.1 - a.1) / rate;
    dt >= step * 0.4 && dt <= step * 1.75 && dr >= step * 0.4 && dr <= step * 1.75
}

fn transitions(points: &[(f64, f64)], step: f64, rate: f64) -> Vec<usize> {
    let n = points.len().min(super::SAMPLES);
    if n < 2 || !rate.is_finite() || rate == 0.0 {
        return Vec::new();
    }
    let mut indices = BTreeSet::new();
    // Prefer the held-out baseline anchors. For very short clips the
    // windows can share frames with calibration: these are diagnostics.
    for i in (1..n).step_by(2) {
        let anchor = ((2 * i + 1) * points.len()) / (2 * n);
        for j in [Some(anchor), anchor.checked_sub(1)].into_iter().flatten() {
            if j + 1 < points.len() && valid_transition(points[j], points[j + 1], step, rate) {
                indices.insert(j);
                break;
            }
        }
    }
    indices.into_iter().collect()
}

/// Compare at most three adjacent recorded transitions in local windows.
/// Reuse the fixed previously selected time and geometry hypotheses rather
/// than optimize against the motion observations. No match is filtered.
pub fn verify_local_motion(
    m: &IntervalMatch,
    right_duration: f64,
    detail: &DetailEvidence,
    cache: &DetailFrameCache,
) -> LocalMotionEvidence {
    let geometry = detail.spatial.as_ref().map_or(IDENTITY, |s| s.geometry);
    let offset = detail
        .chosen_trial
        .and_then(|i| detail.trials.get(i))
        .map_or(0.0, |t| t.offset_seconds);
    let mut result = LocalMotionEvidence {
        geometry,
        right_offset_seconds: offset,
        transitions: Vec::new(),
        baseline_median_cosine: None,
        corrected_median_cosine: None,
        baseline_informative: 0,
        corrected_informative: 0,
        issue: None,
    };
    if geometry.dx.unsigned_abs() > 4
        || geometry.dy.unsigned_abs() > 4
        || ![96, 100, 104].contains(&geometry.scale_percent)
        || !offset.is_finite()
        || detail
            .chosen_trial
            .is_some_and(|i| i >= detail.trials.len())
    {
        result.issue = Some("invalid fixed motion correction".into());
        return result;
    }
    if m.overlay.is_some()
        || m.sampling_hz == 0
        || !right_duration.is_finite()
        || right_duration <= 0.0
    {
        result.issue = Some("unsupported motion source".into());
        return result;
    }
    let (lf, rf) = match (
        filter(m.left_region, m.transform),
        filter(m.right_region, VisualTransform::Identity),
    ) {
        (Ok(l), Ok(r)) => (l, r),
        _ => {
            result.issue = Some("invalid motion region".into());
            return result;
        }
    };
    let indices = transitions(
        &m.aligned_positions,
        1.0 / f64::from(m.sampling_hz),
        m.temporal.rate,
    );
    for j in indices {
        let (a, b) = m.aligned_positions[j];
        let (c, d) = m.aligned_positions[j + 1];
        let mut t = MotionTransition {
            left_times: [a, c],
            right_times: [b, d],
            baseline: None,
            corrected: None,
            issue: None,
        };
        let measured = (|| -> std::io::Result<()> {
            let a0 = cache.get(&m.left, a, &lf)?;
            let a1 = cache.get(&m.left, c, &lf)?;
            let b0 = cache.get(&m.right, b, &rf)?;
            let b1 = cache.get(&m.right, d, &rf)?;
            t.baseline = Some(compare(&a0, &a1, &b0, &b1, IDENTITY));
            if [b + offset, d + offset]
                .iter()
                .any(|&v| v < 0.0 || v >= right_duration)
            {
                t.issue = Some("corrected timestamps outside source".into());
                return Ok(());
            }
            t.corrected = Some(if offset == 0.0 && geometry == IDENTITY {
                t.baseline.as_ref().expect("baseline").clone()
            } else if offset == 0.0 {
                compare(&a0, &a1, &b0, &b1, geometry)
            } else {
                let b0 = cache.get(&m.right, b + offset, &rf)?;
                let b1 = cache.get(&m.right, d + offset, &rf)?;
                compare(&a0, &a1, &b0, &b1, geometry)
            });
            Ok(())
        })();
        if let Err(error) = measured {
            t.issue = Some(error.to_string());
        }
        result.transitions.push(t);
    }
    if result.transitions.is_empty() {
        result.issue = Some("no suitable adjacent recorded timestamps".into());
    }
    let baseline: Vec<_> = result
        .transitions
        .iter()
        .filter_map(|t| t.baseline.as_ref()?.cosine)
        .collect();
    let corrected: Vec<_> = result
        .transitions
        .iter()
        .filter_map(|t| t.corrected.as_ref()?.cosine)
        .collect();
    result.baseline_informative = baseline.len();
    result.corrected_informative = corrected.len();
    result.baseline_median_cosine = median(baseline.into_iter().map(Some));
    result.corrected_median_cosine = median(corrected.into_iter().map(Some));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(x: usize, y: usize, background: u8) -> Vec<u8> {
        let mut rgb = vec![background; SIDE * SIDE * 3];
        for row in y..y + 20 {
            for col in x..x + 20 {
                let i = (row * SIDE + col) * 3;
                rgb[i..i + 3].fill(200);
            }
        }
        rgb
    }

    #[test]
    fn same_motion_opposite_motion_and_static() {
        let a = patch(32, 32, 40);
        let b = patch(40, 32, 40);
        let same = compare(&a, &b, &a, &b, IDENTITY);
        assert!(same.cosine.unwrap() > 0.99999);
        assert_eq!(same.relative_residual, Some(0.0));
        let opposite = compare(&a, &b, &b, &a, IDENTITY);
        assert!(opposite.cosine.unwrap() < -0.99999);
        let still = compare(&a, &b, &a, &a, IDENTITY);
        assert_eq!(still.cosine, None);
        assert!(still.one_sided_tiles > 0);
        let flat = compare(&a, &a, &b, &b, IDENTITY);
        assert_eq!(flat.cosine, None);
        assert_eq!(flat.quiet_tiles, 16);
        assert_eq!(flat.relative_residual, None);
    }

    #[test]
    fn fixed_geometry_corrects_translated_motion() {
        let a0 = patch(32, 32, 40);
        let a1 = patch(40, 32, 40);
        let b0 = patch(35, 30, 40);
        let b1 = patch(43, 30, 40);
        let baseline = compare(&a0, &a1, &b0, &b1, IDENTITY);
        let corrected = compare(
            &a0,
            &a1,
            &b0,
            &b1,
            Geometry {
                dx: 3,
                dy: -2,
                scale_percent: 100,
            },
        );
        assert!(corrected.cosine.unwrap() > 0.99999);
        assert!(baseline.cosine.unwrap() < corrected.cosine.unwrap());
    }

    #[test]
    fn transitions_respect_gaps_and_reverse_rate() {
        let points = [(0.0, 2.0), (0.25, 1.75), (0.5, 1.5), (5.0, 0.0)];
        let chosen = transitions(&points, 0.25, -1.0);
        assert!(!chosen.is_empty());
        assert!(chosen.iter().all(|&j| j < 2));
        assert!(transitions(&points, 0.25, 1.0).is_empty());
        assert!(transitions(&points[..1], 0.25, -1.0).is_empty());
    }
}
