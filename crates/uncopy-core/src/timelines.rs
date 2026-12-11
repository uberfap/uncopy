//! Pairwise edit maps built only from verified visual interval evidence.
//! No transitive grouping or inference of deletion safety is performed.
use crate::{
    CacheValidation, ExcerptOptions, ExcerptReport, ExcerptSampling, IntervalMatch, SpatialMatch,
    VisualInterval, scan_excerpts_cached_with_validation, scan_excerpts_with_options,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Status of a non-overlapping timeline span. "Unmatched" means no
/// candidate interval was found, not that the material is proven unique.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimelineStatus {
    Unmatched,
    Matched,
    Ambiguous,
}

/// A half-open range on one file's timeline. Boundaries are approximate
/// because the underlying evidence is sampled rather than frame-exact.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineSpan {
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub status: TimelineStatus,
    /// Indices into the original ExcerptReport.matches vector, zero-based.
    /// Multiple possible correspondences are retained, never silently chosen.
    pub match_indices: Vec<usize>,
    /// At least one candidate covers the full displayed frame on both sides
    /// without overlay exclusions. This is not a pixel-exact match guarantee.
    pub full_frame_evidence: bool,
}

impl TimelineSpan {
    pub fn duration_seconds(&self) -> f64 {
        self.end_seconds - self.start_seconds
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TimelineSide {
    pub path: PathBuf,
    pub duration_seconds: f64,
    /// Ordered, disjoint spans partitioning the complete container duration.
    pub spans: Vec<TimelineSpan>,
}

impl TimelineSide {
    /// Union of all detected interval extents, including ambiguous evidence.
    pub fn matched_seconds(&self) -> f64 {
        self.spans
            .iter()
            .filter(|s| s.status != TimelineStatus::Unmatched)
            .map(TimelineSpan::duration_seconds)
            .sum()
    }

    pub fn unmatched_seconds(&self) -> f64 {
        self.spans
            .iter()
            .filter(|s| s.status == TimelineStatus::Unmatched)
            .map(TimelineSpan::duration_seconds)
            .sum()
    }

    pub fn ambiguous_seconds(&self) -> f64 {
        self.spans
            .iter()
            .filter(|s| s.status == TimelineStatus::Ambiguous)
            .map(TimelineSpan::duration_seconds)
            .sum()
    }

    pub fn matched_fraction(&self) -> f64 {
        self.matched_seconds() / self.duration_seconds
    }

    /// Detected extent with exactly one non-ambiguous candidate and no
    /// spatial normalization, cropping or overlay exclusions.
    pub fn unambiguous_full_frame_seconds(&self) -> f64 {
        self.spans
            .iter()
            .filter(|s| s.status == TimelineStatus::Matched && s.full_frame_evidence)
            .map(TimelineSpan::duration_seconds)
            .sum()
    }
}

/// Observed order of directly matched material, not an edit-history claim.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimelineOrder {
    NoMatchDetected,
    SingleInterval,
    InOrder,
    Reordered,
    /// Repeated or overlapping alternatives prevent a unique interpretation.
    Undetermined,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TimelinePair {
    pub left: TimelineSide,
    pub right: TimelineSide,
    pub order: TimelineOrder,
    pub has_ambiguity: bool,
    /// Indices into the original ExcerptReport.matches, ordered by left time.
    pub match_indices: Vec<usize>,
}

#[derive(Debug)]
pub struct TimelineReport {
    pub evidence: ExcerptReport,
    pub pairs: Vec<TimelinePair>,
}

/// Detect edited timelines with dense sampling, even if both files are long.
/// This reuses the ordinary interval discovery engine and decodes once.
pub fn scan_timelines(roots: impl IntoIterator<Item = impl AsRef<Path>>) -> TimelineReport {
    scan_timelines_with_options(roots, ExcerptOptions::default())
}

/// Adaptive sampling targets 8 Hz for edited timelines. Explicit Standard
/// and Dense policies are respected. Expensive spatial/rate passes remain opt-in.
pub fn scan_timelines_with_options(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    mut options: ExcerptOptions,
) -> TimelineReport {
    if options.sampling == ExcerptSampling::Adaptive {
        options.sampling = ExcerptSampling::Dense;
    }
    let evidence = scan_excerpts_with_options(roots, options);
    let pairs = build_timelines(&evidence);
    TimelineReport { evidence, pairs }
}

/// Reconstruct timelines while reusing persistent decoded fingerprints.
pub fn scan_timelines_cached(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
    cache_dir: impl AsRef<Path>,
) -> TimelineReport {
    scan_timelines_cached_with_validation(roots, options, cache_dir, CacheValidation::Strict)
}

/// Reconstruct timelines with an explicit persistent-cache validation policy.
pub fn scan_timelines_cached_with_validation(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    mut options: ExcerptOptions,
    cache_dir: impl AsRef<Path>,
    validation: CacheValidation,
) -> TimelineReport {
    if options.sampling == ExcerptSampling::Adaptive {
        options.sampling = ExcerptSampling::Dense;
    }
    let evidence = scan_excerpts_cached_with_validation(roots, options, cache_dir, validation);
    let pairs = build_timelines(&evidence);
    TimelineReport { evidence, pairs }
}

/// Reconstruct pairwise maps without probing or decoding again. Only
/// directly evidenced pairs are included, except that two successfully
/// decoded inputs always yield a map even if no match was detected.
/// This avoids manufacturing O(n²) unrelated pairs in library scans.
pub fn build_timelines(report: &ExcerptReport) -> Vec<TimelinePair> {
    let mut groups = BTreeMap::<(&Path, &Path), Vec<usize>>::new();
    for (i, m) in report.matches.iter().enumerate() {
        if m.left != m.right {
            groups.entry((&m.left, &m.right)).or_default().push(i);
        }
    }
    if report.video_durations.len() == 2 && groups.is_empty() {
        let mut paths = report.video_durations.keys().rev();
        let left = paths.next().unwrap();
        let right = paths.next().unwrap();
        groups.insert((left, right), Vec::new());
    }
    groups
        .into_iter()
        .filter_map(|((left, right), mut indices)| {
            let &left_duration = report.video_durations.get(left)?;
            let &right_duration = report.video_durations.get(right)?;
            if !valid_duration(left_duration) || !valid_duration(right_duration) {
                return None;
            }
            indices.retain(|&i| {
                let m = &report.matches[i];
                clipped(m.left_interval, left_duration).is_some()
                    && clipped(m.right_interval, right_duration).is_some()
            });
            indices.sort_by(|&a, &b| {
                report.matches[a]
                    .left_interval
                    .start_seconds
                    .total_cmp(&report.matches[b].left_interval.start_seconds)
                    .then_with(|| a.cmp(&b))
            });
            let left = build_side(
                left,
                left_duration,
                indices.iter().map(|&i| (i, true)),
                &report.matches,
            );
            let right = build_side(
                right,
                right_duration,
                indices.iter().map(|&i| (i, false)),
                &report.matches,
            );
            let has_ambiguity = left.ambiguous_seconds() > 0.0 || right.ambiguous_seconds() > 0.0;
            let order = classify_order(&indices, &report.matches, has_ambiguity);
            Some(TimelinePair {
                left,
                right,
                order,
                has_ambiguity,
                match_indices: indices,
            })
        })
        .collect()
}

/// Build a union map across all directly matched peers for every decoded
/// file, including isolated inputs. Candidate indices still refer to the
/// original pairwise evidence. Multiple peers are alternatives, not proof
/// of provenance or a transitive duplicate group.
pub fn build_library_timelines(report: &ExcerptReport) -> Vec<TimelineSide> {
    let mut groups: BTreeMap<&Path, Vec<(usize, bool)>> = report
        .video_durations
        .iter()
        .filter(|&(_, &duration)| valid_duration(duration))
        .map(|(path, _)| (path.as_path(), Vec::new()))
        .collect();
    for (i, m) in report.matches.iter().enumerate() {
        if m.left == m.right {
            continue;
        }
        let Some(&left_duration) = report.video_durations.get(&m.left) else {
            continue;
        };
        let Some(&right_duration) = report.video_durations.get(&m.right) else {
            continue;
        };
        if !valid_duration(left_duration)
            || !valid_duration(right_duration)
            || clipped(m.left_interval, left_duration).is_none()
            || clipped(m.right_interval, right_duration).is_none()
        {
            continue;
        }
        if let Some(indices) = groups.get_mut(m.left.as_path()) {
            indices.push((i, true));
        }
        if let Some(indices) = groups.get_mut(m.right.as_path()) {
            indices.push((i, false));
        }
    }
    groups
        .into_iter()
        .map(|(path, indices)| {
            build_side(
                path,
                report.video_durations[path],
                indices.into_iter(),
                &report.matches,
            )
        })
        .collect()
}

fn valid_duration(duration: f64) -> bool {
    duration.is_finite() && duration > 0.0
}

fn clipped(interval: VisualInterval, duration: f64) -> Option<(f64, f64)> {
    if !interval.start_seconds.is_finite() || !interval.end_seconds.is_finite() {
        return None;
    }
    let start = interval.start_seconds.clamp(0.0, duration);
    let end = interval.end_seconds.clamp(0.0, duration);
    (end > start).then_some((start, end))
}

#[derive(Clone, Copy)]
struct Event {
    time: f64,
    index: usize,
    entering: bool,
}

fn build_side(
    path: &Path,
    duration: f64,
    indices: impl Iterator<Item = (usize, bool)>,
    matches: &[IntervalMatch],
) -> TimelineSide {
    let mut events = Vec::new();
    for (index, left) in indices {
        let m = &matches[index];
        let interval = if left {
            m.left_interval
        } else {
            m.right_interval
        };
        if let Some((start, end)) = clipped(interval, duration) {
            events.push(Event {
                time: start,
                index,
                entering: true,
            });
            events.push(Event {
                time: end,
                index,
                entering: false,
            });
        }
    }
    events.sort_by(|a, b| a.time.total_cmp(&b.time));
    let mut active = BTreeSet::new();
    let mut spans = Vec::new();
    let mut cursor = 0.0;
    let mut i = 0;
    while i < events.len() {
        let time = events[i].time;
        if time > cursor {
            spans.push(span(cursor, time, &active, matches));
        }
        // Process all events at one boundary together: adjacent intervals
        // are not ambiguous merely because their endpoints touch.
        while i < events.len() && events[i].time == time {
            let event = events[i];
            if event.entering {
                active.insert(event.index);
            } else {
                active.remove(&event.index);
            }
            i += 1;
        }
        cursor = time;
    }
    if cursor < duration {
        spans.push(span(cursor, duration, &active, matches));
    }
    TimelineSide {
        path: path.to_path_buf(),
        duration_seconds: duration,
        spans,
    }
}

fn span(start: f64, end: f64, active: &BTreeSet<usize>, matches: &[IntervalMatch]) -> TimelineSpan {
    let status = if active.is_empty() {
        TimelineStatus::Unmatched
    } else if active.len() > 1 || active.iter().any(|&i| matches[i].ambiguous) {
        TimelineStatus::Ambiguous
    } else {
        TimelineStatus::Matched
    };
    TimelineSpan {
        start_seconds: start,
        end_seconds: end,
        status,
        match_indices: active.iter().copied().collect(),
        full_frame_evidence: active.iter().any(|&i| {
            let m = &matches[i];
            m.spatial_match == SpatialMatch::FullFrame && m.overlay.is_none()
        }),
    }
}

fn classify_order(indices: &[usize], matches: &[IntervalMatch], ambiguous: bool) -> TimelineOrder {
    if indices.is_empty() {
        return TimelineOrder::NoMatchDetected;
    }
    // A definite inversion needs two disjoint, unambiguous intervals on
    // both timelines. Sweep left starts/ends to find a prior interval whose
    // right start is later than the current right end. O(n log n).
    let unambiguous: Vec<_> = indices
        .iter()
        .copied()
        .filter(|&i| !matches[i].ambiguous)
        .collect();
    let mut by_end = unambiguous.clone();
    by_end.sort_by(|&a, &b| {
        matches[a]
            .left_interval
            .end_seconds
            .total_cmp(&matches[b].left_interval.end_seconds)
    });
    let mut next = 0;
    let mut latest_right_start = f64::NEG_INFINITY;
    for &i in &unambiguous {
        let m = &matches[i];
        while next < by_end.len()
            && matches[by_end[next]].left_interval.end_seconds <= m.left_interval.start_seconds
        {
            latest_right_start =
                latest_right_start.max(matches[by_end[next]].right_interval.start_seconds);
            next += 1;
        }
        if latest_right_start >= m.right_interval.end_seconds {
            return TimelineOrder::Reordered;
        }
    }
    if ambiguous {
        TimelineOrder::Undetermined
    } else if indices.len() == 1 {
        TimelineOrder::SingleInterval
    } else {
        // If intervals do not invert and none overlaps, their order agrees.
        TimelineOrder::InOrder
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TemporalAlignment, VisualRegion, VisualRelationship, VisualTransform};

    fn matched(left: (f64, f64), right: (f64, f64), ambiguous: bool) -> IntervalMatch {
        let interval = |(start, end)| VisualInterval {
            start_seconds: start,
            end_seconds: end,
            coverage: (end - start) / 10.0,
        };
        IntervalMatch {
            left: "z.mp4".into(),
            right: "a.mp4".into(),
            transform: VisualTransform::Identity,
            relationship: VisualRelationship::SharedMaterial,
            temporal: TemporalAlignment {
                rate: 1.0,
                offset_seconds: right.0 - left.0,
            },
            sampling_hz: 8,
            left_region: VisualRegion::FULL,
            right_region: VisualRegion::FULL,
            spatial_match: SpatialMatch::FullFrame,
            motion: Default::default(),
            review: Default::default(),
            mean_rgb_error: 0.0,
            overlay: None,
            left_interval: interval(left),
            right_interval: interval(right),
            aligned_positions: Vec::new(),
            ambiguous,
        }
    }

    fn report(matches: Vec<IntervalMatch>) -> ExcerptReport {
        ExcerptReport {
            matches,
            video_durations: BTreeMap::from([("z.mp4".into(), 10.0), ("a.mp4".into(), 10.0)]),
            ..Default::default()
        }
    }

    #[test]
    fn union_counts_repeated_material_once_and_preserves_alternatives() {
        let input = report(vec![
            matched((1.0, 5.0), (0.0, 4.0), true),
            matched((3.0, 7.0), (6.0, 10.0), true),
        ]);
        let maps = build_timelines(&input);
        let pair = &maps[0];
        assert_eq!(pair.left.matched_seconds(), 6.0);
        assert_eq!(pair.right.matched_seconds(), 8.0);
        assert_eq!(pair.left.unmatched_seconds(), 4.0);
        assert_eq!(pair.left.ambiguous_seconds(), 6.0);
        assert_eq!(pair.left.unambiguous_full_frame_seconds(), 0.0);
        assert_eq!(pair.left.spans[2].match_indices, vec![0, 1]);
        assert_eq!(pair.order, TimelineOrder::Undetermined);
    }

    #[test]
    fn disjoint_inversion_is_reordering_not_ambiguity() {
        let input = report(vec![
            matched((0.0, 4.0), (6.0, 10.0), false),
            matched((4.0, 8.0), (0.0, 4.0), false),
        ]);
        let maps = build_timelines(&input);
        let pair = &maps[0];
        assert_eq!(pair.order, TimelineOrder::Reordered);
        assert!(!pair.has_ambiguity);
        assert_eq!(pair.left.matched_seconds(), 8.0);
        assert_eq!(pair.left.unambiguous_full_frame_seconds(), 8.0);
        assert_eq!(pair.left.spans.len(), 3);
    }

    #[test]
    fn two_unmatched_inputs_still_have_complete_gap_maps() {
        let input = report(Vec::new());
        let maps = build_timelines(&input);
        assert_eq!(maps.len(), 1);
        assert_eq!(maps[0].order, TimelineOrder::NoMatchDetected);
        assert_eq!(maps[0].left.unmatched_seconds(), 10.0);
        assert_eq!(maps[0].right.unmatched_seconds(), 10.0);
    }

    #[test]
    fn library_maps_never_infer_transitive_relationships() {
        let mut input = report(vec![matched((0.0, 4.0), (0.0, 4.0), false)]);
        input.video_durations.insert("b.mp4".into(), 10.0);
        let mut second = matched((0.0, 4.0), (0.0, 4.0), false);
        second.right = "b.mp4".into();
        input.matches.push(second);
        let maps = build_timelines(&input);
        assert_eq!(maps.len(), 2);
        assert!(maps.iter().all(|m| m.left.path == Path::new("z.mp4")));
    }
}
