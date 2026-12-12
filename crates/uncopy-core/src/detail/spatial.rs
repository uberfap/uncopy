//! Fixed shared spatial registration on the already decoded normalized frames.
//! Calibration and validation use the same interior for every geometry.
use super::{SIDE, SharedFrame, median};

const MARGIN: usize = 8;
const STRIDE: usize = 2;
const CENTER: f64 = (SIDE as f64 - 1.0) / 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub dx: i32,
    pub dy: i32,
    /// Right-image sampling scale, expressed as an integer percentage.
    pub scale_percent: u32,
}

const IDENTITY: Geometry = Geometry {
    dx: 0,
    dy: 0,
    scale_percent: 100,
};

#[derive(Debug)]
pub struct SpatialEvidence {
    pub geometry: Geometry,
    pub sample_count: usize,
    pub hypotheses: usize,
    pub baseline_calibration_cosine: f64,
    pub baseline_validation_cosine: f64,
    pub calibration_cosine: f64,
    pub validation_cosine: f64,
    pub baseline_validation_samples: Vec<f64>,
    pub validation_samples: Vec<f64>,
}

pub(super) fn luminance(rgb: &[u8]) -> Vec<f64> {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .map(|p| {
            (77.0 * f64::from(p[0]) + 150.0 * f64::from(p[1]) + 29.0 * f64::from(p[2])) / 256.0
        })
        .collect()
}

pub(super) fn bilinear(image: &[f64], x: f64, y: f64) -> f64 {
    let (ix, iy) = (x.floor() as usize, y.floor() as usize);
    let (fx, fy) = (x - ix as f64, y - iy as f64);
    let i = iy * SIDE + ix;
    let a = image[i] * (1.0 - fx) + image[i + 1] * fx;
    let b = image[i + SIDE] * (1.0 - fx) + image[i + SIDE + 1] * fx;
    a * (1.0 - fy) + b * fy
}

struct Pair {
    left: Vec<[f64; 2]>,
    right: Vec<f64>,
}

impl Pair {
    fn new(a: &[u8], b: &[u8]) -> Self {
        let a = luminance(a);
        let mut left = Vec::new();
        for y in (MARGIN..SIDE - MARGIN).step_by(STRIDE) {
            for x in (MARGIN..SIDE - MARGIN).step_by(STRIDE) {
                let i = y * SIDE + x;
                left.push([a[i + 1] - a[i], a[i + SIDE] - a[i]]);
            }
        }
        Self {
            left,
            right: luminance(b),
        }
    }

    fn cosine(&self, g: Geometry) -> Option<f64> {
        let scale = f64::from(g.scale_percent) / 100.0;
        let mut aa = 0.0;
        let mut bb = 0.0;
        let mut ab = 0.0;
        let mut left = self.left.iter();
        for y in (MARGIN..SIDE - MARGIN).step_by(STRIDE) {
            let ry = (y as f64 - CENTER) * scale + CENTER + f64::from(g.dy);
            for x in (MARGIN..SIDE - MARGIN).step_by(STRIDE) {
                let rx = (x as f64 - CENTER) * scale + CENTER + f64::from(g.dx);
                let a = left.next().expect("fixed grid");
                let p = bilinear(&self.right, rx, ry);
                let b = [
                    bilinear(&self.right, rx + scale, ry) - p,
                    bilinear(&self.right, rx, ry + scale) - p,
                ];
                aa += a[0] * a[0] + a[1] * a[1];
                bb += b[0] * b[0] + b[1] * b[1];
                ab += a[0] * b[0] + a[1] * b[1];
            }
        }
        (aa > 0.0 && bb > 0.0).then(|| (ab / (aa * bb).sqrt()).clamp(-1.0, 1.0))
    }
}

fn preference(g: Geometry) -> (u32, u32, i32, i32, u32) {
    (
        g.scale_percent.abs_diff(100),
        g.dx.unsigned_abs() + g.dy.unsigned_abs(),
        g.dx,
        g.dy,
        g.scale_percent,
    )
}

fn calibration(pairs: &[Pair], g: Geometry) -> Option<f64> {
    median(pairs.iter().step_by(2).map(|p| p.cosine(g)))
}

fn validation(pairs: &[Pair], g: Geometry) -> Option<Vec<f64>> {
    pairs
        .iter()
        .skip(1)
        .step_by(2)
        .map(|p| p.cosine(g))
        .collect()
}

fn search(pairs: &[Pair]) -> Option<SpatialEvidence> {
    if pairs.len() < 4 {
        return None;
    }
    let base = calibration(pairs, IDENTITY)?;
    let mut best = (IDENTITY, base);
    let mut hypotheses = 0;
    // The full bounded grid includes integer shifts of -4..4 at scales
    // 96%, 100%, 104%. The fixed 8-pixel margin covers all these maps.
    // No choice depends on held-out frames.
    for scale_percent in [96, 100, 104] {
        for dy in -4..=4 {
            for dx in -4..=4 {
                let g = Geometry {
                    dx,
                    dy,
                    scale_percent,
                };
                hypotheses += 1;
                if let Some(value) = calibration(pairs, g)
                    && (value > best.1 || (value == best.1 && preference(g) < preference(best.0)))
                {
                    best = (g, value);
                }
            }
        }
    }
    let baseline_validation_samples = validation(pairs, IDENTITY)?;
    let validation_samples = validation(pairs, best.0)?;
    Some(SpatialEvidence {
        geometry: best.0,
        sample_count: pairs.len(),
        hypotheses,
        baseline_calibration_cosine: base,
        baseline_validation_cosine: median(baseline_validation_samples.iter().copied().map(Some))?,
        calibration_cosine: best.1,
        validation_cosine: median(validation_samples.iter().copied().map(Some))?,
        baseline_validation_samples,
        validation_samples,
    })
}

pub(super) fn register(left: &[SharedFrame], right: &[SharedFrame]) -> Option<SpatialEvidence> {
    if left.len() != right.len() || left.len() < 4 {
        return None;
    }
    let pairs: Vec<_> = left
        .iter()
        .zip(right)
        .map(|(a, b)| Pair::new(a, b))
        .collect();
    search(&pairs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn fixture(seed: usize, dx: i32, dy: i32) -> SharedFrame {
        let mut rgb = Vec::with_capacity(SIDE * SIDE * 3);
        for y in 0..SIDE {
            for x in 0..SIDE {
                let x = (x as i32 - dx).rem_euclid(SIDE as i32) as usize;
                let y = (y as i32 - dy).rem_euclid(SIDE as i32) as usize;
                let v = ((x * 19 + y * 31 + seed * 17) ^ (x * y * (seed + 1))) as u8;
                rgb.extend([v; 3]);
            }
        }
        Arc::new(rgb)
    }

    #[test]
    fn recovers_one_translation_on_independent_frames() {
        let a: Vec<_> = (0..5).map(|i| fixture(i, 0, 0)).collect();
        let b: Vec<_> = (0..5).map(|i| fixture(i, 3, -2)).collect();
        let result = register(&a, &b).unwrap();
        assert_eq!(
            result.geometry,
            Geometry {
                dx: 3,
                dy: -2,
                scale_percent: 100
            }
        );
        assert!(result.validation_cosine > 0.99999);
        assert!(result.baseline_validation_cosine < 0.8);
        assert_eq!(result.hypotheses, 243);
        assert_eq!(result.validation_samples.len(), 2);
    }

    #[test]
    fn flat_frames_do_not_create_registration_evidence() {
        let flat = Arc::new(vec![128; SIDE * SIDE * 3]);
        let a = vec![flat; 4];
        assert!(register(&a, &a).is_none());
    }

    #[test]
    fn held_out_frames_do_not_select_geometry() {
        let a: Vec<_> = (0..4).map(|i| fixture(i, 0, 0)).collect();
        let b: Vec<_> = (0..4)
            .map(|i| fixture(i, if i % 2 == 0 { 2 } else { -2 }, 0))
            .collect();
        let result = register(&a, &b).unwrap();
        assert_eq!(
            result.geometry,
            Geometry {
                dx: 2,
                dy: 0,
                scale_percent: 100
            }
        );
        assert!(result.calibration_cosine > 0.99999);
        assert!(result.validation_cosine < 0.8);
    }
}
