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
    if region.is_full_frame() {
        full_thumbnail(frame)
    } else {
        weighted_thumbnail(frame, region)
    }
}

// For the full 64x64 region every integer overlap weight is 16 in each
// dimension. Cancel the common factor 256: the old weighted average is
// exactly (sum + 8) / 16 in each channel. No interpolation or new rounding.
fn full_thumbnail(frame: &GridFrame) -> Thumbnail {
    const BLOCK: usize = GRID / THUMB_SIDE;
    const ROW: usize = GRID * 3;
    const _: () = assert!(BLOCK == 4 && GRID == BLOCK * THUMB_SIDE);
    let mut out = [0; THUMB_SIDE * THUMB_SIDE * 3];
    for (dy, strip) in frame.as_chunks::<{ 4 * ROW }>().0.iter().enumerate() {
        // Four source rows contribute to each output row. Widen before
        // addition; the largest possible channel sum is 16 * 255 = 4080.
        let mut row = [[0u16; 3]; THUMB_SIDE];
        for source in strip.as_chunks::<ROW>().0 {
            for (dst, block) in row.iter_mut().zip(source.as_chunks::<12>().0) {
                for (channel, sum) in dst.iter_mut().enumerate() {
                    *sum += u16::from(block[channel])
                        + u16::from(block[channel + 3])
                        + u16::from(block[channel + 6])
                        + u16::from(block[channel + 9]);
                }
            }
        }
        let offset = dy * THUMB_SIDE * 3;
        for (dst, sums) in out[offset..offset + THUMB_SIDE * 3]
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(row)
        {
            for (v, sum) in dst.iter_mut().zip(sums) {
                *v = ((sum + 8) / 16) as u8;
            }
        }
    }
    out
}

fn weighted_thumbnail(frame: &GridFrame, region: VisualRegion) -> Thumbnail {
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

/// Exact area integration of a piecewise-constant RGB grid. Reuse this
/// prefix table when testing many rectangles on the same decoded frame.
/// At fractional thumbnail-cell boundaries (integer 1/16 grid units),
/// the integral is the full-pixel prefix plus two strips and one corner.
/// The four-corner difference therefore equals the original integer
/// overlap-weight sum, including its rounding, for every legal region.
#[derive(Clone)]
pub(crate) struct GridIntegral {
    prefix: Vec<[u32; 3]>,
}

impl GridIntegral {
    const STRIDE: usize = GRID + 1;
    const UNIT: usize = THUMB_SIDE;

    pub(crate) fn new(frame: &GridFrame) -> Self {
        let mut table = Self {
            prefix: vec![[0; 3]; Self::STRIDE * Self::STRIDE],
        };
        table.update(frame);
        table
    }

    pub(crate) fn update(&mut self, frame: &GridFrame) {
        // Row 0 and column 0 stay zero between frames; every other entry
        // is overwritten in row-major order. Maximum prefix is 64²*255.
        for (y, row) in frame.as_chunks::<{ GRID * 3 }>().0.iter().enumerate() {
            let mut running = [0_u32; 3];
            for (x, pixel) in row.as_chunks::<3>().0.iter().enumerate() {
                let previous = self.prefix[y * Self::STRIDE + x + 1];
                for c in 0..3 {
                    running[c] += u32::from(pixel[c]);
                    self.prefix[(y + 1) * Self::STRIDE + x + 1][c] = previous[c] + running[c];
                }
            }
        }
    }

    fn at(&self, x: usize, y: usize) -> [u32; 3] {
        let (ix, dx) = (x / Self::UNIT, x % Self::UNIT);
        let (iy, dy) = (y / Self::UNIT, y % Self::UNIT);
        let p = |x, y| self.prefix[y * Self::STRIDE + x];
        let base = p(ix, iy);
        let col = if dx == 0 { base } else { p(ix + 1, iy) };
        let row = if dy == 0 { base } else { p(ix, iy + 1) };
        let corner = if dx == 0 || dy == 0 {
            base
        } else {
            p(ix + 1, iy + 1)
        };
        std::array::from_fn(|c| {
            let mut value = base[c] * (Self::UNIT * Self::UNIT) as u32;
            value += (col[c] - base[c]) * (Self::UNIT * dx) as u32;
            value += (row[c] - base[c]) * (Self::UNIT * dy) as u32;
            if dx != 0 && dy != 0 {
                value += (corner[c] + base[c] - col[c] - row[c]) * (dx * dy) as u32;
            }
            // Maximum scaled integral is 64²*255*256 < 2³².
            value
        })
    }

    pub(crate) fn thumbnail(&self, region: VisualRegion) -> Thumbnail {
        let mut out = [0; THUMB_SIDE * THUMB_SIDE * 3];
        let x = usize::from(region.x) * Self::UNIT;
        let y = usize::from(region.y) * Self::UNIT;
        let w = usize::from(region.width);
        let h = usize::from(region.height);
        debug_assert!(
            w > 0
                && h > 0
                && x + w * Self::UNIT <= GRID * Self::UNIT
                && y + h * Self::UNIT <= GRID * Self::UNIT
        );
        let denominator = (w * h) as u32;
        let mut previous: [[u32; 3]; THUMB_SIDE + 1] =
            std::array::from_fn(|i| self.at(x + i * w, y));
        for dy in 0..THUMB_SIDE {
            let next: [[u32; 3]; THUMB_SIDE + 1] =
                std::array::from_fn(|i| self.at(x + i * w, y + (dy + 1) * h));
            for dx in 0..THUMB_SIDE {
                let k = (dy * THUMB_SIDE + dx) * 3;
                for c in 0..3 {
                    let sum = next[dx + 1][c] + previous[dx][c] - next[dx][c] - previous[dx + 1][c];
                    out[k + c] = ((sum + denominator / 2) / denominator) as u8;
                }
            }
            previous = next;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integral_thumbnails_match_weighted_oracle_all_mixed_lattice_and_fractional_sizes() {
        let mut state = 0x173a9847_u32;
        let mut next = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 24) as u8
        };
        let mut grid = [0; GRID_BYTES];
        let mut integral = GridIntegral::new(&grid);
        for case in 0..3 {
            grid = if case == 0 {
                [255; GRID_BYTES]
            } else {
                std::array::from_fn(|_| next())
            };
            integral.update(&grid);
            for l in (0..=24).step_by(4) {
                for t in (0..=24).step_by(4) {
                    for r in (0..=24).step_by(4) {
                        for b in (0..=24).step_by(4) {
                            if l + r > 32 || t + b > 32 {
                                continue;
                            }
                            let region = VisualRegion {
                                x: l,
                                y: t,
                                width: 64 - l - r,
                                height: 64 - t - b,
                            };
                            assert_eq!(
                                integral.thumbnail(region),
                                weighted_thumbnail(&grid, region)
                            );
                        }
                    }
                }
            }
            for _ in 0..1024 {
                let x = next() % 64;
                let y = next() % 64;
                let width = 1 + next() % (64 - x);
                let height = 1 + next() % (64 - y);
                let region = VisualRegion {
                    x,
                    y,
                    width,
                    height,
                };
                assert_eq!(
                    integral.thumbnail(region),
                    weighted_thumbnail(&grid, region)
                );
            }
        }
    }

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
    fn full_thumbnail_matches_weighted_reference() {
        // Every possible 4x4 sum, including +8 rounding ties, maximum
        // intensity and channel independence, packed into 256 cells/frame.
        for first in (0..=4080).step_by(256) {
            let frame = std::array::from_fn(|i| {
                let x = i / 3 % GRID;
                let y = i / 3 / GRID;
                let cell = y / 4 * 16 + x / 4;
                let sum = (first + cell + i % 3).min(4080usize);
                let pos = y % 4 * 4 + x % 4;
                sum.saturating_sub(pos * 255).min(255) as u8
            });
            assert_eq!(
                thumbnail(&frame, VisualRegion::FULL),
                weighted_thumbnail(&frame, VisualRegion::FULL)
            );
        }
        let mut seed = 43_u32;
        for _ in 0..64 {
            let frame = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            });
            assert_eq!(
                thumbnail(&frame, VisualRegion::FULL),
                weighted_thumbnail(&frame, VisualRegion::FULL)
            );
            for region in [
                VisualRegion {
                    x: 7,
                    y: 9,
                    width: 50,
                    height: 46,
                },
                VisualRegion {
                    x: 1,
                    y: 0,
                    width: 63,
                    height: 64,
                },
            ] {
                assert_eq!(
                    thumbnail(&frame, region),
                    weighted_thumbnail(&frame, region)
                );
            }
        }
    }

    /// Generated microbenchmark, not a decoding or library throughput claim.
    #[test]
    #[ignore = "opt-in release-mode microbenchmark"]
    fn benchmark_full_thumbnail() {
        use std::{hint::black_box, time::Instant};
        let mut seed = 73_u32;
        let frames: Vec<GridFrame> = (0..64)
            .map(|_| {
                std::array::from_fn(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
            })
            .collect();
        let run = |fast| {
            let now = Instant::now();
            let mut checksum = 0u64;
            for frame in frames.iter().cycle().take(8192) {
                let region = black_box(VisualRegion::FULL);
                let result = if fast {
                    thumbnail(black_box(frame), region)
                } else {
                    weighted_thumbnail(black_box(frame), region)
                };
                checksum += u64::from(black_box(result)[0]);
            }
            (now.elapsed(), checksum)
        };
        for trial in 0..6 {
            let (reference, fast) = if trial % 2 == 0 {
                (run(false), run(true))
            } else {
                let f = run(true);
                (run(false), f)
            };
            assert_eq!(reference.1, fast.1);
            println!(
                "trial={trial} grids=8192 reference={:?} specialized={:?} checksum={}",
                reference.0, fast.0, fast.1
            );
        }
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
