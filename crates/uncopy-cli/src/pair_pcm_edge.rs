//! Optional trailing-edge checks on the decoded PCM ordinal timeline.
//! These are a conservative review view, not continuous matching evidence.
use serde_json::{Value, json};
use std::io;
use uncopy_core::{
    analysis::Analysis,
    coverage::{self, Coverage, Observation, Range},
    pair_analysis::{AudioEvidence, PairAnalysis},
    pcm_edge::{MAX_DECODE_SECONDS, PcmEdgeOutcome, PcmPairEdgeProbe, probe_paired_pcm_edge},
};

const MAX_PROBES: usize = 2;
const MAX_RECORDS_CONSIDERED: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
struct EndCap {
    index: usize,
    left_seconds: f64,
    right_seconds: f64,
}

pub(super) struct Check {
    pub evidence: Value,
    pub capped_coverage: Option<[Coverage; 2]>,
}

fn ranges(hit: &AudioEvidence<'_>) -> io::Result<[Range; 2]> {
    let m = hit.record;
    let (a, b) = if hit.swapped {
        (m.right_start_seconds, m.left_start_seconds)
    } else {
        (m.left_start_seconds, m.right_start_seconds)
    };
    Ok([
        Range::new(a, a + m.duration_seconds)?,
        Range::new(b, b + m.duration_seconds)?,
    ])
}

fn eligible(ranges: [Range; 2]) -> bool {
    ranges.iter().all(|range| {
        range.seconds() >= 0.5
            && (0.25..=f64::from(MAX_DECODE_SECONDS) - 0.25).contains(&range.end())
    })
}

fn cap_for_difference(
    index: usize,
    ranges: [Range; 2],
    rate: u32,
    left_start_sample: u64,
    right_start_sample: u64,
    first_left: u64,
) -> Option<EndCap> {
    let offset = first_left.checked_sub(left_start_sample)?;
    let first_right = right_start_sample.checked_add(offset)?;
    let end = [first_left, first_right].map(|sample| sample as f64 / f64::from(rate));
    // Both sides must be strictly shortened together. Never lengthen or
    // erase a record, and never apply a cap to only one side of a pair.
    if ranges
        .iter()
        .zip(end)
        .all(|(range, t)| t > range.start() && t < range.end())
    {
        Some(EndCap {
            index,
            left_seconds: end[0],
            right_seconds: end[1],
        })
    } else {
        None
    }
}

fn capped_coverage(pair: &PairAnalysis<'_>, caps: &[EndCap]) -> io::Result<Option<[Coverage; 2]>> {
    if caps.is_empty() {
        return Ok(None);
    }
    let mut left = Vec::with_capacity(pair.audio_evidence.len());
    let mut right = Vec::with_capacity(pair.audio_evidence.len());
    for hit in &pair.audio_evidence {
        let [a, b] = ranges(hit)?;
        let cap = caps.iter().find(|c| c.index == hit.index);
        let intervals = if let Some(cap) = cap {
            [
                Range::new(a.start(), cap.left_seconds)?,
                Range::new(b.start(), cap.right_seconds)?,
            ]
        } else {
            [a, b]
        };
        for (range, output) in intervals.into_iter().zip([&mut left, &mut right]) {
            output.push(Observation {
                range,
                evidence_index: hit.index,
                ambiguous: false,
            });
        }
    }
    Ok(Some([
        coverage::aggregate(pair.left.audio.duration_seconds, &left)?,
        coverage::aggregate(pair.right.audio.duration_seconds, &right)?,
    ]))
}

fn probe_evidence(
    index: usize,
    ranges: [Range; 2],
    probe: &PcmPairEdgeProbe,
) -> (Value, Option<EndCap>) {
    let mut cap = None;
    let result = match (
        probe.sample_rate,
        probe.left_start_sample,
        probe.right_start_sample,
        probe.outcome,
    ) {
        (
            Some(rate),
            Some(left),
            Some(right),
            PcmEdgeOutcome::Difference {
                first_different_sample,
            },
        ) => {
            let first_right = right + (first_different_sample - left);
            cap = cap_for_difference(index, ranges, rate, left, right, first_different_sample);
            json!({
                "status": "sample_difference_observed",
                "left_first_different_sample": first_different_sample,
                "right_first_different_sample": first_right,
            })
        }
        (
            _,
            Some(left),
            Some(right),
            PcmEdgeOutcome::NoDifference {
                end_sample_exclusive,
            },
        ) => json!({
            "status": "no_difference_in_window",
            "left_end_sample_exclusive": end_sample_exclusive,
            "right_end_sample_exclusive": right + (end_sample_exclusive - left),
        }),
        (_, _, _, PcmEdgeOutcome::Inconclusive(reason)) => {
            json!({"status": "inconclusive", "reason": reason})
        }
        _ => json!({"status": "inconclusive", "reason": "missing_native_ordinal_provenance"}),
    };
    (
        json!({
            "record_index": index,
            "left_estimated_end_seconds": ranges[0].end(),
            "right_estimated_end_seconds": ranges[1].end(),
            "sample_rate": probe.sample_rate,
            "left_stream_index": probe.left_stream,
            "right_stream_index": probe.right_stream,
            "left_start_sample": probe.left_start_sample,
            "right_start_sample": probe.right_start_sample,
            "evidence": result,
        }),
        cap,
    )
}

pub(super) fn check(report: &Analysis) -> io::Result<Check> {
    let pair = report.pair()?;
    let mut probes = Vec::new();
    let mut caps = Vec::new();
    let mut considered = 0;
    for hit in pair.audio_evidence.iter().take(MAX_RECORDS_CONSIDERED) {
        considered += 1;
        let intervals = ranges(hit)?;
        if !eligible(intervals) {
            continue;
        }
        let result = probe_paired_pcm_edge(
            report.left(),
            report.right(),
            intervals[0].end(),
            intervals[1].end(),
        )
        .unwrap_or(PcmPairEdgeProbe {
            sample_rate: None,
            left_stream: None,
            right_stream: None,
            left_start_sample: None,
            right_start_sample: None,
            outcome: PcmEdgeOutcome::Inconclusive("native_pcm_probe_unavailable"),
        });
        let (evidence, cap) = probe_evidence(hit.index, intervals, &result);
        probes.push(evidence);
        if let Some(cap) = cap {
            caps.push(cap);
        }
        if probes.len() == MAX_PROBES {
            break;
        }
    }
    // A lasting source change must fail closed, not publish stale caps.
    // The exporter also revalidates the original source-bound report.
    report.revalidate()?;
    let capped_coverage = capped_coverage(&pair, &caps)?;
    let evidence = json!({
        "profile": "native_mono_pcm_s16le_decoded_ordinal_trailing_v1",
        "scope": if probes.is_empty() { "no_eligible_record" } else { "bounded_probe" },
        "timeline": "zero_based_decoded_sample_ordinal",
        "continuous_coverage_verified": false,
        "max_probes": MAX_PROBES,
        "max_records_considered": MAX_RECORDS_CONSIDERED,
        "max_decode_seconds": MAX_DECODE_SECONDS,
        "records_considered": considered,
        "unprobed_records": pair.audio_evidence.len() - probes.len(),
        "probes": probes,
        "applied_end_caps": caps.iter().map(|cap| json!({
            "record_index": cap.index,
            "left_end_seconds": cap.left_seconds,
            "right_end_seconds": cap.right_seconds,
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
    use std::path::PathBuf;
    use uncopy_core::{AudioIntervalMatch, AudioSearchReport, pair_analysis::analyze_pair};

    fn hit(left: f64, right: f64, duration: f64) -> AudioIntervalMatch {
        AudioIntervalMatch {
            left: PathBuf::from("a"),
            right: PathBuf::from("b"),
            left_start_seconds: left,
            right_start_seconds: right,
            duration_seconds: duration,
            matching_frames: 100,
            compared_frames: 100,
            landmark_votes: 100,
        }
    }

    #[test]
    fn exact_shifted_caps_are_applied_symmetrically_only_inside_both_extents() {
        let ranges = [
            Range::new(0.0, 7.128).unwrap(),
            Range::new(1.024, 8.152).unwrap(),
        ];
        let cap = cap_for_difference(0, ranges, 48_000, 330_000, 379_152, 336_001).unwrap();
        assert_eq!(cap.left_seconds, 336_001.0 / 48_000.0);
        assert_eq!(cap.right_seconds, 385_153.0 / 48_000.0);
        assert!(cap_for_difference(0, ranges, 48_000, 0, 49_152, 0).is_none());
        assert!(cap_for_difference(0, ranges, 48_000, 330_000, 379_152, 350_000).is_none());
        assert!(cap_for_difference(0, ranges, 48_000, 330_000, 379_152, 329_999).is_none());
    }

    #[test]
    fn only_the_probed_record_is_capped_and_competing_coverage_is_preserved() {
        let report = AudioSearchReport {
            matches: vec![hit(0.0, 1.0, 7.2), hit(6.5, 5.0, 2.0)],
            ..AudioSearchReport::default()
        };
        let pair = analyze_pair(
            report.matches[0].right.as_path(),
            report.matches[0].left.as_path(),
            None,
            None,
            Some(&report),
        )
        .unwrap();
        let capped = capped_coverage(
            &pair,
            &[EndCap {
                index: 0,
                left_seconds: 8.0,
                right_seconds: 7.0,
            }],
        )
        .unwrap()
        .unwrap();
        assert!((pair.left.audio.observed_seconds() - 7.2).abs() < 1e-9);
        assert_eq!(pair.right.audio.observed_seconds(), 8.5);
        assert_eq!(capped[0].observed_seconds(), 7.0);
        assert_eq!(capped[1].observed_seconds(), 8.5);
        assert!((capped[1].ambiguous_seconds() - 0.5).abs() < 1e-9);
        assert!(capped_coverage(&pair, &[]).unwrap().is_none());
    }

    #[test]
    fn unsupported_and_no_difference_evidence_never_caps() {
        let ranges = [Range::new(0.0, 5.0).unwrap(); 2];
        let probe = PcmPairEdgeProbe {
            sample_rate: Some(48_000),
            left_stream: Some(1),
            right_stream: Some(2),
            left_start_sample: Some(228_000),
            right_start_sample: Some(228_000),
            outcome: PcmEdgeOutcome::NoDifference {
                end_sample_exclusive: 252_000,
            },
        };
        let (json, cap) = probe_evidence(0, ranges, &probe);
        assert!(cap.is_none());
        assert_eq!(json["evidence"]["right_end_sample_exclusive"], 252_000);
        let (_, cap) = probe_evidence(
            0,
            ranges,
            &PcmPairEdgeProbe {
                outcome: PcmEdgeOutcome::Inconclusive("equal_anchor_missing"),
                ..probe
            },
        );
        assert!(cap.is_none());
        assert!(!eligible([Range::new(0.0, 0.25).unwrap(); 2]));
        assert!(!eligible([Range::new(0.0, 30.0).unwrap(); 2]));
    }
}
