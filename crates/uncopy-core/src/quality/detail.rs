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
fn compare(a: &Image, b: &Image) -> DetailSample {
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
            if valid < 180 || broad.left.max(broad.right) < valid as f64 * 64. {
                continue;
            }
            if broad.correlation() < 0.86 || fine.correlation() < 0.55 {
                result.rejected += 1;
                continue;
            }
            let ratio = ((fine.left / broad.left) / (fine.right / broad.right)).sqrt();
            if ratio > 1.22 {
                result.left += 1;
            } else if ratio < 1. / 1.22 {
                result.right += 1;
            } else {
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
        *sample = compare(&a, &b);
    }
    Ok(DetailComparison { samples })
}

#[cfg(test)]
mod tests {
    use super::*;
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
