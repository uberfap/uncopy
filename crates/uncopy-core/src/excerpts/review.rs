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
        let mut start = interval.start_seconds.max(0.0) + 0.0;
        let mut end = interval.end_seconds - 0.25;
        if end <= start {
            return;
        }
        if let Some((&s, &e)) = self.0.range(..=start.to_bits()).next_back()
            && e >= start
        {
            self.0.remove(&s);
            start = f64::from_bits(s);
            end = end.max(e);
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
    rank_pairs(matches, false)
}

// Rotation fits may choose either source direction. Compare intervals in
// canonical path order without reversing the reported spatial model.
pub(super) fn rank_rotations(hits: &mut [RotationMatch]) {
    let mut alignments: Vec<_> = hits.iter_mut().map(|hit| &mut hit.alignment).collect();
    rank_pairs(&mut alignments, true);
}

fn rank_pairs<T: std::borrow::BorrowMut<IntervalMatch>>(matches: &mut [T], rotation: bool) {
    let reversed = |m: &IntervalMatch| rotation && m.left > m.right;
    let spans = |m: &IntervalMatch| {
        if reversed(m) {
            (m.right_interval, m.left_interval)
        } else {
            (m.left_interval, m.right_interval)
        }
    };
    let mut pairs = BTreeMap::<_, Vec<usize>>::new();
    for (i, m) in matches.iter_mut().enumerate() {
        let m = m.borrow_mut();
        m.review.score = score(m);
        pairs
            .entry(if reversed(m) {
                (m.right.clone(), m.left.clone())
            } else {
                (m.left.clone(), m.right.clone())
            })
            .or_default()
            .push(i);
    }
    for mut indices in pairs.into_values() {
        indices.sort_by(|&a, &b| {
            matches[b]
                .borrow()
                .review
                .score
                .total_cmp(&matches[a].borrow().review.score)
                .then(a.cmp(&b))
        });
        if rotation {
            // Include ties and lower-ranked competitors in ambiguity.
            for reverse in [false, true] {
                let (mut left, mut right) = (Covered::default(), Covered::default());
                for &i in &indices {
                    let m = matches[i].borrow_mut();
                    let (l, r) = spans(m);
                    m.ambiguous = (reverse && m.ambiguous)
                        || left.contains_overlap(l)
                        || right.contains_overlap(r);
                    left.insert(l);
                    right.insert(r);
                }
                indices.reverse();
            }
        }
        let mut left = Covered::default();
        let mut right = Covered::default();
        let mut start = 0;
        while start < indices.len() {
            let score = matches[indices[start]].borrow().review.score;
            let end = start
                + indices[start..].partition_point(|&i| matches[i].borrow().review.score == score);
            for &i in &indices[start..end] {
                let m = matches[i].borrow_mut();
                let (l, r) = spans(m);
                m.review.pair_rank = start + 1;
                m.review.higher_scored_overlap =
                    left.contains_overlap(l) || right.contains_overlap(r);
            }
            for &i in &indices[start..end] {
                let (l, r) = spans(matches[i].borrow());
                left.insert(l);
                right.insert(r);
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

    #[test]
    fn rotation_ranking_keeps_competing_offsets_in_either_direction() {
        let mut reversed = candidate((6., 8.), (0., 2.), 0.8);
        std::mem::swap(&mut reversed.left, &mut reversed.right);
        let mut hits = [
            candidate((0., 2.), (3., 5.), 0.1),
            reversed,
            candidate((10., 12.), (20., 22.), 0.1),
        ]
        .map(|alignment| RotationMatch {
            alignment,
            clockwise_degrees: 11,
            estimated_aspect: 1.5,
        });
        rank_rotations(&mut hits);
        assert!(hits[0].alignment.ambiguous);
        assert!(!hits[0].alignment.review.higher_scored_overlap);
        assert!(hits[1].alignment.ambiguous);
        assert!(hits[1].alignment.review.higher_scored_overlap);
        assert_eq!(hits[1].alignment.review.pair_rank, 3);
        assert!(!hits[2].alignment.ambiguous);
    }
}
