//! Conservative, clip-wide black-border evidence on a normalized RGB grid.

pub(crate) const GRID: usize = 64;
pub(crate) const MIN_BORDER_FRAMES: usize = 8;
pub(crate) const GRID_BYTES: usize = GRID * GRID * 3;
pub(crate) const THUMB_SIDE: usize = 16;
pub(crate) type GridFrame = [u8; GRID_BYTES];
pub(crate) type Thumbnail = [u8; THUMB_SIDE * THUMB_SIDE * 3];

/// Region used for matching, in a 64 by 64 normalized displayed-frame grid.
/// Coordinates are measured before applying the reported visual transform.
/// A non-full region is a spatial hypothesis, not a content-loss proof.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VisualRegion {
    pub x: u8,
    pub y: u8,
    pub width: u8,
    pub height: u8,
}

impl VisualRegion {
    pub const FULL: Self = Self {
        x: 0,
        y: 0,
        width: GRID as u8,
        height: GRID as u8,
    };

    pub const fn is_full_frame(self) -> bool {
        self.x == 0 && self.y == 0 && self.width == GRID as u8 && self.height == GRID as u8
    }

    /// Fraction of displayed-frame area used, not temporal coverage.
    pub fn area_fraction(self) -> f64 {
        f64::from(self.width) * f64::from(self.height) / (GRID * GRID) as f64
    }

    pub(crate) fn area(self) -> u32 {
        u32::from(self.width) * u32::from(self.height)
    }
}

/// Require a stable, nearly black strip on opposing edges across every
/// sampled frame. A single bright sample invalidates that edge cell.
/// Ignore one-cell borders (too close to the downsampling uncertainty).
/// No more than 37.5% may be removed from either edge. The aggregate needs
/// constant memory regardless of video duration.
pub(crate) struct BorderDetector {
    occupied: [bool; GRID * GRID],
    frames: usize,
    informative_frames: usize,
}

impl BorderDetector {
    pub(crate) fn new() -> Self {
        Self {
            occupied: [false; GRID * GRID],
            frames: 0,
            informative_frames: 0,
        }
    }

    pub(crate) fn observe(&mut self, frame: &GridFrame) {
        self.frames += 1;
        let mut bright = 0;
        for (i, pixel) in frame.as_chunks::<3>().0.iter().enumerate() {
            if pixel.iter().any(|&v| v > 24) {
                self.occupied[i] = true;
                bright += 1;
            }
        }
        // Do not infer geometry from a sequence dominated by black screens.
        if bright >= GRID * GRID / 16 {
            self.informative_frames += 1;
        }
    }

    /// Each axis needs at least two completely black cells on BOTH ends.
    /// A single occupied cell in either outside strip excludes that axis.
    pub(crate) fn rules_out_borders(&self) -> bool {
        let horizontal = self.occupied[..2 * GRID].contains(&true)
            || self.occupied[GRID * (GRID - 2)..].contains(&true);
        let vertical = self
            .occupied
            .as_chunks::<GRID>()
            .0
            .iter()
            .any(|row| row[..2].contains(&true) || row[GRID - 2..].contains(&true));
        horizontal && vertical
    }

    pub(crate) fn region(&self) -> Option<VisualRegion> {
        if self.informative_frames < MIN_BORDER_FRAMES
            || self.informative_frames < self.frames.div_ceil(2)
        {
            return None;
        }
        let rows = |y: usize| (0..GRID).all(|x| !self.occupied[y * GRID + x]);
        let cols = |x: usize| (0..GRID).all(|y| !self.occupied[y * GRID + x]);
        let (top, bottom) = opposing_edges(rows);
        let (left, right) = opposing_edges(cols);
        let region = VisualRegion {
            x: left as u8,
            y: top as u8,
            width: (GRID - left - right) as u8,
            height: (GRID - top - bottom) as u8,
        };
        (!region.is_full_frame()).then_some(region)
    }
}

fn opposing_edges(is_black: impl Fn(usize) -> bool) -> (usize, usize) {
    let a = (0..GRID).take_while(|&i| is_black(i)).count();
    let b = (0..GRID).rev().take_while(|&i| is_black(i)).count();
    // Reject asymmetric and very large crops. Retain the actual independent
    // edge measurements instead of rounding the two sides to a common value.
    if (2..=24).contains(&a) && (2..=24).contains(&b) && a.abs_diff(b) <= 2 {
        (a, b)
    } else {
        (0, 0)
    }
}

/// Area-average a region to the matcher's 16 by 16 RGB fingerprint. Integer
/// overlap weights keep arbitrary grid-aligned crop sizes deterministic.
pub(crate) fn thumbnail(frame: &GridFrame, region: VisualRegion) -> Thumbnail {
    let mut result = [0; THUMB_SIDE * THUMB_SIDE * 3];
    let w = usize::from(region.width);
    let h = usize::from(region.height);
    for dy in 0..THUMB_SIDE {
        let y0 = dy * h;
        let y1 = y0 + h;
        for dx in 0..THUMB_SIDE {
            let x0 = dx * w;
            let x1 = x0 + w;
            let mut sum = [0_usize; 3];
            for sy in y0 / THUMB_SIDE..y1.div_ceil(THUMB_SIDE) {
                let wy = y1.min((sy + 1) * THUMB_SIDE) - y0.max(sy * THUMB_SIDE);
                for sx in x0 / THUMB_SIDE..x1.div_ceil(THUMB_SIDE) {
                    let wx = x1.min((sx + 1) * THUMB_SIDE) - x0.max(sx * THUMB_SIDE);
                    let src =
                        ((sy + usize::from(region.y)) * GRID + sx + usize::from(region.x)) * 3;
                    for c in 0..3 {
                        sum[c] += usize::from(frame[src + c]) * wx * wy;
                    }
                }
            }
            let dst = (dy * THUMB_SIDE + dx) * 3;
            for c in 0..3 {
                result[dst + c] = ((sum[c] + w * h / 2) / (w * h)) as u8;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn black_border_region(frames: &[GridFrame]) -> Option<VisualRegion> {
        let mut detector = BorderDetector::new();
        for frame in frames {
            detector.observe(frame);
        }
        detector.region()
    }

    fn frame(region: VisualRegion, value: u8) -> GridFrame {
        let mut frame = [0; GRID_BYTES];
        for y in usize::from(region.y)..usize::from(region.y + region.height) {
            for x in usize::from(region.x)..usize::from(region.x + region.width) {
                let i = (y * GRID + x) * 3;
                frame[i..i + 3].fill(value);
            }
        }
        frame
    }

    #[test]
    fn stable_borders_are_measured_before_resampling() {
        for region in [
            VisualRegion {
                x: 0,
                y: 8,
                width: 64,
                height: 48,
            },
            VisualRegion {
                x: 16,
                y: 0,
                width: 32,
                height: 64,
            },
            VisualRegion {
                x: 7,
                y: 9,
                width: 50,
                height: 46,
            },
        ] {
            let samples: Vec<_> = (0..8).map(|i| frame(region, 100 + i)).collect();
            assert_eq!(black_border_region(&samples), Some(region));
            assert_eq!(thumbnail(&samples[0], region), [100; 768]);
        }
    }

    #[test]
    fn rejects_dark_asymmetric_and_intermittent_borders() {
        let region = VisualRegion {
            x: 0,
            y: 8,
            width: 64,
            height: 48,
        };
        let mut samples = vec![frame(region, 128); 8];
        samples[7] = frame(VisualRegion::FULL, 128);
        assert_eq!(black_border_region(&samples), None);
        let asymmetric = VisualRegion {
            x: 0,
            y: 8,
            width: 64,
            height: 56,
        };
        assert_eq!(black_border_region(&[frame(asymmetric, 128); 8]), None);
        assert_eq!(black_border_region(&[[0; GRID_BYTES]; 8]), None);
        assert_eq!(black_border_region(&samples[..7]), None);
    }

    #[test]
    fn full_frame_thumbnail_averages_exact_cells() {
        let raw = std::array::from_fn(|i| {
            let pixel = i / 3;
            ((pixel / GRID / 4) * 16 + pixel % GRID / 4) as u8
        });
        let expected = std::array::from_fn(|i| (i / 3) as u8);
        assert_eq!(thumbnail(&raw, VisualRegion::FULL), expected);
    }
}
