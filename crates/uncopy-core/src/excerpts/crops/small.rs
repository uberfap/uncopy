//! Additional fixed-geometry proposal for short queries. Keep this
//! separate from the coarse hypotheses and the rate-search candidate budget.
use super::*;

const MAX_QUERY_SECONDS: f64 = 8.0;
const MAX_CHANNEL_DEVIATION: i64 = 8;

pub(super) fn short(view: &ClipView<'_>, hz: u32) -> bool {
    view.duration <= MAX_QUERY_SECONDS
        && (2 * hz as usize..=8 * hz as usize).contains(&view.samples.len())
}

pub(super) fn search(
    source: &CropSource,
    hz: u32,
    views: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    report: &mut ExcerptReport,
) -> io::Result<Vec<IntervalMatch>> {
    if source.duration <= MAX_QUERY_SECONDS {
        return Ok(Vec::new());
    }
    let Some(full) = views.iter().find(|view| view.path == source.path) else {
        return Ok(Vec::new());
    };
    let indices = selected_indices(&source.times, hz);
    let mut reader = BufReader::new(File::open(&source.raw)?);
    let region = region_from_edges([3; 4]).unwrap();
    let clip = region_clip(source, &mut reader, &indices, region)?;
    let left = ClipView::new(&clip, hz, hz);
    let step = 1.0 / f64::from(hz);
    let mut votes = BTreeMap::new();
    for sample in &left.samples {
        for (vote, error) in vote_distances(
            sample,
            &source.path,
            views,
            index,
            step,
            &mut report.suppressed_lookups,
        ) {
            if short(&views[vote.0], hz) && error <= MAX_DISTANCE / 2 {
                *votes.entry(vote).or_insert(0_u32) += 1;
            }
        }
    }
    let mut matches = Vec::new();
    for ((other, transform, bin), support) in votes {
        // The standard pass already tests every quarter second. Only
        // consider the intervening eighths at double cadence.
        if (hz == DENSE_HZ && bin % 2 == 0) || support < 6 * (hz / STANDARD_HZ) {
            continue;
        }
        let right = &views[other];
        for m in verify(&left, right, transform, bin as f64 * step, hz) {
            if corroborated(&m, &left, full, right) {
                matches.push(m);
            }
        }
    }
    Ok(matches)
}

fn corroborated(
    m: &IntervalMatch,
    left: &ClipView<'_>,
    full: &ClipView<'_>,
    right: &ClipView<'_>,
) -> bool {
    corroborated_with_budget(m, left, full, right, 0)
}

pub(super) fn corroborated_midpoint(
    m: &IntervalMatch,
    left: &ClipView<'_>,
    full: &ClipView<'_>,
    right: &ClipView<'_>,
) -> bool {
    // At most a small fraction of edge channels may exceed the strict
    // residual-variance bound caused by one-cell crop quantization.
    corroborated_with_budget(m, left, full, right, BYTES / 80)
}

fn corroborated_with_budget(
    m: &IntervalMatch,
    left: &ClipView<'_>,
    full: &ClipView<'_>,
    right: &ClipView<'_>,
    exceptions: usize,
) -> bool {
    let n = m.aligned_positions.len();
    if m.right_interval.coverage < 0.9
        || n * 10 < right.samples.len() * 9
        || m.mean_rgb_error > 8.0
        || m.motion.half_second.mean_change < 4.0
        || m.motion.half_second.relative_error.is_none_or(|e| e > 0.25)
    {
        return false;
    }

    corroborate_residuals(m, left, full, right, exceptions, false)
}

/// Stronger residual-only gate for sparse geometry proposals. A shared
/// interval may be only part of either input; neither whole-file coverage
/// nor a static image agreement is sufficient.
pub(super) fn corroborated_adaptive(
    m: &IntervalMatch,
    left: &ClipView<'_>,
    full: &ClipView<'_>,
    right: &ClipView<'_>,
) -> bool {
    let n = m.aligned_positions.len();
    let span = (m.left_interval.end_seconds - m.left_interval.start_seconds)
        .max(m.right_interval.end_seconds - m.right_interval.start_seconds);
    if n < (2 * m.sampling_hz) as usize
        || n as f64 / f64::from(m.sampling_hz) < 0.9 * span
        || m.mean_rgb_error > 4.0
        || m.motion.half_second.mean_change < 4.0
        || m.motion.half_second.relative_error.is_none_or(|e| e > 0.25)
    {
        return false;
    }
    corroborate_residuals(m, left, full, right, BYTES / 80, true)
}

fn corroborate_residuals(
    m: &IntervalMatch,
    left: &ClipView<'_>,
    full: &ClipView<'_>,
    right: &ClipView<'_>,
    exceptions: usize,
    unique_pts: bool,
) -> bool {
    // A small global mean can hide a moving disagreement in just one
    // part of a nearly periodic image. Test the temporal variance of the
    // signed residual independently for each thumbnail cell and channel.
    let mut residuals = Residuals::default();
    let mut full_error = 0_u64;
    for &(a, b) in &m.aligned_positions {
        let find = |view: &ClipView<'_>, time| {
            let i = view
                .samples
                .binary_search_by(|s| s.time.total_cmp(&time))
                .ok()?;
            if unique_pts
                && ((i > 0 && view.samples[i - 1].time == time)
                    || (i + 1 < view.samples.len() && view.samples[i + 1].time == time))
            {
                None
            } else {
                Some(i)
            }
        };
        let (Some(i), Some(j), Some(k)) = (find(left, a), find(right, b), find(full, a)) else {
            return false;
        };
        let target = &right.samples[j].frame;
        full_error += u64::from(distance(&m.transform.apply(&full.samples[k].frame), target));
        residuals.add(&m.transform.apply(&left.samples[i].frame), target);
    }
    // Require a material improvement over the same full-frame alignment.
    full_error > 2 * residuals.absolute && residuals.consistent(exceptions)
}

struct Residuals {
    sum: [i64; BYTES],
    squares: [i64; BYTES],
    count: i64,
    absolute: u64,
}

impl Default for Residuals {
    fn default() -> Self {
        Self {
            sum: [0; BYTES],
            squares: [0; BYTES],
            count: 0,
            absolute: 0,
        }
    }
}

impl Residuals {
    fn add(&mut self, left: &Frame, right: &Frame) {
        for i in 0..BYTES {
            let error = i64::from(left[i]) - i64::from(right[i]);
            self.sum[i] += error;
            self.squares[i] += error * error;
            self.absolute += error.unsigned_abs();
        }
        self.count += 1;
    }

    fn consistent(&self, exceptions: usize) -> bool {
        let n = self.count;
        let threshold = (n * MAX_CHANNEL_DEVIATION).pow(2);
        n > 0
            && (0..BYTES)
                .filter(|&i| n * self.squares[i] - self.sum[i] * self.sum[i] > threshold)
                .take(exceptions + 1)
                .count()
                <= exceptions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_mean_does_not_hide_a_changing_local_disagreement() {
        let mut errors = Residuals::default();
        assert!(!errors.consistent(0));
        let target = [128; BYTES];
        let mut frame = target;
        frame[0] = 96;
        for _ in 0..20 {
            errors.add(&frame, &target);
        }
        assert!(errors.consistent(0));
        frame[BYTES - 1] = 150;
        for _ in 0..20 {
            errors.add(&frame, &target);
        }
        assert!(!errors.consistent(0));
    }
}
