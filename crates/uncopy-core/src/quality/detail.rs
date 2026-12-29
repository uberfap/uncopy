//! Compare shared edge structure rather than ranking files by pixel count.
use super::decode;
use crate::{VisualRegion, VisualTransform};
use std::{io, path::Path};

/// The two endpoints are in playback order. Descending times represent reverse video.
#[derive(Clone, Copy, Debug)]
pub struct DetailSource<'a> {
    pub path: &'a Path,
    pub from: f64,
    pub to: f64,
    pub region: VisualRegion,
    pub transform: VisualTransform,
}

/// Additional correction applied to B in the viewer's 1920 × 1080 plane.
#[derive(Clone, Copy, Debug)]
pub struct DetailCorrection {
    pub dx: f64,
    pub dy: f64,
    pub degrees: f64,
    /// Multiplicative zoom around the center of the image.
    pub scale: f64,
}

impl Default for DetailCorrection {
    fn default() -> Self {
        Self {
            dx: 0.,
            dy: 0.,
            degrees: 0.,
            scale: 1.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailVerdict {
    Left,
    Right,
    Similar,
    Inconclusive,
}

/// Counts refer to corresponding patches in a single frame pair.
#[derive(Clone, Copy, Debug, Default)]
pub struct DetailSample {
    pub left: usize,
    pub right: usize,
    pub similar: usize,
    pub rejected: usize,
}

impl DetailSample {
    pub fn verdict(&self) -> DetailVerdict {
        let n = self.left + self.right + self.similar;
        if n < 6 || n < self.rejected {
            return DetailVerdict::Inconclusive;
        }
        if self.left * 3 >= 2 * n && self.right * 10 <= n {
            DetailVerdict::Left
        } else if self.right * 3 >= 2 * n && self.left * 10 <= n {
            DetailVerdict::Right
        } else if self.similar * 4 >= 3 * n {
            DetailVerdict::Similar
        } else {
            DetailVerdict::Inconclusive
        }
    }
}

#[derive(Debug)]
pub struct DetailComparison {
    pub samples: [DetailSample; 3],
}

impl DetailComparison {
    /// Require corroboration at two positions and no opposite result.
    pub fn verdict(&self) -> DetailVerdict {
        use DetailVerdict::*;
        let votes = self.samples.map(|s| s.verdict());
        let count = |v| votes.iter().filter(|&&value| value == v).count();
        if count(Left) >= 2 && !votes.contains(&Right) {
            Left
        } else if count(Right) >= 2 && !votes.contains(&Left) {
            Right
        } else if count(Similar) >= 2 && !votes.contains(&Left) && !votes.contains(&Right) {
            Similar
        } else {
            Inconclusive
        }
    }
}

struct Image {
    data: Vec<u8>,
    stride: usize,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    transform: VisualTransform,
    // Source pixels per display pixel, including manual zoom.
    density: f64,
    correction: DetailCorrection,
    sin: f64,
    cos: f64,
}

impl DetailSource<'_> {
    fn validate(self) -> io::Result<()> {
        let r = self.region;
        if !(self.from.is_finite() && self.to.is_finite())
            || self.from.min(self.to) < 0.
            || self.from == self.to
            || r.width == 0
            || r.height == 0
            || u16::from(r.x) + u16::from(r.width) > 64
            || u16::from(r.y) + u16::from(r.height) > 64
        {
            return Err(io::Error::other("invalid detail range or region"));
        }
        Ok(())
    }

    fn image(self, fraction: f64, correction: DetailCorrection) -> io::Result<Image> {
        use VisualTransform::*;
        let time = self.from + (self.to - self.from) * fraction;
        let (w, h, data) = decode::picture(
            &self.path.canonicalize()?,
            time,
            ((self.to - self.from).abs() / 6.).min(1.),
        )?;
        let r = self.region;
        let width = (w * usize::from(r.width) + 32) / 64;
        let height = (h * usize::from(r.height) + 32) / 64;
        if width < 32 || height < 32 {
            return Err(io::Error::other("matched region too small"));
        }
        let (dw, dh) = match self.transform {
            Rotate90Clockwise | Rotate270Clockwise | ReflectMainDiagonal | ReflectAntiDiagonal => {
                (height, width)
            }
            _ => (width, height),
        };
        let (sin, cos) = correction.degrees.to_radians().sin_cos();
        Ok(Image {
            data,
            stride: w,
            width,
            height,
            transform: self.transform,
            correction,
            sin,
            cos,
            x: (w * usize::from(r.x) / 64).min(w - width),
            y: (h * usize::from(r.y) / 64).min(h - height),
            density: (dw as f64 / 1920.).max(dh as f64 / 1080.) / correction.scale,
        })
    }
}

impl Image {
    // Invert the viewer transform about the center. Outside either image
    // there is no evidence (including padding added for aspect ratio).
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        use VisualTransform::*;
        let x = x - self.correction.dx;
        let y = y - self.correction.dy;
        let u = (self.cos * x + self.sin * y) * self.density;
        let v = (self.cos * y - self.sin * x) * self.density;
        let (u, v) = match self.transform {
            Identity => (u, v),
            Rotate90Clockwise => (v, -u),
            Rotate180 => (-u, -v),
            Rotate270Clockwise => (-v, u),
            ReflectHorizontal => (-u, v),
            ReflectVertical => (u, -v),
            ReflectMainDiagonal => (v, u),
            ReflectAntiDiagonal => (-v, -u),
        };
        (
            u + (self.width - 1) as f64 / 2.,
            v + (self.height - 1) as f64 / 2.,
        )
    }

    fn luma(&self, x: f64, y: f64) -> Option<f64> {
        let (x, y) = self.point(x, y);
        if x < 0. || y < 0. || x >= (self.width - 1) as f64 || y >= (self.height - 1) as f64 {
            return None;
        }
        let i = (self.y + y as usize) * self.stride + self.x + x as usize;
        let row =
            |i: usize| self.data[i] as f64 * (1. - x.fract()) + self.data[i + 1] as f64 * x.fract();
        Some(row(i) * (1. - y.fract()) + row(i + self.stride) * y.fract())
    }
}

#[derive(Default)]
struct Gradients {
    left: f64,
    right: f64,
    dot: f64,
}
impl Gradients {
    fn add(&mut self, a: f64, b: f64) {
        self.left += a * a;
        self.right += b * b;
        self.dot += a * b;
    }
    fn correlation(&self) -> f64 {
        self.dot / (self.left * self.right).sqrt().max(1.)
    }
}

// Measure narrow and broad gradients at the same locations. Dividing the
// two energies reduces sensitivity to a simple contrast change. Signed
// gradient agreement rejects unrelated edges, overlays and much random noise.
fn compare(a: &Image, b: &Image, mut record: impl FnMut(Patch)) -> DetailSample {
    let mut result = DetailSample::default();
    let unit = 1. / a.density.min(b.density).min(1.);
    for cy in (-510..540).step_by(60) {
        for cx in (-930..960).step_by(60) {
            let mut broad = Gradients::default();
            let mut fine = Gradients::default();
            let mut valid = 0;
            for dy in (-28..30).step_by(4) {
                for dx in (-28..30).step_by(4) {
                    let x = (cx + dx) as f64;
                    let y = (cy + dy) as f64;
                    for (u, v) in [(unit, 0.), (0., unit)] {
                        let grad = |image: &Image, d: f64| -> Option<f64> {
                            Some(
                                image.luma(x + u * d, y + v * d)?
                                    - image.luma(x - u * d, y - v * d)?,
                            )
                        };
                        if let (Some(aw), Some(bw), Some(af), Some(bf)) =
                            (grad(a, 4.), grad(b, 4.), grad(a, 1.), grad(b, 1.))
                        {
                            broad.add(aw, bw);
                            fine.add(af, bf);
                            valid += 1;
                        }
                    }
                }
            }
            if valid < 180 {
                record(Patch::Outside);
                continue;
            }
            if broad.left.max(broad.right) < valid as f64 * 64. {
                record(Patch::LowSignal);
                continue;
            }
            if broad.correlation() < 0.86 || fine.correlation() < 0.55 {
                record(Patch::Uncorrelated);
                result.rejected += 1;
                continue;
            }
            let ratio = ((fine.left / broad.left) / (fine.right / broad.right)).sqrt();
            if ratio > 1.22 {
                record(Patch::Left);
                result.left += 1;
            } else if ratio < 1. / 1.22 {
                record(Patch::Right);
                result.right += 1;
            } else {
                record(Patch::Similar);
                result.similar += 1;
            }
        }
    }
    result
}

/// Compare corresponding regions at the midpoint of each third of the match.
/// This estimates relative edge definition, not which file is the original.
pub fn compare_detail(
    left: DetailSource<'_>,
    right: DetailSource<'_>,
    correction: DetailCorrection,
) -> io::Result<DetailComparison> {
    left.validate()?;
    right.validate()?;
    if !(0.25..=4.).contains(&correction.scale)
        || !(-180.0..=180.).contains(&correction.degrees)
        || !(-960.0..=960.).contains(&correction.dx)
        || !(-540.0..=540.).contains(&correction.dy)
    {
        return Err(io::Error::other("invalid display correction"));
    }
    let mut samples = [DetailSample::default(); 3];
    for (i, sample) in samples.iter_mut().enumerate() {
        let fraction = (i as f64 + 0.5) / 3.;
        let a = left.image(fraction, DetailCorrection::default())?;
        let b = right.image(fraction, correction)?;
        *sample = compare(&a, &b, |_| {});
    }
    Ok(DetailComparison { samples })
}

/// Evidence on one of the 32×18 tiles in a 1920×1080 display plane.
/// A left or right vote describes *correlated grayscale edge structure*,
/// not provenance, the presence of unique footage, or an overall winner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Patch {
    Outside,
    LowSignal,
    Uncorrelated,
    Left,
    Right,
    Similar,
    /// The whole pair of sampled frames lacked corroborating structure.
    Unverified,
}

#[derive(Debug)]
pub struct DetailMap {
    pub left_digest: [u8; 32],
    pub right_digest: [u8; 32],
    /// Row-major, top-left to bottom-right, 32 columns × 18 rows.
    pub samples: [[Patch; 32 * 18]; 3],
    /// Requested seek times, not certified native timestamps.
    pub requested_seconds: [(f64, f64); 3],
}

impl DetailMap {
    /// Demand two agreeing observations and allow no conflicting or
    /// rejected observation before reporting a persistent tile direction.
    pub fn consensus(&self) -> [Patch; 32 * 18] {
        use Patch::*;
        std::array::from_fn(|i| {
            let v = [self.samples[0][i], self.samples[1][i], self.samples[2][i]];
            if v[0] == v[1] && v[1] == v[2] {
                return v[0];
            }
            if v.iter()
                .any(|a| matches!(a, Outside | LowSignal | Uncorrelated | Unverified))
            {
                return Unverified;
            }
            if v.contains(&Left) && v.contains(&Right) {
                return Unverified;
            }
            for side in [Left, Right] {
                if v.iter().filter(|x| **x == side).count() >= 2 {
                    return side;
                }
            }
            Unverified
        })
    }
}

/// Source-bound diagnostic for an explicitly aligned, matched region.
/// No timestamps or geometry are discovered. Each requested pair uses one
/// native 8-bit luma frame per file. No conclusion outside the sampled ROI.
pub fn compare_detail_map(
    left: DetailSource<'_>,
    right: DetailSource<'_>,
) -> io::Result<DetailMap> {
    use crate::excerpts::content_identity;
    left.validate()?;
    right.validate()?;
    let lp = left.path.canonicalize()?;
    let rp = right.path.canonicalize()?;
    if !lp.is_file() || !rp.is_file() {
        return Err(io::Error::other("expected regular local video files"));
    }
    let left = DetailSource { path: &lp, ..left };
    let right = DetailSource { path: &rp, ..right };
    let left_digest = content_identity(&lp)?.hash_key();
    let right_digest = content_identity(&rp)?.hash_key();
    let mut samples = [[Patch::Unverified; 32 * 18]; 3];
    let mut requested_seconds = [(0., 0.); 3];
    let mut geometry = None;
    for (i, map) in samples.iter_mut().enumerate() {
        let f = (i as f64 + 0.5) / 3.;
        requested_seconds[i] = (
            left.from + (left.to - left.from) * f,
            right.from + (right.to - right.from) * f,
        );
        let a = left.image(f, DetailCorrection::default())?;
        let b = right.image(f, DetailCorrection::default())?;
        let dims = (
            a.stride,
            a.data.len() / a.stride,
            b.stride,
            b.data.len() / b.stride,
        );
        if geometry.is_some_and(|x| x != dims) {
            return Err(io::Error::other("sampled geometry changed"));
        }
        geometry = Some(dims);
        let mut cells = map.iter_mut();
        let vote = compare(&a, &b, |v| *cells.next().expect("fixed display grid") = v);
        debug_assert!(cells.next().is_none());
        let supporting = vote.left + vote.right + vote.similar;
        if supporting < 24 || supporting < 2 * vote.rejected {
            for p in map {
                if matches!(p, Patch::Left | Patch::Right | Patch::Similar) {
                    *p = Patch::Unverified;
                }
            }
        }
    }
    if content_identity(&lp)?.hash_key() != left_digest
        || content_identity(&rp)?.hash_key() != right_digest
    {
        return Err(io::Error::other("detail-map source changed during decode"));
    }
    Ok(DetailMap {
        left_digest,
        right_digest,
        samples,
        requested_seconds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn map_consensus_keeps_conflicts_gaps_and_failed_correspondence_unknown() {
        use Patch::*;
        let cells = [
            ([Left, Left, Similar], Left),
            ([Right, Similar, Right], Right),
            ([Similar, Similar, Similar], Similar),
            ([Left, Right, Left], Unverified),
            ([Left, Left, Uncorrelated], Unverified),
            ([Left, Left, Outside], Unverified),
            ([Right, Right, LowSignal], Unverified),
            ([Similar, Similar, Right], Unverified),
            ([Outside, Outside, Outside], Outside),
        ];
        let mut m = DetailMap {
            left_digest: [0; 32],
            right_digest: [1; 32],
            samples: [[Unverified; 32 * 18]; 3],
            requested_seconds: [(0., 0.); 3],
        };
        for (i, (votes, _)) in cells.iter().enumerate() {
            for (s, v) in m.samples.iter_mut().zip(votes) {
                s[i] = *v;
            }
        }
        let c = m.consensus();
        for (i, (_, expected)) in cells.iter().enumerate() {
            assert_eq!(c[i], *expected);
        }
    }

    #[test]
    fn inconsistent_or_sparse_evidence_does_not_pick_a_side() {
        let a = DetailSample {
            left: 16,
            ..Default::default()
        };
        let b = DetailSample {
            right: 16,
            ..Default::default()
        };
        let empty = DetailSample::default();
        for samples in [[a, a, b], [a, empty, empty], [a, b, empty]] {
            assert_eq!(
                DetailComparison { samples }.verdict(),
                DetailVerdict::Inconclusive
            );
        }
        assert_eq!(
            DetailComparison {
                samples: [a, a, empty]
            }
            .verdict(),
            DetailVerdict::Left
        );
        assert_eq!(
            DetailSample { rejected: 30, ..a }.verdict(),
            DetailVerdict::Inconclusive
        );
    }
}
