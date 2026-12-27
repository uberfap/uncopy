//! Window-local rate/offset voting and monotonic affine time verification.
use super::*;

const WINDOW: f64 = 6.0;
const STRIDE: f64 = 3.0;
const MAX_ANCHORS: usize = 8192;
const MAX_SEEDS: usize = 12;
const MIN_RATE: f64 = 0.5;
const MAX_RATE: f64 = 2.0;
type Group = (usize, VisualTransform, i64);
type Anchor = (usize, usize);

#[derive(Default)]
struct Anchors {
    pairs: Vec<Anchor>,
    overflow: bool,
}

impl Anchors {
    fn push(&mut self, pair: Anchor) {
        if self.pairs.len() < MAX_ANCHORS {
            self.pairs.push(pair);
        } else {
            self.overflow = true;
        }
    }
}

pub(super) fn search(
    clips: &[Clip],
    hz: u32,
    decoded_hz: u32,
    report: &mut ExcerptReport,
    stage: &Stage<'_>,
) {
    let views: Vec<_> = clips
        .iter()
        .map(|clip| ClipView::new(clip, hz, decoded_hz))
        .collect();
    let mut index: HashMap<u16, Vec<Posting>> = HashMap::new();
    for (current, clip) in views.iter().enumerate() {
        stage.start(clip.path);
        search_query(clip, &views, &index, hz, report);
        for (pos, sample) in clip.samples.iter().enumerate() {
            if informative(&sample.frame) {
                for key in keys(&sample.frame) {
                    let bucket = index.entry(key).or_default();
                    if bucket.len() <= MAX_POSTINGS {
                        bucket.push((current, pos));
                    }
                }
            }
        }
        stage.complete(clip.path);
    }
}

// Crop queries reuse the same temporal verifier against a separate target
// index. Never insert queries here: doing so would change prefix retrieval.
pub(super) fn search_query(
    clip: &ClipView<'_>,
    views: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    hz: u32,
    report: &mut ExcerptReport,
) {
    search_with_transforms(clip, views, index, hz, report, &VisualTransform::ALL, None);
}

pub(super) fn search_identity_query(
    clip: &ClipView<'_>,
    views: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    hz: u32,
    report: &mut ExcerptReport,
) {
    search_with_transforms(
        clip,
        views,
        index,
        hz,
        report,
        &[VisualTransform::Identity],
        None,
    );
}

pub(super) fn search_mixed_query(
    clip: &ClipView<'_>,
    views: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    query_fast: bool,
    report: &mut ExcerptReport,
) {
    search_mixed_transform(
        clip,
        views,
        index,
        query_fast,
        VisualTransform::Identity,
        report,
    );
}

pub(super) fn search_mixed_transform(
    clip: &ClipView<'_>,
    views: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    query_fast: bool,
    transform: VisualTransform,
    report: &mut ExcerptReport,
) {
    search_with_transforms(
        clip,
        views,
        index,
        STANDARD_HZ,
        report,
        &[transform],
        Some(query_fast),
    );
}

// The mixed arm always walks the 4 Hz fast side. Do not let a fitted
// reverse-direction model silently put the 8 Hz view on that side.
fn mixed_rate_allowed(rate: f64, query_fast: Option<bool>) -> bool {
    match query_fast {
        None => true,
        Some(true) => (1.3..=1.8).contains(&rate),
        Some(false) => (1.3..=1.8).contains(&rate.recip()),
    }
}

fn search_with_transforms(
    clip: &ClipView<'_>,
    views: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    hz: u32,
    report: &mut ExcerptReport,
    transforms: &[VisualTransform],
    query_fast: Option<bool>,
) {
    let mut groups: BTreeMap<Group, Anchors> = BTreeMap::new();
    for (i, sample) in clip.samples.iter().enumerate() {
        if !informative(&sample.frame) {
            continue;
        }
        let window = (sample.time / STRIDE).floor() as i64;
        for &transform in transforms {
            let frame = transform.apply(&sample.frame);
            let mut postings = BTreeSet::new();
            for key in keys(&frame) {
                if let Some(bucket) = index.get(&key) {
                    if bucket.len() > MAX_POSTINGS {
                        report.suppressed_lookups += 1;
                    } else {
                        postings.extend(bucket.iter().copied());
                    }
                }
            }
            for (other, j) in postings {
                if clip.path == views[other].path
                    || distance(&frame, &views[other].samples[j].frame) > MAX_DISTANCE
                {
                    continue;
                }
                // Overlapping windows avoid a short excerpt straddling a
                // boundary without enough votes on either side.
                for w in [window - 1, window] {
                    groups
                        .entry((other, transform, w))
                        .or_default()
                        .push((i, j));
                }
            }
        }
    }
    let mut models: BTreeMap<(usize, VisualTransform), Vec<TemporalAlignment>> = BTreeMap::new();
    let step = 1.0 / f64::from(hz);
    for ((other, transform, window), anchors) in groups {
        if anchors.overflow {
            report.suppressed_rate_groups += 1;
            continue;
        }
        let start = window as f64 * STRIDE;
        let right = &views[other];
        let (seeds, truncated) = seeds(clip, right, &anchors.pairs, start, step);
        report.suppressed_rate_groups += usize::from(truncated);
        for seed in seeds {
            if !mixed_rate_allowed(seed.rate, query_fast) {
                continue;
            }
            let (left, right, transform, seed, local) = if seed.rate >= 1.0 {
                (clip, right, transform, seed, (start, start + WINDOW))
            } else {
                (
                    right,
                    clip,
                    transform.inverse(),
                    seed.inverse(),
                    (seed.right_time(start), seed.right_time(start + WINDOW)),
                )
            };
            for run in align(left, right, transform, seed, hz, local) {
                if run.len() < 6 {
                    continue;
                }
                let Some(fitted) = fit(left, right, &run) else {
                    continue;
                };
                let model = if left.path == clip.path {
                    fitted
                } else {
                    fitted.inverse()
                };
                if !mixed_rate_allowed(model.rate, query_fast) {
                    continue;
                }
                let bucket = models
                    .entry((
                        other,
                        if left.path == clip.path {
                            transform
                        } else {
                            transform.inverse()
                        },
                    ))
                    .or_default();
                // Merge near-identical models only if they agree across
                // the entire query timeline, not merely at time zero.
                if !bucket
                    .iter()
                    .any(|m| close_model(*m, model, 0.0, clip.duration, step))
                {
                    bucket.push(model);
                }
            }
        }
    }
    for ((other, transform), models) in models {
        let right = &views[other];
        for model in models {
            let (left, right, transform, model) = if model.rate >= 1.0 {
                (clip, right, transform, model)
            } else {
                (right, clip, transform.inverse(), model.inverse())
            };
            report.matches.extend(verify_rate(
                left,
                right,
                transform,
                model,
                hz,
                query_fast.is_some(),
            ));
        }
    }
}

fn close_model(
    a: TemporalAlignment,
    b: TemporalAlignment,
    start: f64,
    end: f64,
    step: f64,
) -> bool {
    (a.rate - b.rate).abs() <= 0.04
        && [start, end].into_iter().all(|t| {
            (a.right_time(t) - b.right_time(t)).abs() <= step * a.rate.max(b.rate).max(1.0)
        })
}

fn seeds(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    anchors: &[Anchor],
    origin: f64,
    step: f64,
) -> (Vec<TemporalAlignment>, bool) {
    if anchors.len() < 6 {
        return (Vec::new(), false);
    }
    let mut candidates = Vec::new();
    // A 0.05 coarse rate grid is fine enough for a six-second window.
    // The offset is measured at the window origin to avoid cumulative
    // quantization drift on excerpts near the end of long videos.
    for rate_index in 10..=40 {
        if rate_index == 20 {
            continue;
        }
        let rate = f64::from(rate_index) / 20.0;
        let width = step * rate.max(1.0);
        let mut bins: BTreeMap<i64, (usize, usize)> = BTreeMap::new();
        for &(i, j) in anchors {
            let offset = right.samples[j].time - rate * (left.samples[i].time - origin);
            let bin = (offset / width).round() as i64;
            // Each distinct query sample contributes only once per bin.
            // Vote in neighboring bins to tolerate PTS quantization.
            for bin in [bin - 1, bin, bin + 1] {
                let entry = bins.entry(bin).or_insert((0, usize::MAX));
                if entry.1 != i {
                    entry.0 += 1;
                    entry.1 = i;
                }
            }
        }
        for (bin, (count, _)) in bins {
            if count >= 6 {
                candidates.push((
                    count,
                    TemporalAlignment {
                        rate,
                        offset_seconds: bin as f64 * width - rate * origin,
                    },
                ));
            }
        }
    }
    candidates.sort_by(|(a, x), (b, y)| {
        b.cmp(a)
            .then_with(|| (x.rate - 1.0).abs().total_cmp(&(y.rate - 1.0).abs()))
            .then_with(|| x.offset_seconds.total_cmp(&y.offset_seconds))
    });
    let mut retained = Vec::new();
    for (_, model) in candidates {
        if retained
            .iter()
            .any(|m| close_model(*m, model, origin, origin + WINDOW, step))
        {
            continue;
        }
        if retained.len() >= MAX_SEEDS {
            return (retained, true);
        }
        retained.push(model);
    }
    (retained, false)
}

// Verification always walks the faster timeline (rate >= 1), so a slowed
// copy can legitimately skip target samples but cannot reuse a target PTS.
fn align(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    transform: VisualTransform,
    model: TemporalAlignment,
    hz: u32,
    bounds: (f64, f64),
) -> Vec<Vec<Anchor>> {
    let step = 1.0 / f64::from(hz);
    let tolerance = step * model.rate.max(1.0);
    let start = left.samples.partition_point(|s| s.time < bounds.0);
    let mut runs = Vec::new();
    let mut run: Vec<Anchor> = Vec::new();
    for (i, sample) in left.samples.iter().enumerate().skip(start) {
        if sample.time > bounds.1 {
            break;
        }
        if !informative(&sample.frame) {
            continue;
        }
        let target = model.right_time(sample.time);
        let frame = transform.apply(&sample.frame);
        let start = right
            .samples
            .partition_point(|s| s.time < target - tolerance);
        let best = right.samples[start..]
            .iter()
            .enumerate()
            .take_while(|(_, s)| s.time <= target + tolerance)
            .filter(|(j, s)| {
                informative(&s.frame) && run.last().is_none_or(|&(_, prev)| start + j > prev)
            })
            .filter_map(|(j, s)| {
                let error = distance(&frame, &s.frame);
                (error <= MAX_DISTANCE).then_some((start + j, error))
            })
            .min_by(|&(j, d), &(k, e)| {
                (right.samples[j].time - target)
                    .abs()
                    .total_cmp(&(right.samples[k].time - target).abs())
                    .then_with(|| (d, j).cmp(&(e, k)))
            });
        if let Some((j, _)) = best {
            if let Some(&(pi, pj)) = run.last()
                && (sample.time - left.samples[pi].time > 2.1 * step
                    || right.samples[j].time - right.samples[pj].time > 2.1 * step * model.rate)
            {
                runs.push(std::mem::take(&mut run));
            }
            run.push((i, j));
        }
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

fn fit(left: &ClipView<'_>, right: &ClipView<'_>, run: &[Anchor]) -> Option<TemporalAlignment> {
    let count = run.len() as f64;
    let (sum_x, sum_y) = run.iter().fold((0.0, 0.0), |(x, y), &(i, j)| {
        (x + left.samples[i].time, y + right.samples[j].time)
    });
    let (mean_x, mean_y) = (sum_x / count, sum_y / count);
    let (xx, xy) = run.iter().fold((0.0, 0.0), |(xx, xy), &(i, j)| {
        let x = left.samples[i].time - mean_x;
        let y = right.samples[j].time - mean_y;
        (xx + x * x, xy + x * y)
    });
    if xx <= f64::EPSILON {
        return None;
    }
    let rate = xy / xx;
    if !(MIN_RATE..=MAX_RATE + 0.05).contains(&rate) {
        return None;
    }
    let rate = rate.min(MAX_RATE);
    Some(TemporalAlignment {
        rate,
        offset_seconds: mean_y - rate * mean_x,
    })
}

fn verify_rate(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    transform: VisualTransform,
    model: TemporalAlignment,
    hz: u32,
    refit_checked_run: bool,
) -> Vec<IntervalMatch> {
    let step = 1.0 / f64::from(hz);
    let bounds = (0.0, left.duration);
    let mut matches = Vec::new();
    for run in align(left, right, transform, model, hz, bounds) {
        if run.len() < 8 {
            continue;
        }
        let Some(fitted) = fit(left, right, &run) else {
            continue;
        };
        // Reverify with the fitted model; fitting alone is not evidence.
        for refined in align(left, right, transform, fitted, hz, bounds) {
            if refined.len() < 8 {
                continue;
            }
            let fitted = if refit_checked_run {
                // Report the fit of the timestamp pairs actually retained.
                let Some(final_fit) = fit(left, right, &refined) else {
                    continue;
                };
                if !mixed_rate_allowed(final_fit.rate, Some(true)) {
                    continue;
                }
                final_fit
            } else {
                fitted
            };
            let (a, b) = refined[0];
            let (c, d) = refined[refined.len() - 1];
            let span = left.samples[c].time - left.samples[a].time;
            let right_span = right.samples[d].time - right.samples[b].time;
            if (fitted.rate - 1.0).abs() < 0.08
                || (fitted.rate - 1.0).abs() * span < 3.0 * step
                || refined.len() as f64 * step
                    < 0.75 * (span + step).max(right_span / fitted.rate + step)
            {
                continue;
            }
            // Demand multiple distinct visual changes, not a single still
            // image or a single transition that admits many possible rates.
            let mut last = a;
            let mut changes = 0;
            for &(i, _) in &refined {
                if distance(&left.samples[last].frame, &left.samples[i].frame) >= 12 * BYTES as u32
                {
                    changes += 1;
                    last = i;
                }
            }
            if changes < 2 {
                continue;
            }
            matches.push(build_match(
                left, right, transform, &refined, hz, None, fitted,
            ));
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_time_map_preserves_timestamp_correspondences() {
        let model = TemporalAlignment {
            rate: 1.5,
            offset_seconds: 7.25,
        };
        for time in [0.0, 1.25, 100.0] {
            assert!((model.inverse().right_time(model.right_time(time)) - time).abs() < 1e-10);
        }
    }
}
