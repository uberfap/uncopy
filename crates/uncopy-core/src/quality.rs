//! Local, sampled visual evidence. These features describe decoded pixels,
//! not provenance or the perceptual quality of an entire file.
use std::{io, path::Path};

mod decode;
mod detail;
pub use detail::{
    DetailComparison, DetailCorrection, DetailMap, DetailSample, DetailSource, DetailVerdict,
    Patch as DetailPatch, compare_detail, compare_detail_map,
};

/// Measurements from several independent positions in one video interval.
#[derive(Debug, Clone, PartialEq)]
pub struct QualityReport {
    /// Displayed pixel dimensions after decoder autorotation.
    pub width: usize,
    pub height: usize,
    pub sampled_frames: usize,
    /// Mean absolute second difference per axis, in 8-bit luma units.
    pub sharpness: f64,
    /// Excess luma discontinuity at eight-pixel boundaries, in luma units.
    pub block_edges: f64,
    /// Consistent integer resampling signature across both axes and frames.
    pub possible_upscale: Option<usize>,
    /// Adjacent pairs within bursts only. No comparisons across seeks.
    pub transitions: usize,
    /// Downsampled luma planes that were identical, including still scenes.
    pub repeated: usize,
}

impl QualityReport {
    /// Hypothetical source dimensions, only for a detected integer signature.
    pub fn detail_grid(&self) -> Option<(usize, usize)> {
        let factor = self.possible_upscale?;
        Some((self.width / factor, self.height / factor))
    }
}

#[derive(Default, Clone, Copy)]
struct Bin {
    edges: u64,
    curvature: u64,
    third: u64,
    count: u64,
}

// 24 covers all phases for 2×, 3×, 4× and 8-pixel codec boundaries.
#[derive(Default)]
struct Axis([Bin; 24]);

impl Axis {
    fn add(&mut self, phase: usize, a: u8, b: u8, c: u8, d: u8) {
        let bin = &mut self.0[phase % 24];
        bin.count += 1;
        bin.edges += u64::from(a.abs_diff(b));
        bin.third += u64::from(
            (i16::from(a) - 3 * i16::from(b) + 3 * i16::from(c) - i16::from(d)).unsigned_abs(),
        );
        bin.curvature += u64::from((i16::from(a) - 2 * i16::from(b) + i16::from(c)).unsigned_abs());
    }

    fn measure(&self) -> (f64, f64, Option<usize>) {
        let edges = self.0.map(|b| b.edges as f64 / b.count.max(1) as f64);
        let curve = self.0.map(|b| b.curvature as f64 / b.count.max(1) as f64);
        let sharpness = curve.iter().sum::<f64>() / 24.0;
        let boundary = (edges[0] + edges[8] + edges[16]) / 3.0;
        let interior = (edges.iter().sum::<f64>() - 3.0 * boundary) / 21.0;
        let factor = if sharpness < 0.3 {
            None
        } else {
            // Interpolation redistributes edge energy periodically. Require
            // the pattern to recur outside codec boundaries too.
            let third = self.0.map(|b| b.third as f64 / b.count.max(1) as f64);
            signature(&edges, &curve, &third)
        };
        (sharpness, (boundary - interior).max(0.0), factor)
    }
}

fn signature(edges: &[f64; 24], values: &[f64; 24], third: &[f64; 24]) -> Option<usize> {
    // Nearest-neighbour copies have almost no change inside each group.
    // Avoid mistaking 8-pixel blocks for a smaller repeating grid.
    for k in [4, 3, 2] {
        let on = edges.iter().step_by(k).sum::<f64>();
        let off = edges.iter().sum::<f64>() - on;
        if off < 0.02 * on && edges.iter().step_by(k).filter(|&&e| e > 0.05).count() >= 24 / k - 1 {
            return Some(k);
        }
    }
    // With centered 2× linear interpolation the second differences occur
    // in nearly equal pairs. Their difference alternates high/low.
    let odd = third.iter().skip(1).step_by(2).sum::<f64>();
    let even = third.iter().step_by(2).sum::<f64>();
    if odd > 2.0 * even && odd > 6.0 {
        return Some(2);
    }

    let mean = values.iter().sum::<f64>() / 24.0;
    if mean < 0.1 {
        return None;
    }
    for k in [3, 4] {
        let mut phases = [0.0; 4];
        for (i, value) in values.iter().enumerate() {
            phases[i % k] += value / (24 / k) as f64;
        }
        let mut signal = 0.0;
        let mut residual = 0.0;
        for (i, value) in values.iter().enumerate() {
            signal += (phases[i % k] - mean).abs();
            residual += (value - phases[i % k]).abs();
        }
        if signal > mean * 24.0 * 0.25 && signal > residual * 1.5 {
            return Some(k);
        }
    }
    None
}

fn spatial(width: usize, height: usize, pixels: &[u8]) -> (f64, f64, Option<usize>) {
    let mut horizontal = Axis::default();
    let mut vertical = Axis::default();
    // Sample complete lines so the stride cannot alias the measured phase.
    for y in (0..height).step_by((height / 320).max(1)) {
        let row = &pixels[y * width..(y + 1) * width];
        for (x, p) in row.windows(4).enumerate() {
            horizontal.add(x + 1, p[0], p[1], p[2], p[3]);
        }
    }
    for x in (0..width).step_by((width / 320).max(1)) {
        for y in 1..height - 2 {
            let i = y * width + x;
            vertical.add(
                y,
                pixels[i - width],
                pixels[i],
                pixels[i + width],
                pixels[i + 2 * width],
            );
        }
    }
    let (sx, bx, fx) = horizontal.measure();
    let (sy, by, fy) = vertical.measure();
    let factor = fx.filter(|&k| fy == fx && width.is_multiple_of(k) && height.is_multiple_of(k));
    ((sx + sy) / 2.0, (bx + by) / 2.0, factor)
}

/// Sample a half-open local video interval in seconds with FFmpeg on PATH.
/// Decodes three native frames and up to 16 consecutive thumbnails at each
/// position. Refuses incomplete spatial samples and resolution changes.
pub fn inspect_quality(path: &Path, start: f64, end: f64) -> io::Result<QualityReport> {
    if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
        return Err(io::Error::other("invalid quality interval"));
    }
    let path = path.canonicalize()?;
    if !path.is_file() {
        return Err(io::Error::other("expected a local video file"));
    }
    let mut report = QualityReport {
        width: 0,
        height: 0,
        sampled_frames: 0,
        sharpness: 0.0,
        block_edges: 0.0,
        possible_upscale: None,
        transitions: 0,
        repeated: 0,
    };
    let span = (end - start) / 3.0;
    for slot in 0..3 {
        // Midpoints give the same three positions in reverse alignments.
        let time = start + (slot as f64 + 0.5) * span;
        let length = (0.5 * span).min(1.0);
        let (width, height, pixels) = decode::picture(&path, time, length)?;
        if slot != 0 && (width, height) != (report.width, report.height) {
            return Err(io::Error::other(
                "video dimensions changed in the sampled range",
            ));
        }
        report.width = width;
        report.height = height;
        let (sharpness, edges, factor) = spatial(width, height, &pixels);
        report.sharpness += sharpness / 3.0;
        report.block_edges += edges / 3.0;
        if slot == 0 {
            report.possible_upscale = factor;
        } else if report.possible_upscale != factor {
            report.possible_upscale = None;
        }
        report.sampled_frames += 1;
        let (pairs, repeats) = decode::burst(&path, time, length)?;
        report.transitions += pairs;
        report.repeated += repeats;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flat_and_blocked_images_are_not_upscales() {
        assert_eq!(spatial(240, 240, &[100; 240 * 240]), (0.0, 0.0, None));
        let blocks: Vec<u8> = (0..240 * 240)
            .map(|i| (((i % 240) / 8 + i / 1920) % 2) * 100)
            .map(|v| v as u8)
            .collect();
        let (_, excess, factor) = spatial(240, 240, &blocks);
        assert!(excess > 90.0);
        assert_eq!(factor, None);
    }
}
