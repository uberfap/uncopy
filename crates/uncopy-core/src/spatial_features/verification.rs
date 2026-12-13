//! Pixel-domain checks of a proposed similarity. Uses the same raster pair
//! but a dense sampling grid independent of descriptor correspondences.
use super::{SpatialFrame, correspondence::Similarity};
use std::io;

const TILES: usize = 4;
const MIN_SAMPLES: usize = 64;
const MIN_TILE_SAMPLES: usize = 8;

#[derive(Clone, Copy, Debug, Default)]
struct Moments {
    n: usize,
    x: f64,
    y: f64,
    xx: f64,
    yy: f64,
    xy: f64,
}

impl Moments {
    fn add(&mut self, x: f64, y: f64) {
        self.n += 1;
        self.x += x;
        self.y += y;
        self.xx += x * x;
        self.yy += y * y;
        self.xy += x * y;
    }

    fn correlation(self) -> Option<f64> {
        if self.n < MIN_TILE_SAMPLES {
            return None;
        }
        let n = self.n as f64;
        let vx = self.xx - self.x * self.x / n;
        let vy = self.yy - self.y * self.y / n;
        // Flat or nearly flat patches provide no independent support.
        if vx < 16.0 * n || vy < 16.0 * n {
            return None;
        }
        Some(((self.xy - self.x * self.y / n) / (vx * vy).sqrt()).clamp(-1.0, 1.0))
    }
}

/// Diagnostics for a pixel-domain check, not a calibrated probability.
#[derive(Clone, Debug, PartialEq)]
pub struct PixelCheck {
    pub sampled: usize,
    pub overlapping: usize,
    pub informative_tiles: usize,
    pub agreeing_tiles: usize,
    pub correlation: Option<f64>,
    pub accepted: bool,
}

pub(super) fn bilinear(frame: &SpatialFrame, x: f64, y: f64) -> Option<f64> {
    if !x.is_finite()
        || !y.is_finite()
        || x < 0.0
        || y < 0.0
        || x > (frame.width() - 1) as f64
        || y > (frame.height() - 1) as f64
    {
        return None;
    }
    let i = x.floor() as usize;
    let j = y.floor() as usize;
    let i1 = (i + 1).min(frame.width() - 1);
    let j1 = (j + 1).min(frame.height() - 1);
    let (u, v) = (x - i as f64, y - j as f64);
    let top = f64::from(frame.at(i, j)) * (1.0 - u) + f64::from(frame.at(i1, j)) * u;
    let bottom = f64::from(frame.at(i, j1)) * (1.0 - u) + f64::from(frame.at(i1, j1)) * u;
    Some(top * (1.0 - v) + bottom * v)
}

/// Compare overlapping pixels on a two-pixel grid in the lower-resolution
/// coordinate system. Require broad, textured agreement and positive
/// luminance correlation. Unknown or small overlaps are rejected, not
/// interpreted as evidence of different footage.
pub fn verify_similarity(
    left: &SpatialFrame,
    right: &SpatialFrame,
    model: Similarity,
) -> io::Result<PixelCheck> {
    let scale = model.scale();
    if !(0.25..=4.0).contains(&scale) || !model.tx.is_finite() || !model.ty.is_finite() {
        return Err(io::Error::other("invalid pixel verification transform"));
    }
    let (source, target, mapping) = if scale < 1.0 {
        let denom = scale * scale;
        let (a, b) = (model.a / denom, -model.b / denom);
        (
            right,
            left,
            Similarity {
                a,
                b,
                tx: -a * model.tx + b * model.ty,
                ty: -b * model.tx - a * model.ty,
            },
        )
    } else {
        (left, right, model)
    };
    let mut total = Moments::default();
    let mut tiles = [Moments::default(); TILES * TILES];
    let mut sampled = 0;
    for y in (1..source.height().saturating_sub(1)).step_by(2) {
        for x in (1..source.width().saturating_sub(1)).step_by(2) {
            sampled += 1;
            let (u, v) = mapping.map(x as f64, y as f64);
            // Do not sample boundary padding or interpolate beyond the raster.
            if u < 1.0 || v < 1.0 {
                continue;
            }
            if u > target.width() as f64 - 2.0 || v > target.height() as f64 - 2.0 {
                continue;
            }
            let Some(value) = bilinear(target, u, v) else {
                continue;
            };
            let original = f64::from(source.at(x, y));
            total.add(original, value);
            let tile = y * TILES / source.height() * TILES + x * TILES / source.width();
            tiles[tile].add(original, value);
        }
    }
    let mut informative_tiles = 0;
    let mut agreeing_tiles = 0;
    let mut columns = 0u8;
    let mut rows = 0u8;
    for (i, tile) in tiles.into_iter().enumerate() {
        if let Some(correlation) = tile.correlation() {
            informative_tiles += 1;
            if correlation >= 0.75 {
                agreeing_tiles += 1;
                columns |= 1 << (i % TILES);
                rows |= 1 << (i / TILES);
            }
        }
    }
    let correlation = total.correlation();
    let accepted = total.n >= MIN_SAMPLES
        && total.n * 4 >= sampled
        && informative_tiles >= 4
        && agreeing_tiles * 4 >= informative_tiles * 3
        && columns.count_ones() >= 2
        && rows.count_ones() >= 2
        && correlation.is_some_and(|c| c >= 0.80);
    Ok(PixelCheck {
        sampled,
        overlapping: total.n,
        informative_tiles,
        agreeing_tiles,
        correlation,
        accepted,
    })
}

impl Moments {
    fn has_change(self) -> bool {
        if self.n < MIN_TILE_SAMPLES {
            return false;
        }
        let n = self.n as f64;
        self.xx - self.x * self.x / n >= 16.0 * n || self.yy - self.y * self.y / n >= 16.0 * n
    }
}

/// A difference-of-frames check independent of descriptor correspondences.
/// Informative includes one-sided changes, so freezing one side cannot
/// masquerade as an uninformative transition.
#[derive(Clone, Debug, PartialEq)]
pub struct MotionCheck {
    pub overlapping: usize,
    pub informative_tiles: usize,
    pub agreeing_tiles: usize,
    pub correlation: Option<f64>,
    pub informative: bool,
    /// Inconsistent observed changes, rather than merely insufficient spread.
    pub contradictory: bool,
    pub accepted: bool,
}

pub(super) fn verify_motion(
    l0: &SpatialFrame,
    l1: &SpatialFrame,
    r0: &SpatialFrame,
    r1: &SpatialFrame,
    model: Similarity,
) -> io::Result<MotionCheck> {
    let scale = model.scale();
    if !(0.25..=4.0).contains(&scale) || !model.tx.is_finite() || !model.ty.is_finite() {
        return Err(io::Error::other("invalid motion verification transform"));
    }
    let (s0, s1, t0, t1, mapping) = if scale < 1.0 {
        let denom = scale * scale;
        let (a, b) = (model.a / denom, -model.b / denom);
        (
            r0,
            r1,
            l0,
            l1,
            Similarity {
                a,
                b,
                tx: -a * model.tx + b * model.ty,
                ty: -b * model.tx - a * model.ty,
            },
        )
    } else {
        (l0, l1, r0, r1, model)
    };
    let mut total = Moments::default();
    let mut tiles = [Moments::default(); TILES * TILES];
    let mut sampled = 0;
    for y in (1..s0.height().saturating_sub(1)).step_by(2) {
        for x in (1..s0.width().saturating_sub(1)).step_by(2) {
            sampled += 1;
            let (u, v) = mapping.map(x as f64, y as f64);
            if u < 1.0 || v < 1.0 || u > t0.width() as f64 - 2.0 || v > t0.height() as f64 - 2.0 {
                continue;
            }
            let (Some(a), Some(b)) = (bilinear(t0, u, v), bilinear(t1, u, v)) else {
                continue;
            };
            let change = f64::from(s1.at(x, y) - s0.at(x, y));
            let other = b - a;
            total.add(change, other);
            let tile = y * TILES / s0.height() * TILES + x * TILES / s0.width();
            tiles[tile].add(change, other);
        }
    }
    let mut informative_tiles = 0;
    let mut agreeing_tiles = 0;
    let mut columns = 0u8;
    let mut rows = 0u8;
    for (i, tile) in tiles.into_iter().enumerate() {
        if tile.has_change() {
            informative_tiles += 1;
            if tile.correlation().is_some_and(|c| c >= 0.70) {
                agreeing_tiles += 1;
                columns |= 1 << (i % TILES);
                rows |= 1 << (i / TILES);
            }
        }
    }
    let correlation = total.correlation();
    let informative = total.has_change() || informative_tiles > 0;
    let accepted = total.n >= MIN_SAMPLES
        && total.n * 4 >= sampled
        && informative_tiles >= 4
        && agreeing_tiles * 4 >= informative_tiles * 3
        && columns.count_ones() >= 2
        && rows.count_ones() >= 2
        && correlation.is_some_and(|c| c >= 0.75);
    // A perfectly correlated local change can lack the spatial spread
    // required to count as positive temporal support. Do not treat it as
    // contradictory. If global variance is too small to compute correlation,
    // require agreement in every informative tile instead. One-sided motion
    // cannot satisfy either condition. Keep all positive gates unchanged.
    let consistent = (correlation.is_some_and(|c| c >= 0.75)
        && agreeing_tiles * 4 >= informative_tiles * 3)
        || (correlation.is_none()
            && informative_tiles > 0
            && agreeing_tiles == informative_tiles);
    let contradictory = informative && !accepted && !consistent;
    Ok(MotionCheck {
        overlapping: total.n,
        informative_tiles,
        agreeing_tiles,
        correlation,
        informative,
        contradictory,
        accepted,
    })
}
