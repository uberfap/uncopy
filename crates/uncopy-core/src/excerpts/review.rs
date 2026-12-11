//! Non-destructive ranking of direct, competing alignment hypotheses.
use super::*;

/// A review priority heuristic, not a confidence probability. All original
/// alignments remain visible, including lower-ranked or tied alternatives.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AlignmentReview {
    pub score: f64,
    /// One-based rank within a direct file pair. Ties share rank.
    pub pair_rank: usize,
    /// A strictly higher-scored candidate overlaps either side by > 0.25 s.
    pub higher_scored_overlap: bool,
}

fn score(m: &IntervalMatch) -> f64 {
    let motion = m.motion;
    let scales = [
        (motion.mean_change, motion.relative_error),
        (
            motion.half_second.mean_change,
            motion.half_second.relative_error,
        ),
        (
            motion.one_second.mean_change,
            motion.one_second.relative_error,
        ),
    ];
    // Missing scales do not penalize short excerpts. Downweight weak
    // temporal activity without an absolute minimum or rejection threshold.
    let mut quality = 0.0;
    let mut count = 0;
    for (change, residual) in scales {
        if let Some(error) = residual {
            quality += (1.0 - error.clamp(0.0, 1.0)) * change / (change + 2.0);
            count += 1;
        }
    }
    if count == 0 {
        return 0.0;
    }
    evidence_seconds(m) * quality / f64::from(count)
}

// Union of previously visited (strictly higher-scored) intervals.
// Shrinking each end by 0.25 s converts overlap > 0.25 s to
// ordinary positive intersection. All endpoints are nonnegative finite.
#[derive(Default)]
struct Covered(BTreeMap<u64, f64>);

impl Covered {
    fn contains_overlap(&self, interval: VisualInterval) -> bool {
        let end = interval.end_seconds - 0.25;
        if end <= interval.start_seconds {
            return false;
        }
        self.0
            .range(..end.to_bits())
            .next_back()
            .is_some_and(|(_, &e)| e > interval.start_seconds)
    }

    fn insert(&mut self, interval: VisualInterval) {
        let mut start = interval.start_seconds;
        let mut end = interval.end_seconds - 0.25;
        if end <= start {
            return;
        }
        if let Some((&s, &e)) = self.0.range(..=start.to_bits()).next_back() {
            if e >= start {
                self.0.remove(&s);
                start = f64::from_bits(s);
                end = end.max(e);
            }
        }
        while let Some((&s, &e)) = self.0.range(start.to_bits()..).next() {
            if f64::from_bits(s) > end {
                break;
            }
            self.0.remove(&s);
            end = end.max(e);
        }
        self.0.insert(start.to_bits(), end);
    }
}

pub(super) fn rank(matches: &mut [IntervalMatch]) {
    let mut pairs = BTreeMap::<_, Vec<usize>>::new();
    for (i, m) in matches.iter_mut().enumerate() {
        m.review.score = score(m);
        pairs
            .entry((m.left.clone(), m.right.clone()))
            .or_default()
            .push(i);
    }
    for mut indices in pairs.into_values() {
        indices.sort_by(|&a, &b| {
            matches[b]
                .review
                .score
                .total_cmp(&matches[a].review.score)
                .then(a.cmp(&b))
        });
        let mut left = Covered::default();
        let mut right = Covered::default();
        let mut start = 0;
        while start < indices.len() {
            let score = matches[indices[start]].review.score;
            let end =
                start + indices[start..].partition_point(|&i| matches[i].review.score == score);
            for &i in &indices[start..end] {
                let m = &mut matches[i];
                m.review.pair_rank = start + 1;
                m.review.higher_scored_overlap = left.contains_overlap(m.left_interval)
                    || right.contains_overlap(m.right_interval);
            }
            for &i in &indices[start..end] {
                left.insert(matches[i].left_interval);
                right.insert(matches[i].right_interval);
            }
            start = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn interval(start_seconds: f64, end_seconds: f64) -> VisualInterval {
        VisualInterval {
            start_seconds,
            end_seconds,
            coverage: 0.0,
        }
    }
    #[test]
    fn coverage_detects_positive_overlap_beyond_tolerance() {
        let mut covered = Covered::default();
        covered.insert(interval(0.0, 2.0));
        covered.insert(interval(5.0, 7.0));
        assert!(covered.contains_overlap(interval(1.5, 2.5)));
        assert!(!covered.contains_overlap(interval(1.75, 2.5)));
        assert!(!covered.contains_overlap(interval(2.0, 5.0)));
        covered.insert(interval(1.0, 6.0));
        assert!(covered.contains_overlap(interval(3.0, 4.0)));
    }

    fn candidate(left: (f64, f64), right: (f64, f64), residual: f64) -> IntervalMatch {
        IntervalMatch {
            left: "z.mp4".into(),
            right: "a.mp4".into(),
            transform: VisualTransform::Identity,
            relationship: VisualRelationship::SharedMaterial,
            temporal: TemporalAlignment {
                rate: 1.0,
                offset_seconds: right.0 - left.0,
            },
            sampling_hz: 4,
            left_region: VisualRegion::FULL,
            right_region: VisualRegion::FULL,
            spatial_match: SpatialMatch::FullFrame,
            motion: MotionEvidence {
                transitions: 7,
                mean_change: 10.0,
                relative_error: Some(residual),
                ..Default::default()
            },
            review: AlignmentReview::default(),
            mean_rgb_error: 5.0,
            overlay: None,
            left_interval: interval(left.0, left.1),
            right_interval: interval(right.0, right.1),
            aligned_positions: (0..8)
                .map(|i| (left.0 + f64::from(i) / 4.0, right.0 + f64::from(i) / 4.0))
                .collect(),
            ambiguous: true,
        }
    }

    #[test]
    fn ranking_preserves_ties_repeated_locations_and_short_candidates() {
        let mut matches = vec![
            candidate((0.0, 2.0), (0.0, 2.0), 0.1),
            candidate((0.0, 2.0), (6.0, 8.0), 0.1),
            candidate((0.0, 2.0), (9.0, 11.0), 0.9),
            candidate((20.0, 22.0), (20.0, 22.0), 0.9),
        ];
        rank(&mut matches);
        assert_eq!(matches.len(), 4);
        assert_eq!(matches[0].review.pair_rank, 1);
        assert_eq!(matches[1].review.pair_rank, 1);
        assert!(!matches[0].review.higher_scored_overlap);
        assert!(!matches[1].review.higher_scored_overlap);
        assert_eq!(matches[2].review.pair_rank, 3);
        assert!(matches[2].review.higher_scored_overlap);
        assert!(!matches[3].review.higher_scored_overlap);
        assert!(matches.iter().all(|m| m.ambiguous));
    }
}
