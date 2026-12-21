//! Optional, read-only trailing-edge check on an existing visual alignment.
use serde_json::{Value, json};
use std::io;
use uncopy_core::{
    IntervalMatch, SpatialMatch, VisualTransform,
    analysis::Analysis,
    spatial_features::timestamps::{TimestampedFrame, decode_dense_spatial_batch},
};
use uncopy_core::{
    coverage::{self, Coverage, Observation, Range},
    pair_analysis::PairAnalysis,
};

const MAX_PROBES: usize = 2;
const MAX_RECORDS_CONSIDERED: usize = 16;
const FRAMES_PER_SIDE: usize = 16;
const LONG_EDGE: usize = 128;
const ANCHOR_TOLERANCE_SECONDS: f64 = 0.000_001;

fn same_timestamp(a: &TimestampedFrame, b: &TimestampedFrame) -> bool {
    i128::from(a.pts) * i128::from(a.time_base_num) * i128::from(b.time_base_den)
        == i128::from(b.pts) * i128::from(b.time_base_num) * i128::from(a.time_base_den)
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Difference(f64, f64),
    NoDifference(f64),
    Inconclusive(&'static str),
}

fn inspect(anchor: f64, left: &[TimestampedFrame], right: &[TimestampedFrame]) -> Outcome {
    let index = |frames: &[TimestampedFrame]| {
        let mut at = frames
            .iter()
            .enumerate()
            .filter(|(_, frame)| (frame.seconds() - anchor).abs() <= ANCHOR_TOLERANCE_SECONDS);
        let (i, _) = at.next()?;
        at.next().is_none().then_some(i)
    };
    let (Some(a), Some(b)) = (index(left), index(right)) else {
        return Outcome::Inconclusive("native_anchor_missing_or_ambiguous");
    };
    if !same_timestamp(&left[a], &right[b]) || left[a].frame != right[b].frame {
        return Outcome::Inconclusive("native_anchor_not_equal");
    }
    let mut previous = left[a].seconds();
    let mut pairs = 0;
    for (l, r) in left[a + 1..].iter().zip(&right[b + 1..]) {
        if !same_timestamp(l, r) || l.seconds() <= previous {
            return Outcome::Inconclusive("native_timestamps_do_not_pair");
        }
        pairs += 1;
        if l.frame != r.frame {
            return Outcome::Difference(previous, l.seconds());
        }
        previous = l.seconds();
    }
    if pairs == 0 {
        return Outcome::Inconclusive("no_later_native_pair");
    }
    Outcome::NoDifference(previous)
}

fn anchor(record: &IntervalMatch) -> Option<f64> {
    if record.ambiguous
        || record.transform != VisualTransform::Identity
        || record.spatial_match != SpatialMatch::FullFrame
        || record.overlay.is_some()
        || record.temporal.rate != 1.0
        || record.temporal.offset_seconds.abs() > ANCHOR_TOLERANCE_SECONDS
    {
        return None;
    }
    let [Some(a), Some(b)] = crate::pair_boundaries::extents(record, false) else {
        return None;
    };
    if (a.last - b.last).abs() > ANCHOR_TOLERANCE_SECONDS
        || a.unsampled_trailing.min(b.unsampled_trailing) <= ANCHOR_TOLERANCE_SECONDS
    {
        return None;
    }
    Some(a.last)
}

#[derive(Clone, Copy, Debug)]
struct EndCap {
    index: usize,
    end_seconds: f64,
}

pub(super) struct Check {
    pub evidence: Value,
    pub capped_coverage: Option<[Coverage; 2]>,
}

fn cap_range(original: Range, end: f64) -> Range {
    // A one-sided cap can never lengthen or erase a record. If the
    // timestamp does not lie in the interior, leave the estimate alone.
    if end > original.start() && end < original.end() {
        Range::new(original.start(), end).unwrap_or(original)
    } else {
        original
    }
}

fn capped_coverage(pair: &PairAnalysis<'_>, caps: &[EndCap]) -> io::Result<Option<[Coverage; 2]>> {
    if caps.is_empty() {
        return Ok(None);
    }
    let mut left = Vec::with_capacity(pair.visual_evidence.len());
    let mut right = Vec::with_capacity(pair.visual_evidence.len());
    for hit in &pair.visual_evidence {
        let record = hit.record;
        let (a, b) = if hit.swapped {
            (record.right_interval, record.left_interval)
        } else {
            (record.left_interval, record.right_interval)
        };
        let cap = caps.iter().find(|c| c.index == hit.index);
        for (interval, output) in [(a, &mut left), (b, &mut right)] {
            let original = Range::new(interval.start_seconds, interval.end_seconds)?;
            let range = cap.map_or(original, |c| cap_range(original, c.end_seconds));
            output.push(Observation {
                range,
                evidence_index: hit.index,
                ambiguous: record.ambiguous,
            });
        }
    }
    Ok(Some([
        coverage::aggregate(pair.left.visual.duration_seconds, &left)?,
        coverage::aggregate(pair.right.visual.duration_seconds, &right)?,
    ]))
}

pub(super) fn check(report: &Analysis) -> io::Result<Check> {
    let pair = report.pair()?;
    let review = pair.visual_review();
    let mut probes = Vec::new();
    let mut caps = Vec::new();
    for index in review
        .priority
        .iter()
        .chain(&review.unranked)
        .take(MAX_RECORDS_CONSIDERED)
    {
        let Some(record) = pair.visual_evidence.iter().find(|r| r.index == *index) else {
            continue;
        };
        let Some(anchor) = anchor(record.record) else {
            continue;
        };
        let seek = (anchor - 0.125).max(0.0);
        let left = decode_dense_spatial_batch(report.left(), seek, FRAMES_PER_SIDE, LONG_EDGE);
        let right = decode_dense_spatial_batch(report.right(), seek, FRAMES_PER_SIDE, LONG_EDGE);
        let outcome = match (&left, &right) {
            (Ok(left), Ok(right)) => inspect(anchor, left, right),
            _ => Outcome::Inconclusive("bounded_native_decode_incomplete"),
        };
        let evidence = match outcome {
            Outcome::Difference(equal, different) => {
                let m = record.record;
                if different
                    > m.left_interval
                        .start_seconds
                        .max(m.right_interval.start_seconds)
                    && different
                        < m.left_interval
                            .end_seconds
                            .max(m.right_interval.end_seconds)
                {
                    caps.push(EndCap {
                        index: *index,
                        end_seconds: different,
                    });
                }
                json!({
                    "status": "raster_difference_observed",
                    "last_equal_seconds": equal,
                    "first_different_seconds": different,
                })
            }
            Outcome::NoDifference(last) => json!({
                "status": "no_raster_difference_observed",
                "last_equal_seconds": last,
            }),
            Outcome::Inconclusive(reason) => json!({"status": "inconclusive", "reason": reason}),
        };
        probes.push(json!({"record_index": index, "anchor_seconds": anchor, "evidence": evidence}));
        if probes.len() == MAX_PROBES {
            break;
        }
    }
    // The pair-report exporter revalidates both source identities after probing.
    let capped_coverage = capped_coverage(&pair, &caps)?;
    let evidence = json!({
        "profile": "native_timestamp_gray128_zero_offset_v1",
        "scope": if probes.is_empty() { "no_eligible_record" } else { "bounded_probe" },
        "continuous_coverage_verified": false,
        "max_probes": MAX_PROBES,
        "max_records_considered": MAX_RECORDS_CONSIDERED,
        "frames_per_side": FRAMES_PER_SIDE,
        "probes": probes,
        "applied_end_caps": caps.iter().map(|cap| json!({
            "record_index": cap.index,
            "end_seconds": cap.end_seconds,
        })).collect::<Vec<_>>(),
    });
    Ok(Check {
        evidence,
        capped_coverage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use uncopy_core::spatial_features::SpatialFrame;

    fn frames(values: &[(i64, u8)]) -> Vec<TimestampedFrame> {
        values
            .iter()
            .map(|&(pts, v)| TimestampedFrame {
                pts,
                time_base_num: 1,
                time_base_den: 20,
                frame: SpatialFrame::new(1, 1, vec![v]).unwrap(),
            })
            .collect()
    }

    #[test]
    fn cap_only_shortens_its_estimate() {
        let original = Range::new(0.0, 7.025).unwrap();
        assert_eq!(cap_range(original, 7.0).end(), 7.0);
        for t in [-1.0, 0.0, 7.025, 8.0, f64::NAN] {
            assert_eq!(cap_range(original, t).end(), 7.025);
        }
    }

    #[test]
    fn compares_consecutive_native_pairs_not_an_interpolated_tail() {
        let left = frames(&[(138, 1), (139, 2), (140, 3)]);
        let right = frames(&[(138, 1), (139, 2), (140, 99)]);
        assert_eq!(inspect(6.9, &left, &right), Outcome::Difference(6.95, 7.0));
        assert_eq!(inspect(6.9, &left, &left), Outcome::NoDifference(7.0));
    }

    #[test]
    fn missing_anchor_and_unpaired_timestamps_are_inconclusive() {
        let left = frames(&[(138, 1), (139, 2), (140, 3)]);
        let right = frames(&[(138, 1), (140, 2), (141, 3)]);
        assert_eq!(
            inspect(6.9, &left, &right),
            Outcome::Inconclusive("native_timestamps_do_not_pair")
        );
        assert_eq!(
            inspect(6.95, &left, &right),
            Outcome::Inconclusive("native_anchor_missing_or_ambiguous")
        );
    }
}
