//! Bounded direct raster registration, solely for geometry proposals.
//! A score is not evidence; use independent full pixel and temporal checks.
use super::{SpatialFrame, correspondence::Similarity, verification::bilinear};

const SCALES: [f64; 7] = [0.5, 0.67, 0.8, 1.0, 1.25, 1.5, 2.0];
const TURNS: usize = 24;
const BEAM: usize = 12;
const RETURN: usize = 4;
const SHIFT: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DenseProposal {
    pub model: Similarity,
    /// Correlation on a sparse grid. Not a verification score.
    pub score: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DenseReport {
    pub coarse_evaluations: usize,
    pub refinement_evaluations: usize,
    pub proposals: Vec<DenseProposal>,
}

#[derive(Clone, Copy)]
struct Pose {
    scale: f64,
    angle: f64,
    dx: f64,
    dy: f64,
}

impl Pose {
    fn model(self, source: &SpatialFrame, target: &SpatialFrame) -> Similarity {
        let (x, y) = (
            (source.width() - 1) as f64 / 2.0,
            (source.height() - 1) as f64 / 2.0,
        );
        let (u, v) = (
            (target.width() - 1) as f64 / 2.0,
            (target.height() - 1) as f64 / 2.0,
        );
        let (sin, cos) = self.angle.sin_cos();
        let (a, b) = (self.scale * cos, self.scale * sin);
        Similarity {
            a,
            b,
            tx: u + self.dx - a * x + b * y,
            ty: v + self.dy - b * x - a * y,
        }
    }
}

struct Sample {
    x: f64,
    y: f64,
    value: f64,
}

fn sample(frame: &SpatialFrame, n: usize) -> Vec<Sample> {
    let mut points = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let u = (x as f64 + 0.5) * (frame.width() - 1) as f64 / n as f64;
            let v = (y as f64 + 0.5) * (frame.height() - 1) as f64 / n as f64;
            if let Some(value) = bilinear(frame, u, v) {
                points.push(Sample { x: u, y: v, value });
            }
        }
    }
    points
}

fn score(points: &[Sample], target: &SpatialFrame, model: Similarity) -> Option<f64> {
    let mut n = 0usize;
    let (mut x, mut y, mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in points {
        let (u, v) = model.map(p.x, p.y);
        if let Some(value) = bilinear(target, u, v) {
            n += 1;
            x += p.value;
            y += value;
            xx += p.value * p.value;
            yy += value * value;
            xy += p.value * value;
        }
    }
    if n < 16 || n * 4 < points.len() {
        return None;
    }
    let count = n as f64;
    let vx = xx - x * x / count;
    let vy = yy - y * y / count;
    if vx < 16.0 * count || vy < 16.0 * count {
        return None;
    }
    Some(((xy - x * y / count) / (vx * vy).sqrt()).clamp(-1.0, 1.0))
}

fn near(a: Similarity, b: Similarity, source: &SpatialFrame) -> bool {
    [0.0, (source.width() - 1) as f64].into_iter().all(|x| {
        [0.0, (source.height() - 1) as f64].into_iter().all(|y| {
            let (ax, ay) = a.map(x, y);
            let (bx, by) = b.map(x, y);
            (ax - bx).hypot(ay - by) < 0.5
        })
    })
}

/// Search a fixed center-relative scale/rotation/translation grid, retain
/// the best translation per scale/angle, and locally refine a bounded beam.
/// The returned models may be wrong. No acceptance criterion is implied.
/// Unknown large translations, nonuniform scaling and reflection are outside
/// this profile. Small/flat rasters can return no proposals.
pub fn propose_dense(source: &SpatialFrame, target: &SpatialFrame) -> DenseReport {
    let mut report = DenseReport::default();
    if source.width().min(source.height()) < 16 || target.width().min(target.height()) < 16 {
        return report;
    }
    let coarse = sample(source, 8);
    let fine = sample(source, 16);
    let extent = target.width().max(target.height()) as f64;
    let mut beam = Vec::new();
    for scale in SCALES {
        for turn in 0..TURNS {
            let angle = std::f64::consts::TAU * turn as f64 / TURNS as f64;
            let mut best: Option<(Pose, f64)> = None;
            for x in -SHIFT..=SHIFT {
                for y in -SHIFT..=SHIFT {
                    let pose = Pose {
                        scale,
                        angle,
                        dx: f64::from(x) * extent / 12.0,
                        dy: f64::from(y) * extent / 12.0,
                    };
                    report.coarse_evaluations += 1;
                    if let Some(value) = score(&coarse, target, pose.model(source, target))
                        && best.is_none_or(|(_, old)| value > old)
                    {
                        best = Some((pose, value));
                    }
                }
            }
            if let Some(best) = best {
                beam.push(best);
            }
        }
    }
    beam.sort_by(|a, b| b.1.total_cmp(&a.1));
    beam.truncate(BEAM);
    for (mut pose, _) in beam {
        let mut value = score(&fine, target, pose.model(source, target)).unwrap_or(-1.0);
        report.refinement_evaluations += 1;
        for step in [1.0, 0.5, 0.25, 0.125, 0.0625] {
            for _ in 0..2 {
                for axis in 0..4 {
                    let origin = pose;
                    for sign in [-1.0, 1.0] {
                        let delta = sign * step;
                        let mut trial = origin;
                        match axis {
                            0 => trial.dx += delta * extent / 12.0,
                            1 => trial.dy += delta * extent / 12.0,
                            2 => trial.scale *= 2.0f64.powf(delta / 4.0),
                            _ => trial.angle += delta * std::f64::consts::PI / 12.0,
                        }
                        if !(0.25..=4.0).contains(&trial.scale) {
                            continue;
                        }
                        report.refinement_evaluations += 1;
                        if let Some(next) = score(&fine, target, trial.model(source, target))
                            && next > value
                        {
                            pose = trial;
                            value = next;
                        }
                    }
                }
            }
        }
        let model = pose.model(source, target);
        if value > -1.0 {
            report.proposals.push(DenseProposal {
                model,
                score: value,
            });
        }
    }
    report.proposals.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut distinct: Vec<DenseProposal> = Vec::new();
    for proposal in report.proposals.drain(..) {
        if distinct
            .iter()
            .all(|old| !near(old.model, proposal.model, source))
        {
            distinct.push(proposal);
            if distinct.len() == RETURN {
                break;
            }
        }
    }
    report.proposals = distinct;
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial_features::verification::verify_similarity;

    #[test]
    fn exact_rotation_is_deterministic_and_independently_verified() {
        let mut state = 42u32;
        let pixels: Vec<_> = (0..4096)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect();
        let source = SpatialFrame::new(64, 64, pixels.clone()).unwrap();
        let target = SpatialFrame::new(
            64,
            64,
            (0..4096)
                .map(|i| pixels[(63 - i % 64) * 64 + i / 64])
                .collect(),
        )
        .unwrap();
        let report = propose_dense(&source, &target);
        assert_eq!(report, propose_dense(&source, &target));
        assert_eq!(report.coarse_evaluations, SCALES.len() * TURNS * 49);
        assert!(report.refinement_evaluations <= BEAM * 81);
        assert!(report.proposals.len() <= RETURN);
        assert!(report.proposals.iter().any(|proposal| {
            verify_similarity(&source, &target, proposal.model)
                .unwrap()
                .accepted
        }));
    }

    #[test]
    fn flat_rasters_do_not_produce_proposals() {
        let flat = SpatialFrame::new(64, 64, vec![42; 4096]).unwrap();
        assert!(propose_dense(&flat, &flat).proposals.is_empty());
    }
}
