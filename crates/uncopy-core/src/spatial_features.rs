//! Independent, bounded spatial feature extraction experiments.
//! These are frame-level proposals, not verified shared-footage evidence.
pub mod cache;
pub mod comparison;
pub mod correspondence;
pub mod dense_geometry;
pub mod discovery;
pub mod inventory;
pub mod library;
pub mod library_verification;
pub mod native_refinement;
pub mod pair_search;
pub mod phase_probe;
mod retrieval;
pub mod sketches;
pub mod storage;
pub mod temporal;
pub mod timestamps;
pub mod verification;

use crate::media_process;
use std::{io, path::Path, process::Command};

/// Supported long-edge sizes for the first extraction prototype.
pub const SPATIAL_FRAME_SIZES: [usize; 3] = [64, 96, 128];
const RADII: [usize; 3] = [4, 8, 12];
const PER_SCALE: usize = 64;

/// An aspect-preserving grayscale raster in decoded pixel coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpatialFrame {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl SpatialFrame {
    /// Validate dimensions and exact raster length before feature extraction.
    pub fn new(width: usize, height: usize, pixels: Vec<u8>) -> io::Result<Self> {
        if width == 0
            || height == 0
            || width.max(height) > 128
            || width.checked_mul(height) != Some(pixels.len())
        {
            return Err(io::Error::other("invalid spatial frame dimensions"));
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    fn at(&self, x: usize, y: usize) -> i32 {
        i32::from(self.pixels[y * self.width + x])
    }
}

fn parse_pgm(bytes: &[u8]) -> io::Result<SpatialFrame> {
    let bad = || io::Error::other("invalid spatial PGM frame");
    let mut fields = bytes.splitn(4, |&b| b == b'\n');
    if fields.next() != Some(&b"P5"[..]) {
        return Err(bad());
    }
    let size = std::str::from_utf8(fields.next().ok_or_else(bad)?).map_err(|_| bad())?;
    let mut dims = size.split_whitespace();
    let width = dims
        .next()
        .ok_or_else(bad)?
        .parse::<usize>()
        .map_err(|_| bad())?;
    let height = dims
        .next()
        .ok_or_else(bad)?
        .parse::<usize>()
        .map_err(|_| bad())?;
    if dims.next().is_some() || fields.next() != Some(&b"255"[..]) {
        return Err(bad());
    }
    SpatialFrame::new(width, height, fields.next().ok_or_else(bad)?.to_vec())
}

/// Decode one frame near a requested nonnegative seek position.
/// FFmpeg applies its normal display rotation. The raster preserves coded
/// pixel aspect ratio after rotation; sample aspect ratio is not corrected.
/// The requested seek time is NOT a measured presentation timestamp.
pub fn decode_spatial_frame(
    path: &Path,
    seek_seconds: f64,
    long_edge: usize,
) -> io::Result<SpatialFrame> {
    if !seek_seconds.is_finite() || seek_seconds < 0.0 || !SPATIAL_FRAME_SIZES.contains(&long_edge)
    {
        return Err(io::Error::other("invalid spatial frame request"));
    }
    let mut command = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let seek = format!("{seek_seconds:.6}");
    let filter = format!(
        "scale={long_edge}:{long_edge}:force_original_aspect_ratio=decrease:flags=area,format=gray"
    );
    command
        .args(["-nostdin", "-v", "error", "-protocol_whitelist", "file"])
        .args(["-ss", &seek, "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-frames:v",
            "1",
            "-filter_threads",
            "1",
            "-threads",
            "1",
            "-vf",
            &filter,
            "-c:v",
            "pgm",
            "-f",
            "image2pipe",
            "pipe:1",
        ]);
    let output = media_process::capture(&mut command, long_edge * long_edge + 128)?;
    if !output.status.success() {
        return Err(io::Error::other("spatial frame decode failed"));
    }
    let frame = parse_pgm(&output.stdout)?;
    if frame.width.max(frame.height) > long_edge {
        return Err(io::Error::other(
            "spatial frame exceeds requested resolution",
        ));
    }
    Ok(frame)
}

/// Maximum frames in one bounded batch decode.
pub const MAX_SPATIAL_BATCH: usize = 64;

/// Decode a regular 4 Hz raster window in a single FFmpeg process.
/// Requested seek origin and synthetic 4 Hz schedule are not measured PTS.
/// FFmpeg's fps filter can duplicate/drop frames. A short decode is an
/// explicit error, never a silently padded or truncated successful result.
pub fn decode_spatial_batch(
    path: &Path,
    seek_seconds: f64,
    count: usize,
    long_edge: usize,
) -> io::Result<Vec<SpatialFrame>> {
    if count > MAX_SPATIAL_BATCH {
        return Err(io::Error::other("invalid spatial batch request"));
    }
    decode_spatial_extended_batch(path, seek_seconds, count, long_edge)
}

/// Explicit experimental limit for longer scheduled decodes.
/// Native timestamp decoding retains its original independent limits.
pub const MAX_EXTENDED_SPATIAL_BATCH: usize = 256;

/// Same raster filter and 30-second subprocess timeout as the reference
/// decoder, with a larger output cap. Separate seeks can change frame
/// selection at batch boundaries; compare evidence before changing defaults.
pub fn decode_spatial_extended_batch(
    path: &Path,
    seek_seconds: f64,
    count: usize,
    long_edge: usize,
) -> io::Result<Vec<SpatialFrame>> {
    if !seek_seconds.is_finite()
        || seek_seconds < 0.0
        || !(1..=MAX_EXTENDED_SPATIAL_BATCH).contains(&count)
        || !SPATIAL_FRAME_SIZES.contains(&long_edge)
    {
        return Err(io::Error::other("invalid spatial batch request"));
    }
    let mut command = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let seek = format!("{seek_seconds:.6}");
    let count_arg = count.to_string();
    let filter = format!(
        "fps=4:start_time=0,scale={long_edge}:{long_edge}:force_original_aspect_ratio=decrease:flags=area,format=gray"
    );
    command
        .args(["-nostdin", "-v", "error", "-protocol_whitelist", "file"])
        .args(["-ss", &seek, "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-frames:v",
            &count_arg,
            "-filter_threads",
            "1",
            "-threads",
            "1",
            "-vf",
            &filter,
            "-c:v",
            "pgm",
            "-f",
            "image2pipe",
            "pipe:1",
        ]);
    let output = media_process::capture(&mut command, count * (long_edge * long_edge + 128))?;
    if !output.status.success() {
        return Err(io::Error::other("spatial batch decode failed"));
    }
    parse_pgm_batch(&output.stdout, count, long_edge)
}

// FFmpeg emits a simple P5 header per raster. Delimit by validated raster
// size, not by scanning for a magic byte pattern inside binary pixels.
fn parse_pgm_batch(bytes: &[u8], count: usize, long_edge: usize) -> io::Result<Vec<SpatialFrame>> {
    let frames = parse_pgm_window(bytes, count, long_edge)?;
    if frames.len() != count {
        return Err(io::Error::other("incomplete spatial PGM batch"));
    }
    Ok(frames)
}

fn parse_pgm_window(
    mut bytes: &[u8],
    count: usize,
    long_edge: usize,
) -> io::Result<Vec<SpatialFrame>> {
    let bad = || io::Error::other("invalid or incomplete spatial PGM batch");
    let mut frames = Vec::with_capacity(count);
    while !bytes.is_empty() && frames.len() < count {
        let mut fields = bytes.splitn(4, |&b| b == b'\n');
        if fields.next() != Some(&b"P5"[..]) {
            return Err(bad());
        }
        let size = std::str::from_utf8(fields.next().ok_or_else(bad)?).map_err(|_| bad())?;
        let mut dims = size.split_whitespace();
        let width = dims
            .next()
            .ok_or_else(bad)?
            .parse::<usize>()
            .map_err(|_| bad())?;
        let height = dims
            .next()
            .ok_or_else(bad)?
            .parse::<usize>()
            .map_err(|_| bad())?;
        if dims.next().is_some()
            || width == 0
            || height == 0
            || width.max(height) > long_edge
            || fields.next() != Some(&b"255"[..])
        {
            return Err(bad());
        }
        let pixels = fields.next().ok_or_else(bad)?;
        let len = width.checked_mul(height).ok_or_else(bad)?;
        let raster = pixels.get(..len).ok_or_else(bad)?;
        frames.push(SpatialFrame::new(width, height, raster.to_vec())?);
        bytes = &pixels[len..];
    }
    if frames.is_empty() || !bytes.is_empty() {
        return Err(bad());
    }
    Ok(frames)
}

/// A scale-labelled corner and normalized luminance patch descriptor.
/// Coordinates are pixel centers in the decoded raster, not source pixels.
/// The descriptor is contrast-normalized, not rotation invariant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpatialFeature {
    pub x: u16,
    pub y: u16,
    pub radius: u8,
    pub response: u64,
    pub descriptor: [i8; 64],
}

impl SpatialFeature {
    /// Squared Euclidean descriptor distance; lower is more similar.
    /// This is a retrieval cue, not a calibrated confidence or match verdict.
    pub fn distance(&self, other: &Self) -> u32 {
        self.descriptor
            .iter()
            .zip(other.descriptor)
            .map(|(&a, b)| {
                let d = i32::from(a) - i32::from(b);
                (d * d) as u32
            })
            .sum()
    }
}

// A scaled second-moment response: det / trace rejects straight edges and
// flat regions. The bounded 3x3 sampling window fits inside each patch.
fn response(frame: &SpatialFrame, x: usize, y: usize, radius: usize) -> u64 {
    let step = radius / 4;
    let (mut xx, mut yy, mut xy) = (0i64, 0i64, 0i64);
    for v in [y - step, y, y + step] {
        for u in [x - step, x, x + step] {
            let dx = i64::from(frame.at(u + step, v) - frame.at(u - step, v));
            let dy = i64::from(frame.at(u, v + step) - frame.at(u, v - step));
            xx += dx * dx;
            yy += dy * dy;
            xy += dx * dy;
        }
    }
    ((xx * yy - xy * xy).max(0) / (xx + yy + 1)) as u64
}

// Eight by eight area-averaged cells, each covering radius/4 pixels.
// Removing the mean and normalizing the vector suppresses linear
// luminance changes; clipping, nonlinear changes and rotation may differ.
fn describe(frame: &SpatialFrame, x: usize, y: usize, radius: usize) -> Option<[i8; 64]> {
    let step = radius / 4;
    let mut cells = [0i32; 64];
    for (i, cell) in cells.iter_mut().enumerate() {
        let u = x - radius + (i % 8) * step;
        let v = y - radius + (i / 8) * step;
        for row in v..v + step {
            for col in u..u + step {
                *cell += frame.at(col, row);
            }
        }
    }
    let sum: i32 = cells.iter().sum();
    let centered = cells.map(|c| 64 * c - sum);
    let norm = centered
        .iter()
        .map(|&c| f64::from(c).powi(2))
        .sum::<f64>()
        .sqrt();
    if norm == 0.0 {
        return None;
    }
    Some(centered.map(|c| (f64::from(c) * 127.0 / norm).round() as i8))
}

// Estimate a dominant directed gradient on a circular neighborhood and
// resample a patch in that orientation. The descriptor is deliberately a
// separate research profile; near-symmetric gradients can be unstable.
fn describe_oriented(frame: &SpatialFrame, x: usize, y: usize, radius: usize) -> Option<[i8; 64]> {
    let (mut gx, mut gy) = (0.0, 0.0);
    let r = radius as isize;
    for v in -r + 1..r {
        for u in -r + 1..r {
            let weight = r * r - u * u - v * v;
            if weight <= 0 {
                continue;
            }
            let i = (x as isize + u) as usize;
            let j = (y as isize + v) as usize;
            gx += weight as f64 * f64::from(frame.at(i + 1, j) - frame.at(i - 1, j));
            gy += weight as f64 * f64::from(frame.at(i, j + 1) - frame.at(i, j - 1));
        }
    }
    let norm = gx.hypot(gy);
    if norm < 1.0 {
        return None;
    }
    let (a, b) = (gx / norm, gy / norm);
    let step = radius as f64 / 4.0;
    let mut cells = [0.0; 64];
    for (i, cell) in cells.iter_mut().enumerate() {
        for dy in [-0.25, 0.25] {
            for dx in [-0.25, 0.25] {
                let u = ((i % 8) as f64 - 3.5 + dx) * step;
                let v = ((i / 8) as f64 - 3.5 + dy) * step;
                *cell += verification::bilinear(
                    frame,
                    x as f64 + a * u - b * v,
                    y as f64 + b * u + a * v,
                )?;
            }
        }
    }
    let mean = cells.iter().sum::<f64>() / 64.0;
    let centered = cells.map(|c| c - mean);
    let norm = centered.iter().map(|c| c * c).sum::<f64>().sqrt();
    if norm < 1.0 {
        return None;
    }
    Some(centered.map(|c| (c * 127.0 / norm).round() as i8))
}

/// Extract at most 192 features: 64 per patch scale, with deterministic
/// spatial suppression and ordering. The bounded input needs no index or
/// persistent cache. Very narrow rasters may legitimately yield no features.
pub fn extract_spatial_features(frame: &SpatialFrame) -> Vec<SpatialFeature> {
    extract(frame, false)
}

/// Experimental gradient-oriented descriptor profile. Keep the original
/// upright extraction available; compare repeatability before adoption.
pub fn extract_oriented_spatial_features(frame: &SpatialFrame) -> Vec<SpatialFeature> {
    extract(frame, true)
}

fn extract(frame: &SpatialFrame, oriented: bool) -> Vec<SpatialFeature> {
    let mut result = Vec::new();
    for radius in RADII {
        if frame.width <= 2 * radius || frame.height <= 2 * radius {
            continue;
        }
        let mut candidates = Vec::new();
        for y in radius..frame.height - radius {
            for x in radius..frame.width - radius {
                let score = response(frame, x, y, radius);
                if score >= 256 {
                    candidates.push((std::cmp::Reverse(score), y, x));
                }
            }
        }
        candidates.sort_unstable();
        let mut selected: Vec<(usize, usize)> = Vec::new();
        for (std::cmp::Reverse(score), y, x) in candidates {
            if selected
                .iter()
                .any(|&(u, v)| x.abs_diff(u) < radius && y.abs_diff(v) < radius)
            {
                continue;
            }
            let descriptor = if oriented {
                describe_oriented(frame, x, y, radius)
            } else {
                describe(frame, x, y, radius)
            };
            if let Some(descriptor) = descriptor {
                selected.push((x, y));
                result.push(SpatialFeature {
                    x: x as u16,
                    y: y as u16,
                    radius: radius as u8,
                    response: score,
                    descriptor,
                });
                if selected.len() == PER_SCALE {
                    break;
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern() -> SpatialFrame {
        let mut state = 1234567u32;
        let pixels = (0..96 * 64)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 25) as u8 + 32
            })
            .collect();
        SpatialFrame::new(96, 64, pixels).unwrap()
    }

    #[test]
    fn raster_validation_and_binary_pgm() {
        assert!(SpatialFrame::new(129, 1, vec![0; 129]).is_err());
        assert!(SpatialFrame::new(0, 4, vec![]).is_err());
        assert!(SpatialFrame::new(2, 2, vec![0; 3]).is_err());
        let frame = parse_pgm(b"P5\n2 2\n255\n\x00\n\xff\x20").unwrap();
        assert_eq!(frame.pixels(), &[0, 10, 255, 32]);
        assert!(parse_pgm(b"P5\n2 2\n255\nabc").is_err());
    }

    #[test]
    fn pgm_batch_uses_exact_binary_lengths() {
        let bytes = b"P5\n2 2\n255\nP5\n\xffP5\n2 2\n255\n\x00\n\xff\x20";
        let frames = parse_pgm_batch(bytes, 2, 64).unwrap();
        assert_eq!(frames[0].pixels(), b"P5\n\xff");
        assert_eq!(frames[1].pixels(), &[0, 10, 255, 32]);
        assert!(parse_pgm_batch(bytes, 1, 64).is_err());
        assert!(parse_pgm_batch(bytes, 3, 64).is_err());
        assert!(parse_pgm_batch(&bytes[..bytes.len() - 1], 2, 64).is_err());
    }

    #[test]
    fn flat_and_narrow_frames_have_no_features() {
        for (width, height) in [(96, 64), (128, 3)] {
            let frame = SpatialFrame::new(width, height, vec![100; width * height]).unwrap();
            assert!(extract_spatial_features(&frame).is_empty());
        }
    }

    #[test]
    fn feature_extraction_is_bounded_and_deterministic() {
        let frame = pattern();
        let features = extract_spatial_features(&frame);
        assert!(!features.is_empty());
        assert!(features.len() <= PER_SCALE * RADII.len());
        assert_eq!(features, extract_spatial_features(&frame));
        for feature in &features {
            let radius = usize::from(feature.radius);
            let (x, y) = (usize::from(feature.x), usize::from(feature.y));
            assert!(x >= radius && y >= radius);
            assert!(x + radius < frame.width() && y + radius < frame.height());
            assert_eq!(feature.distance(feature), 0);
        }
    }

    #[test]
    fn exact_translation_and_linear_brightness_preserve_patch_descriptor() {
        let frame = pattern();
        let mut pixels = vec![0; 96 * 64];
        for y in 0..61 {
            for x in 0..91 {
                pixels[(y + 3) * 96 + x + 5] = frame.pixels()[y * 96 + x] + 30;
            }
        }
        let shifted = SpatialFrame::new(96, 64, pixels).unwrap();
        for radius in RADII {
            assert_eq!(
                describe(&frame, 40, 30, radius),
                describe(&shifted, 45, 33, radius)
            );
        }
    }

    #[test]
    fn oriented_descriptor_exact_quarter_turn() {
        let source = pattern();
        let mut pixels = vec![0; source.width() * source.height()];
        for y in 0..source.height() {
            for x in 0..source.width() {
                pixels[x * source.height() + source.height() - 1 - y] =
                    source.pixels()[y * source.width() + x];
            }
        }
        let target = SpatialFrame::new(source.height(), source.width(), pixels).unwrap();
        for radius in RADII {
            let a = describe_oriented(&source, 40, 30, radius).unwrap();
            let b = describe_oriented(&target, 33, 40, radius).unwrap();
            let error: i32 = a
                .iter()
                .zip(b)
                .map(|(&u, v)| {
                    let d = i32::from(u) - i32::from(v);
                    d * d
                })
                .sum();
            assert!(error <= 4, "{radius}: {error}");
        }
    }

    #[test]
    fn invalid_decode_requests_do_not_spawn_ffmpeg() {
        let path = Path::new("not-a-video");
        assert!(decode_spatial_frame(path, f64::NAN, 96).is_err());
        assert!(decode_spatial_frame(path, -1.0, 96).is_err());
        assert!(decode_spatial_frame(path, 0.0, 512).is_err());
    }
}
