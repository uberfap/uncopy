//! Bounded native-frame timing diagnostics. No synthetic fps grid.
use super::{MAX_SPATIAL_BATCH, SPATIAL_FRAME_SIZES, SpatialFrame, parse_pgm_batch};
use crate::media_process;
use std::{collections::BTreeMap, io, path::Path, process::Command};

use super::{
    correspondence::Similarity,
    temporal::{AlignedPair, SequenceCheck, verify_aligned_sequence},
    verification::verify_similarity,
};

/// Timestamp in the normalized FFmpeg filter timeline, before output muxing.
/// The original stream may have a nonzero start time or edit list.
#[derive(Clone, Debug)]
pub struct TimestampedFrame {
    pub pts: i64,
    pub time_base_num: u32,
    pub time_base_den: u32,
    pub frame: SpatialFrame,
}

impl TimestampedFrame {
    pub fn seconds(&self) -> f64 {
        self.pts as f64 * f64::from(self.time_base_num) / f64::from(self.time_base_den)
    }
}

fn parse_timestamps(stderr: &[u8], frames: Vec<SpatialFrame>) -> io::Result<Vec<TimestampedFrame>> {
    let bad = || io::Error::other("invalid or incomplete spatial timestamp metadata");
    let log = String::from_utf8_lossy(stderr);
    let mut time_base = None;
    let mut timestamps = Vec::new();
    for line in log.lines() {
        if !line.contains("Parsed_showinfo_") {
            continue;
        }
        if let Some((_, rest)) = line.split_once("config in time_base: ") {
            let rational = rest.split(',').next().ok_or_else(bad)?;
            let (n, d) = rational.split_once('/').ok_or_else(bad)?;
            let n = n.trim().parse::<u32>().map_err(|_| bad())?;
            let d = d.trim().parse::<u32>().map_err(|_| bad())?;
            if n == 0 || d == 0 || time_base.is_some_and(|tb| tb != (n, d)) {
                return Err(bad());
            }
            time_base = Some((n, d));
        }
        if let Some((_, rest)) = line.split_once(" n:") {
            let index = rest
                .split_whitespace()
                .next()
                .ok_or_else(bad)?
                .parse::<usize>()
                .map_err(|_| bad())?;
            let (_, rest) = rest.split_once("pts:").ok_or_else(bad)?;
            let pts = rest
                .split_whitespace()
                .next()
                .ok_or_else(bad)?
                .parse::<i64>()
                .map_err(|_| bad())?;
            if index != timestamps.len() || timestamps.last().is_some_and(|&last| last >= pts) {
                return Err(bad());
            }
            timestamps.push(pts);
        }
    }
    let (time_base_num, time_base_den) = time_base.ok_or_else(bad)?;
    if timestamps.len() != frames.len() {
        return Err(io::Error::other(format!(
            "spatial timestamp count {} differs from raster count {}",
            timestamps.len(),
            frames.len()
        )));
    }
    Ok(timestamps
        .into_iter()
        .zip(frames)
        .map(|(pts, frame)| TimestampedFrame {
            pts,
            time_base_num,
            time_base_den,
            frame,
        })
        .collect())
}

/// Select the first available native frame in each occupied quarter-second
/// bucket. Empty buckets are skipped, not duplicated. The first bucket can
/// be partial when the seek is fractional. Capture exact integer filter PTS
/// and time base using showinfo, not its rounded pts_time display.
/// FFmpeg -copyts -start_at_zero normalizes input start time; these are not
/// raw container PTS or proof of exact seek accuracy. The output is NOT a
/// regular 4 Hz sequence and must not be fed into regular-grid discovery.
/// Return an error if the requested count or timing metadata is incomplete.
pub fn decode_timestamped_spatial_batch(
    path: &Path,
    seek_seconds: f64,
    count: usize,
    long_edge: usize,
) -> io::Result<Vec<TimestampedFrame>> {
    decode_native(path, seek_seconds, count, long_edge, Sampling::Sparse)
}

/// Limit dense local refinement to 256 native frames per subprocess.
/// A count that does not fit the remaining media returns an error.
pub const MAX_NATIVE_FRAMES: usize = 256;

/// Decode consecutive native frames after a seek, with no fps filter.
/// Intended for small refinement windows, not whole-video extraction.
pub fn decode_dense_spatial_batch(
    path: &Path,
    seek_seconds: f64,
    count: usize,
    long_edge: usize,
) -> io::Result<Vec<TimestampedFrame>> {
    decode_native(path, seek_seconds, count, long_edge, Sampling::Dense)
}

// Only the shortlist verifier accepts a shorter, fully framed target window.
// Existing fixed-count native APIs still reject every short decode.
pub(super) fn decode_target_window(
    path: &Path,
    seek: f64,
    limit: usize,
    size: usize,
) -> io::Result<Vec<TimestampedFrame>> {
    decode_native(path, seek, limit, size, Sampling::Window)
}

/// Select first native frame per occupied 250 ms bucket, accepting a short
/// final window. Reads at most 64 seconds of target media in one subprocess.
pub(super) fn decode_phase_target(path: &Path, seek: f64) -> io::Result<Vec<TimestampedFrame>> {
    decode_native(path, seek, MAX_NATIVE_FRAMES, 64, Sampling::SparseWindow)
}

enum Sampling {
    Sparse,
    SparseWindow,
    Dense,
    Window,
}

fn decode_native(
    path: &Path,
    seek_seconds: f64,
    count: usize,
    long_edge: usize,
    sampling: Sampling,
) -> io::Result<Vec<TimestampedFrame>> {
    let sparse = matches!(sampling, Sampling::Sparse | Sampling::SparseWindow);
    let window = matches!(sampling, Sampling::Window | Sampling::SparseWindow);
    let limit = if matches!(sampling, Sampling::Sparse) {
        MAX_SPATIAL_BATCH
    } else {
        MAX_NATIVE_FRAMES
    };
    if !seek_seconds.is_finite()
        || seek_seconds < 0.0
        || !(1..=limit).contains(&count)
        || !SPATIAL_FRAME_SIZES.contains(&long_edge)
    {
        return Err(io::Error::other(
            "invalid timestamped spatial batch request",
        ));
    }
    let mut command = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    if window {
        command.arg("-xerror");
    }
    let seek = format!("{seek_seconds:.6}");
    let count_arg = count.to_string();
    let selection = if sparse {
        "select='isnan(prev_selected_t)+gt(floor(t*4),floor(prev_selected_t*4))',"
    } else {
        ""
    };
    // Bound the filter graph itself, not just the encoder. Older FFmpeg
    // versions can run showinfo ahead of the muxer's frame-count limit.
    let filter = format!(
        "{selection}trim=end_frame={count},scale={long_edge}:{long_edge}:force_original_aspect_ratio=decrease:flags=area,format=gray,showinfo"
    );
    if matches!(sampling, Sampling::SparseWindow) {
        command.args(["-t", "64"]);
    }
    command
        .args([
            "-hide_banner",
            "-nostdin",
            "-v",
            "info",
            "-protocol_whitelist",
            "file",
            "-copyts",
            "-start_at_zero",
            "-ss",
            &seek,
            "-i",
        ])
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
            "-fps_mode",
            "passthrough",
            "-c:v",
            "pgm",
            "-f",
            "image2pipe",
            "pipe:1",
        ]);
    let output = media_process::capture(&mut command, count * (long_edge * long_edge + 128))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<_> = stderr.lines().rev().take(6).collect();
        return Err(io::Error::other(format!(
            "timestamped spatial batch decode failed ({}): {}",
            output.status,
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        )));
    }
    let frames = if window {
        super::parse_pgm_window(&output.stdout, count, long_edge)?
    } else {
        parse_pgm_batch(&output.stdout, count, long_edge)?
    };
    parse_timestamps(&output.stderr, frames)
}

/// Local identity refinement only. Exact equality refers to the decoded
/// low-resolution grayscale rasters, not the original compressed media.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeRefinement {
    pub offset_seconds: f64,
    pub supporting_queries: usize,
    pub paired_target_indices: Vec<usize>,
    pub exact_pairs: usize,
    pub max_time_error_seconds: f64,
    pub sequence: SequenceCheck,
}

fn same_raster(a: &SpatialFrame, b: &SpatialFrame) -> bool {
    a.width() == b.width() && a.height() == b.height() && a.pixels() == b.pixels()
}

fn valid_times(frames: &[TimestampedFrame]) -> bool {
    frames.iter().all(|f| {
        f.time_base_num > 0 && f.time_base_den > 0 && f.seconds().is_finite() && f.seconds() >= 0.0
    }) && frames.windows(2).all(|w| w[0].seconds() < w[1].seconds())
}

/// Refine a known approximate normal-rate identity offset within ±125 ms.
/// Exact rasters vote in 1 ms offset bins, at most once per query per bin.
/// Require at least five supporting query samples and a unique winning
/// bin. Pair every query to the nearest target PTS (not the best-looking
/// frame), with at most 50 ms residual and no reuse or reordering. The
/// strict temporal verdict remains separate; even exact static rasters
/// cannot establish changing shared footage. No transformed or global
/// discovery, confidence calibration, or automatic fallback is implied.
pub fn refine_native_identity(
    query: &[TimestampedFrame],
    target: &[TimestampedFrame],
    approximate_offset: f64,
) -> io::Result<Option<NativeRefinement>> {
    if !(5..=32).contains(&query.len())
        || target.is_empty()
        || target.len() > MAX_NATIVE_FRAMES
        || !approximate_offset.is_finite()
        || !valid_times(query)
        || !valid_times(target)
    {
        return Err(io::Error::other("invalid native refinement input"));
    }
    let mut votes: BTreeMap<i64, Vec<f64>> = BTreeMap::new();
    for q in query {
        let mut per_query = BTreeMap::new();
        for t in target {
            let offset = t.seconds() - q.seconds();
            let delta = offset - approximate_offset;
            if delta.abs() <= 0.125 && same_raster(&q.frame, &t.frame) {
                per_query
                    .entry((delta * 1000.0).round() as i64)
                    .or_insert(offset);
            }
        }
        for (bin, offset) in per_query {
            votes.entry(bin).or_default().push(offset);
        }
    }
    let mut ranked: Vec<_> = votes.into_iter().collect();
    ranked.sort_by_key(|(bin, offsets)| (std::cmp::Reverse(offsets.len()), *bin));
    let Some((_, best)) = ranked.first() else {
        return Ok(None);
    };
    if best.len() < 5
        || ranked
            .get(1)
            .is_some_and(|(_, next)| next.len() == best.len())
    {
        return Ok(None);
    }
    let mut offsets = best.clone();
    offsets.sort_by(f64::total_cmp);
    let offset = offsets[offsets.len() / 2];
    let mut indices = Vec::with_capacity(query.len());
    let mut pairs = Vec::with_capacity(query.len());
    let mut exact_pairs = 0;
    let mut max_error: f64 = 0.0;
    for q in query {
        let expected = q.seconds() + offset;
        let (index, t) = target
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (a.seconds() - expected)
                    .abs()
                    .total_cmp(&(b.seconds() - expected).abs())
            })
            .expect("validated nonempty target");
        let error = (t.seconds() - expected).abs();
        if error > 0.05 || indices.last().is_some_and(|&last| last >= index) {
            return Ok(None);
        }
        max_error = max_error.max(error);
        exact_pairs += usize::from(same_raster(&q.frame, &t.frame));
        indices.push(index);
        pairs.push(AlignedPair {
            left_seconds: q.seconds(),
            right_seconds: t.seconds(),
            left: &q.frame,
            right: &t.frame,
        });
    }
    let model = Similarity {
        a: 1.0,
        b: 0.0,
        tx: 0.0,
        ty: 0.0,
    };
    let sequence = verify_aligned_sequence(&pairs, model)?;
    Ok(Some(NativeRefinement {
        offset_seconds: offset,
        supporting_queries: best.len(),
        paired_target_indices: indices,
        exact_pairs,
        max_time_error_seconds: max_error,
        sequence,
    }))
}

/// Refine a known approximate offset under a caller-supplied fixed spatial
/// similarity. Unlike exact-raster voting, this allows encoding changes.
#[derive(Clone, Debug, PartialEq)]
pub struct SimilarityRefinement {
    pub offset_seconds: f64,
    pub paired_target_indices: Vec<usize>,
    pub max_time_error_seconds: f64,
    pub mean_pixel_correlation: f64,
    pub sequence: SequenceCheck,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SimilarityRefinementReport {
    pub distinct_alignments: usize,
    /// Largest number of consecutive passing frame checks from the start.
    pub max_passing_prefix: usize,
    pub pixel_passing_alignments: usize,
    pub invalid_timing_alignments: usize,
    pub strict_passing_alignments: usize,
    pub best: Option<SimilarityRefinement>,
    /// Diagnostic only: a pixel-passing but motion-rejected alignment.
    pub best_rejected: Option<SimilarityRefinement>,
}

/// Bounded local 1 ms offset sweep within ±125 ms. Pair by nearest native
/// timestamp at each offset, not independently by appearance. Reuse pixel
/// checks across distinct assignments; every frame must pass the existing
/// spatial gates and the full sequence must pass strict motion verification.
/// Rank accepted assignments by mean pixel correlation, then timing error.
/// This is a research refinement of a supplied geometry and approximate
/// offset, not a global search, unique-offset guarantee or calibrated score.
pub fn refine_native_similarity(
    query: &[TimestampedFrame],
    target: &[TimestampedFrame],
    approximate_offset: f64,
    model: Similarity,
) -> io::Result<SimilarityRefinementReport> {
    if !(5..=32).contains(&query.len())
        || target.is_empty()
        || target.len() > MAX_NATIVE_FRAMES
        || !approximate_offset.is_finite()
        || !valid_times(query)
        || !valid_times(target)
        || !(0.25..=4.0).contains(&model.scale())
        || !model.tx.is_finite()
        || !model.ty.is_finite()
    {
        return Err(io::Error::other(
            "invalid native similarity refinement input",
        ));
    }

    let times: Vec<_> = target.iter().map(TimestampedFrame::seconds).collect();
    let mut assignments: BTreeMap<Vec<usize>, (f64, f64)> = BTreeMap::new();
    for step in -125..=125 {
        let offset = approximate_offset + f64::from(step) / 1000.0;
        let mut indices = Vec::with_capacity(query.len());
        let mut max_error: f64 = 0.0;
        for q in query {
            let expected = q.seconds() + offset;
            let next = times.partition_point(|&time| time < expected);
            let index = if next == 0 {
                0
            } else if next == times.len() || expected - times[next - 1] <= times[next] - expected {
                next - 1
            } else {
                next
            };
            let error = (times[index] - expected).abs();
            if error > 0.05 || indices.last().is_some_and(|&last| last >= index) {
                break;
            }
            max_error = max_error.max(error);
            indices.push(index);
        }
        if indices.len() != query.len() {
            continue;
        }
        let entry = assignments.entry(indices).or_insert((offset, max_error));
        if max_error < entry.1 {
            *entry = (offset, max_error);
        }
    }

    let mut report = SimilarityRefinementReport {
        distinct_alignments: assignments.len(),
        ..Default::default()
    };
    let mut pixel_cache = BTreeMap::new();
    for (indices, (offset, max_error)) in assignments {
        let mut sum = 0.0;
        let mut passing_prefix = 0;
        for (i, &j) in indices.iter().enumerate() {
            let pixel = match pixel_cache.entry((i, j)) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(verify_similarity(&query[i].frame, &target[j].frame, model)?)
                }
            };
            if !pixel.accepted {
                break;
            }
            passing_prefix += 1;
            sum += pixel.correlation.unwrap_or(0.0);
        }
        report.max_passing_prefix = report.max_passing_prefix.max(passing_prefix);
        if passing_prefix != query.len() {
            continue;
        }
        report.pixel_passing_alignments += 1;
        let pairs: Vec<_> = query
            .iter()
            .zip(&indices)
            .map(|(q, &j)| AlignedPair {
                left_seconds: q.seconds(),
                right_seconds: target[j].seconds(),
                left: &q.frame,
                right: &target[j].frame,
            })
            .collect();
        // Sparse input can violate the strict sequence gap/span contract.
        // Such an alignment is not valid evidence; do not abort other starts.
        if pairs.windows(2).any(|w| {
            w[1].left_seconds - w[0].left_seconds > 1.0
                || w[1].right_seconds - w[0].right_seconds > 1.0
        }) || pairs.last().unwrap().left_seconds - pairs[0].left_seconds < 1.0
            || pairs.last().unwrap().right_seconds - pairs[0].right_seconds < 1.0
        {
            report.invalid_timing_alignments += 1;
            continue;
        }
        let sequence = verify_aligned_sequence(&pairs, model)?;
        let candidate = SimilarityRefinement {
            offset_seconds: offset,
            paired_target_indices: indices,
            max_time_error_seconds: max_error,
            mean_pixel_correlation: sum / query.len() as f64,
            sequence,
        };
        if !candidate.sequence.accepted {
            let better = report.best_rejected.as_ref().is_none_or(|best| {
                let quality = |c: &SimilarityRefinement| {
                    (
                        c.sequence.agreeing_transitions,
                        std::cmp::Reverse(c.sequence.contradictory_transitions),
                    )
                };
                quality(&candidate) > quality(best)
                    || (quality(&candidate) == quality(best)
                        && candidate.mean_pixel_correlation > best.mean_pixel_correlation)
            });
            if better {
                report.best_rejected = Some(candidate);
            }
            continue;
        }
        report.strict_passing_alignments += 1;
        let better = report.best.as_ref().is_none_or(|best| {
            candidate.mean_pixel_correlation > best.mean_pixel_correlation
                || (candidate.mean_pixel_correlation == best.mean_pixel_correlation
                    && candidate.max_time_error_seconds < best.max_time_error_seconds)
        });
        if better {
            report.best = Some(candidate);
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_pts_and_time_base_not_rounded_display() {
        let log = b"[Parsed_showinfo_3 @ x] config in time_base: 1/90000, frame_rate: 30/1\n[Parsed_showinfo_3 @ x] n: 0 pts: 900000001 pts_time:10000\n[Parsed_showinfo_3 @ x] n: 1 pts: 900022501 pts_time:10000.3\n";
        let frame = SpatialFrame::new(1, 1, vec![1]).unwrap();
        let frames = vec![frame; 2];
        let result = parse_timestamps(log, frames.clone()).unwrap();
        assert_eq!(result[0].pts, 900000001);
        assert_eq!(result[1].pts, 900022501);
        assert!((result[1].seconds() - result[0].seconds() - 0.25).abs() < 1e-8);
        assert!(parse_timestamps(log, frames[..1].to_vec()).is_err());
        assert!(parse_timestamps(b"no metadata", frames).is_err());
    }
}
