//! Join direct evidence for one explicitly selected pair, without
//! rerunning matchers or inferring transitive relationships.
//! Coverage is temporal observation, not track retention or deletion advice.
use crate::{
    AudioIntervalMatch, AudioSearchReport, ExcerptReport, IntervalMatch, ScanReport,
    coverage::{self, Coverage, Observation, Range},
};
use std::{io, path::Path};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    /// No report was supplied for this modality.
    NotAnalyzed,
    /// The report does not establish per-file analysis scope.
    Unknown,
    /// A reported issue, partial input or suppressed search limits coverage.
    Incomplete,
    /// Input appears in the visual duration inventory without a reported
    /// limitation. This is not exhaustive matching or stream enumeration.
    ReportedProfile,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ByteEvidence {
    NotAnalyzed,
    NoGroupReported,
    /// No matching group was found and at least one requested path had an issue.
    Incomplete,
    IdenticalGroup {
        group_index: usize,
        size_bytes: u64,
        /// Count for the whole original group, not just this pair.
        distinct_files: Option<usize>,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct VisualEvidence<'a> {
    /// Index in the original ordinary visual report.
    pub index: usize,
    /// True if the requested left side was the matcher's right side.
    pub swapped: bool,
    /// Original transform, sampling, motion and timestamp provenance.
    pub record: &'a IntervalMatch,
}

#[derive(Clone, Copy, Debug)]
pub struct AudioEvidence<'a> {
    pub index: usize,
    pub swapped: bool,
    pub record: &'a AudioIntervalMatch,
}

#[derive(Debug)]
pub struct Side<'a> {
    pub path: &'a Path,
    pub visual_scope: Scope,
    pub audio_scope: Scope,
    /// Based on the reported container duration; not proof of every frame.
    pub visual: Coverage,
    /// Audio reports do not currently supply per-stream durations.
    pub audio: Coverage,
}

#[derive(Debug)]
pub struct PairAnalysis<'a> {
    pub left: Side<'a>,
    pub right: Side<'a>,
    pub bytes: ByteEvidence,
    pub visual_evidence: Vec<VisualEvidence<'a>>,
    pub audio_evidence: Vec<AudioEvidence<'a>>,
}

/// Presentation-only partition of direct visual record indices. The original
/// review rank is a heuristic, not confidence or proof of a unique alignment.
/// No coverage, ambiguity, evidence record or deletion decision is changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct VisualReview {
    pub priority: Vec<usize>,
    pub competing: Vec<usize>,
    pub unranked: Vec<usize>,
}

impl PairAnalysis<'_> {
    /// Preserve ties and non-overlapping lower-ranked records as priorities.
    /// A competing record may be a genuine repeat or alternative occurrence.
    pub fn visual_review(&self) -> VisualReview {
        let mut ordered: Vec<_> = self.visual_evidence.iter().collect();
        ordered.sort_by_key(|e| {
            let rank = e.record.review.pair_rank;
            (rank == 0, rank, e.index)
        });
        let mut result = VisualReview::default();
        for entry in ordered {
            let review = entry.record.review;
            if review.pair_rank == 0 || !review.score.is_finite() {
                result.unranked.push(entry.index);
            } else if review.higher_scored_overlap {
                result.competing.push(entry.index);
            } else {
                result.priority.push(entry.index);
            }
        }
        result
    }
}

fn direction(left: &Path, right: &Path, a: &Path, b: &Path) -> Option<bool> {
    if left == a && right == b {
        Some(false)
    } else if left == b && right == a {
        Some(true)
    } else {
        None
    }
}

fn visual_scope(path: &Path, report: Option<&ExcerptReport>) -> Scope {
    let Some(report) = report else {
        return Scope::NotAnalyzed;
    };
    if report.partial_videos.contains_key(path)
        || report
            .issues
            .iter()
            .any(|issue| issue.path.as_path() == path)
        || report.suppressed_lookups != 0
        || report.suppressed_rate_groups != 0
        || report.withheld_fine_motion_runs() != 0
    {
        Scope::Incomplete
    } else if report.video_durations.contains_key(path) {
        Scope::ReportedProfile
    } else {
        Scope::Unknown
    }
}

fn audio_scope(path: &Path, report: Option<&AudioSearchReport>) -> Scope {
    let Some(report) = report else {
        return Scope::NotAnalyzed;
    };
    if report
        .issues
        .iter()
        .any(|issue| issue.path.as_path() == path)
        || report.suppressed_lookups != 0
        || report.suppressed_offsets != 0
        || report.suppressed_hypotheses != 0
    {
        Scope::Incomplete
    } else {
        // The current audio report has no per-file stream inventory.
        Scope::Unknown
    }
}

fn observation(range: Range, index: usize, ambiguous: bool) -> Observation {
    Observation {
        range,
        evidence_index: index,
        ambiguous,
    }
}

/// Assemble ordinary visual, audio and exact report evidence for two
/// distinct path identifiers. Reports must describe the same input
/// versions and path identities; this function does not establish that
/// binding or canonicalize paths. Indices refer to their original reports.
/// Independent experimental visual reports are deliberately not imported.
/// Audio coverage is reported on the decoded PCM timeline, with unknown
/// total extent; visual coverage uses the container timeline. Never sum
/// these modalities or infer absent streams from missing matches.
pub fn analyze_pair<'a>(
    left: &'a Path,
    right: &'a Path,
    exact: Option<&ScanReport>,
    visual: Option<&'a ExcerptReport>,
    audio: Option<&'a AudioSearchReport>,
) -> io::Result<PairAnalysis<'a>> {
    if left == right {
        return Err(io::Error::other("expected distinct pair paths"));
    }
    let bytes = match exact {
        None => ByteEvidence::NotAnalyzed,
        Some(report) => {
            let mut found = None;
            for (group_index, group) in report.groups.iter().enumerate() {
                if group.paths.iter().any(|p| p.as_path() == left)
                    && group.paths.iter().any(|p| p.as_path() == right)
                {
                    if found.is_some() {
                        return Err(io::Error::other("pair appears in multiple exact groups"));
                    }
                    found = Some(ByteEvidence::IdenticalGroup {
                        group_index,
                        size_bytes: group.size_bytes,
                        distinct_files: group.distinct_files,
                    });
                }
            }
            found.unwrap_or_else(|| {
                if report
                    .issues
                    .iter()
                    .any(|issue| issue.path.as_path() == left || issue.path.as_path() == right)
                {
                    ByteEvidence::Incomplete
                } else {
                    ByteEvidence::NoGroupReported
                }
            })
        }
    };
    let mut visuals = Vec::new();
    let mut audios = Vec::new();
    let (mut lv, mut rv, mut la, mut ra) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    if let Some(report) = visual {
        for (index, record) in report.matches.iter().enumerate() {
            let Some(swapped) = direction(left, right, &record.left, &record.right) else {
                continue;
            };
            let (a, b) = if swapped {
                (record.right_interval, record.left_interval)
            } else {
                (record.left_interval, record.right_interval)
            };
            lv.push(observation(
                Range::new(a.start_seconds, a.end_seconds)?,
                index,
                record.ambiguous,
            ));
            rv.push(observation(
                Range::new(b.start_seconds, b.end_seconds)?,
                index,
                record.ambiguous,
            ));
            visuals.push(VisualEvidence {
                index,
                swapped,
                record,
            });
        }
    }
    if let Some(report) = audio {
        for (index, record) in report.matches.iter().enumerate() {
            let Some(swapped) = direction(left, right, &record.left, &record.right) else {
                continue;
            };
            let (a, b) = if swapped {
                (record.right_start_seconds, record.left_start_seconds)
            } else {
                (record.left_start_seconds, record.right_start_seconds)
            };
            la.push(observation(
                Range::new(a, a + record.duration_seconds)?,
                index,
                false,
            ));
            ra.push(observation(
                Range::new(b, b + record.duration_seconds)?,
                index,
                false,
            ));
            audios.push(AudioEvidence {
                index,
                swapped,
                record,
            });
        }
    }
    let side = |path: &'a Path, v: &[Observation], a: &[Observation]| -> io::Result<Side<'a>> {
        let duration = visual.and_then(|report| report.video_durations.get(path).copied());
        Ok(Side {
            path,
            visual_scope: visual_scope(path, visual),
            audio_scope: audio_scope(path, audio),
            visual: coverage::aggregate(duration, v)?,
            audio: coverage::aggregate(None, a)?,
        })
    };
    Ok(PairAnalysis {
        left: side(left, &lv, &la)?,
        right: side(right, &rv, &ra)?,
        bytes,
        visual_evidence: visuals,
        audio_evidence: audios,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DuplicateGroup, ScanIssue, SpatialMatch, TemporalAlignment, VisualInterval, VisualRegion,
        VisualRelationship, VisualTransform, build_timelines,
    };
    use std::collections::BTreeMap;

    #[test]
    fn unknown_and_incomplete_scope_do_not_become_negative_evidence() {
        let a = Path::new("a");
        let b = Path::new("b");
        let mut visual = ExcerptReport::default();
        visual.video_durations.insert(a.into(), 8.0);
        visual.video_durations.insert(b.into(), 10.0);
        visual.issues.push(ScanIssue {
            path: b.into(),
            error: io::Error::other("decode failure"),
        });
        let result = analyze_pair(a, b, None, Some(&visual), None).unwrap();
        assert_eq!(result.left.visual_scope, Scope::ReportedProfile);
        assert_eq!(result.right.visual_scope, Scope::Incomplete);
        assert_eq!(result.left.audio_scope, Scope::NotAnalyzed);
        assert_eq!(result.left.visual.unconfirmed_seconds(), Some(8.0));
        assert_eq!(result.left.audio.unconfirmed_seconds(), None);
        assert_eq!(result.bytes, ByteEvidence::NotAnalyzed);
    }

    #[test]
    fn audio_direction_union_and_unrelated_pair_filter() {
        let a = Path::new("a");
        let b = Path::new("b");
        let make = |left: &Path, right: &Path, l, r| AudioIntervalMatch {
            left: left.into(),
            right: right.into(),
            left_start_seconds: l,
            right_start_seconds: r,
            duration_seconds: 4.0,
            matching_frames: 10,
            compared_frames: 10,
            landmark_votes: 100,
        };
        let report = AudioSearchReport {
            matches: vec![
                make(b, a, 10.0, 0.0),
                make(a, b, 2.0, 12.0),
                make(a, Path::new("c"), 20.0, 0.0),
            ],
            ..Default::default()
        };
        let result = analyze_pair(a, b, None, None, Some(&report)).unwrap();
        assert_eq!(result.audio_evidence.len(), 2);
        assert!(result.audio_evidence[0].swapped);
        assert!(!result.audio_evidence[1].swapped);
        assert_eq!(result.left.audio.observed_seconds(), 6.0);
        assert_eq!(result.right.audio.observed_seconds(), 6.0);
        assert_eq!(result.left.audio.ambiguous_seconds(), 2.0);
        assert_eq!(result.left.audio.observed_fraction(), None);
        assert_eq!(result.left.audio_scope, Scope::Unknown);
        let reversed = analyze_pair(b, a, None, None, Some(&report)).unwrap();
        assert_eq!(result.left.audio, reversed.right.audio);
        assert_eq!(result.right.audio, reversed.left.audio);
    }

    #[test]
    fn exact_group_is_separate_from_modality_coverage() {
        let a = Path::new("a");
        let b = Path::new("b");
        let report = ScanReport {
            groups: vec![DuplicateGroup {
                size_bytes: 123,
                distinct_files: Some(1),
                paths: vec![a.into(), b.into()],
            }],
            ..Default::default()
        };
        let result = analyze_pair(a, b, Some(&report), None, None).unwrap();
        assert_eq!(
            result.bytes,
            ByteEvidence::IdenticalGroup {
                group_index: 0,
                size_bytes: 123,
                distinct_files: Some(1),
            }
        );
        assert!(result.left.visual.spans.is_empty());
        assert_eq!(result.left.visual_scope, Scope::NotAnalyzed);
        assert!(analyze_pair(a, a, Some(&report), None, None).is_err());
    }

    #[test]
    fn invalid_direct_audio_is_rejected_without_using_other_pairs() {
        let a = Path::new("a");
        let b = Path::new("b");
        let mut report = AudioSearchReport {
            matches: vec![AudioIntervalMatch {
                left: a.into(),
                right: b.into(),
                left_start_seconds: 0.0,
                right_start_seconds: 0.0,
                duration_seconds: f64::NAN,
                matching_frames: 0,
                compared_frames: 0,
                landmark_votes: 0,
            }],
            ..Default::default()
        };
        assert!(analyze_pair(a, b, None, None, Some(&report)).is_err());
        report.matches[0].right = "c".into();
        assert!(
            analyze_pair(a, b, None, None, Some(&report))
                .unwrap()
                .audio_evidence
                .is_empty()
        );
    }

    #[test]
    fn exact_issue_does_not_assert_difference() {
        let a = Path::new("a");
        let b = Path::new("b");
        let report = ScanReport {
            issues: vec![ScanIssue {
                path: a.into(),
                error: io::Error::other("cannot read file"),
            }],
            ..Default::default()
        };
        let result = analyze_pair(a, b, Some(&report), None, None).unwrap();
        assert_eq!(result.bytes, ByteEvidence::Incomplete);
    }

    fn visual_match(left: (f64, f64), right: (f64, f64), ambiguous: bool) -> IntervalMatch {
        let interval = |(start, end)| VisualInterval {
            start_seconds: start,
            end_seconds: end,
            coverage: (end - start) / 10.0,
        };
        IntervalMatch {
            left: "z.mp4".into(),
            right: "a.mp4".into(),
            transform: VisualTransform::Rotate90Clockwise,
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

    #[test]
    fn visual_coverage_agrees_with_existing_timeline_and_preserves_direction() {
        let z = Path::new("z.mp4");
        let a = Path::new("a.mp4");
        let report = ExcerptReport {
            matches: vec![
                visual_match((1.0, 5.0), (0.0, 4.0), true),
                visual_match((3.0, 7.0), (6.0, 10.0), true),
            ],
            video_durations: BTreeMap::from([(z.into(), 10.0), (a.into(), 10.0)]),
            ..Default::default()
        };
        let existing = build_timelines(&report);
        let pair = analyze_pair(z, a, None, Some(&report), None).unwrap();
        assert_eq!(
            pair.left.visual.observed_seconds(),
            existing[0].left.matched_seconds()
        );
        assert_eq!(
            pair.right.visual.observed_seconds(),
            existing[0].right.matched_seconds()
        );
        assert_eq!(
            pair.left.visual.ambiguous_seconds(),
            existing[0].left.ambiguous_seconds()
        );
        assert_eq!(pair.left.visual.unconfirmed_seconds(), Some(4.0));
        assert_eq!(pair.left.audio_scope, Scope::NotAnalyzed);
        assert!(std::ptr::eq(
            pair.visual_evidence[0].record,
            &report.matches[0]
        ));
        let swapped = analyze_pair(a, z, None, Some(&report), None).unwrap();
        assert_eq!(swapped.right.visual, pair.left.visual);
        assert_eq!(swapped.left.visual, pair.right.visual);
        assert!(swapped.visual_evidence.iter().all(|e| e.swapped));
        // Retain original orientation, not a silently inverted transform.
        assert_eq!(
            swapped.visual_evidence[0].record.transform,
            VisualTransform::Rotate90Clockwise
        );
    }

    #[test]
    fn review_partition_preserves_ties_repeats_and_unranked_evidence() {
        let z = Path::new("z.mp4");
        let a = Path::new("a.mp4");
        let mut report = ExcerptReport {
            matches: vec![
                visual_match((0.0, 3.0), (4.0, 7.0), true),
                visual_match((0.0, 3.0), (0.0, 3.0), true),
                visual_match((0.0, 3.0), (7.0, 10.0), true),
                visual_match((4.0, 7.0), (4.0, 7.0), true),
                visual_match((7.0, 10.0), (7.0, 10.0), true),
            ],
            video_durations: BTreeMap::from([(z.into(), 10.0), (a.into(), 10.0)]),
            ..Default::default()
        };
        for (index, rank, overlap) in [(0, 3, true), (1, 1, false), (2, 1, false), (3, 4, false)] {
            report.matches[index].review = crate::AlignmentReview {
                score: 1.0 / rank as f64,
                pair_rank: rank,
                higher_scored_overlap: overlap,
            };
        }
        let pair = analyze_pair(z, a, None, Some(&report), None).unwrap();
        let review = pair.visual_review();
        assert_eq!(review.priority, vec![1, 2, 3]);
        assert_eq!(review.competing, vec![0]);
        assert_eq!(review.unranked, vec![4]);
        assert_eq!(pair.visual_evidence.len(), 5);
        assert_eq!(pair.left.visual.ambiguous_seconds(), 9.0);
        let swapped = analyze_pair(a, z, None, Some(&report), None).unwrap();
        assert_eq!(swapped.visual_review(), review);
    }

    #[test]
    fn withheld_forward_runs_make_pair_scope_inconclusive_even_without_suppression() {
        let a = Path::new("a.mp4");
        let b = Path::new("b.mp4");
        let mut visual = ExcerptReport {
            video_durations: BTreeMap::from([(a.into(), 5.0), (b.into(), 10.0)]),
            ..Default::default()
        };
        let pair = analyze_pair(a, b, None, Some(&visual), None).unwrap();
        assert_eq!(pair.left.visual_scope, Scope::ReportedProfile);
        visual.metrics.matching.push(crate::MatchingStats {
            rejected_fine_motion_runs: 3,
            ..Default::default()
        });
        visual.metrics.matching.push(crate::MatchingStats {
            rejected_fine_motion_runs: 5,
            ..Default::default()
        });
        let pair = analyze_pair(a, b, None, Some(&visual), None).unwrap();
        assert_eq!(visual.withheld_fine_motion_runs(), 8);
        assert_eq!(pair.left.visual_scope, Scope::Incomplete);
        assert_eq!(pair.right.visual_scope, Scope::Incomplete);
        assert!(pair.visual_evidence.is_empty());
    }

    #[test]
    fn partial_visual_coverage_and_audio_observation_are_independent() {
        let z = Path::new("z.mp4");
        let a = Path::new("a.mp4");
        let visual = ExcerptReport {
            matches: vec![visual_match((0.0, 5.0), (0.0, 5.0), false)],
            video_durations: BTreeMap::from([(z.into(), 5.0), (a.into(), 10.0)]),
            suppressed_lookups: 1,
            ..Default::default()
        };
        let audio = AudioSearchReport::default();
        let pair = analyze_pair(z, a, None, Some(&visual), Some(&audio)).unwrap();
        assert_eq!(pair.left.visual.observed_fraction(), Some(1.0));
        assert_eq!(pair.right.visual.observed_fraction(), Some(0.5));
        assert_eq!(pair.left.visual_scope, Scope::Incomplete);
        assert_eq!(pair.right.visual_scope, Scope::Incomplete);
        assert_eq!(pair.left.audio_scope, Scope::Unknown);
        assert_eq!(pair.left.audio.observed_fraction(), None);
        assert_eq!(pair.bytes, ByteEvidence::NotAnalyzed);
    }
}
