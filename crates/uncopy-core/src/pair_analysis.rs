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
    IdenticalGroup { size_bytes: u64 },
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
        || report.issues.iter().any(|issue| issue.path == path)
        || report.suppressed_lookups != 0
        || report.suppressed_rate_groups != 0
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
    if report.issues.iter().any(|issue| issue.path == path)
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
            let mut size = None;
            for group in &report.groups {
                if group.paths.iter().any(|p| p == left)
                    && group.paths.iter().any(|p| p == right)
                {
                    if size.is_some_and(|prior| prior != group.size_bytes) {
                        return Err(io::Error::other("conflicting exact group sizes"));
                    }
                    size = Some(group.size_bytes);
                }
            }
            size.map_or(ByteEvidence::NoGroupReported, |size_bytes| {
                ByteEvidence::IdenticalGroup { size_bytes }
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
    let side = |path, v: &[Observation], a: &[Observation]| -> io::Result<Side<'a>> {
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
    use crate::{DuplicateGroup, ScanIssue};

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
        assert_eq!(result.bytes, ByteEvidence::IdenticalGroup { size_bytes: 123 });
        assert!(result.left.visual.spans.is_empty());
        assert_eq!(result.left.visual_scope, Scope::NotAnalyzed);
        assert!(analyze_pair(a, a, Some(&report), None, None).is_err());
    }
}
