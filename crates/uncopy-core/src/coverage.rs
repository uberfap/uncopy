//! Temporal extent of observed matches, not proof of content retention.
//! A gap means unconfirmed material, never established uniqueness.
//! No I/O, matcher invocation, or source-file changes are performed here.

use std::{collections::BTreeMap, io};

/// A finite, nonempty half-open interval in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    start: f64,
    end: f64,
}

impl Range {
    pub fn new(start: f64, end: f64) -> io::Result<Self> {
        if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
            return Err(io::Error::other("invalid coverage interval"));
        }
        Ok(Self {
            start: if start == 0.0 { 0.0 } else { start },
            end,
        })
    }

    pub fn start(self) -> f64 {
        self.start
    }

    pub fn end(self) -> f64 {
        self.end
    }

    pub fn seconds(self) -> f64 {
        self.end - self.start
    }
}

/// A reference to one original evidence record. Do not mix independent
/// modality timelines or use retrieval-only candidates as observations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
    pub range: Range,
    pub evidence_index: usize,
    /// The original matcher reports an alternative alignment.
    pub ambiguous: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    /// No match evidence covers this range; uniqueness is not established.
    Unconfirmed,
    Observed,
    /// Multiple alignments or explicitly ambiguous evidence cover the range.
    Ambiguous,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub range: Range,
    pub status: Status,
    pub evidence_indices: Vec<usize>,
}

/// When the extent is unknown, only observed spans are emitted. Gaps and
/// fractions require a known duration. Duration does not imply decode success.
#[derive(Clone, Debug, PartialEq)]
pub struct Coverage {
    pub duration_seconds: Option<f64>,
    pub spans: Vec<Span>,
}

impl Coverage {
    /// Union of observed intervals, including ambiguous extents.
    pub fn observed_seconds(&self) -> f64 {
        self.spans
            .iter()
            .filter(|s| s.status != Status::Unconfirmed)
            .map(|s| s.range.seconds())
            .fold(0.0, |total, seconds| total + seconds)
    }

    pub fn ambiguous_seconds(&self) -> f64 {
        self.spans
            .iter()
            .filter(|s| s.status == Status::Ambiguous)
            .map(|s| s.range.seconds())
            .fold(0.0, |total, seconds| total + seconds)
    }

    pub fn unconfirmed_seconds(&self) -> Option<f64> {
        self.duration_seconds.map(|_| {
            self.spans
                .iter()
                .filter(|s| s.status == Status::Unconfirmed)
                .map(|s| s.range.seconds())
                .fold(0.0, |total, seconds| total + seconds)
        })
    }

    pub fn observed_fraction(&self) -> Option<f64> {
        self.duration_seconds
            .map(|duration| (self.observed_seconds() / duration).clamp(0.0, 1.0))
    }
}

#[derive(Clone, Copy)]
struct Event {
    time: f64,
    index: usize,
    start: bool,
    ambiguous: bool,
}

fn emit(
    spans: &mut Vec<Span>,
    start: f64,
    end: f64,
    active: &BTreeMap<usize, (usize, usize)>,
    duration_known: bool,
) {
    if end <= start || (active.is_empty() && !duration_known) {
        return;
    }
    let status = if active.is_empty() {
        Status::Unconfirmed
    } else if active.len() > 1 || active.values().any(|&(_, ambiguous)| ambiguous > 0) {
        Status::Ambiguous
    } else {
        Status::Observed
    };
    let evidence_indices: Vec<_> = active.keys().copied().collect();
    if let Some(last) = spans.last_mut()
        && last.range.end == start
        && last.status == status
        && last.evidence_indices == evidence_indices
    {
        last.range.end = end;
        return;
    }
    spans.push(Span {
        range: Range { start, end },
        status,
        evidence_indices,
    });
}

/// Partition one timeline into disjoint extents with sorted provenance.
/// Reject an invalid duration or evidence extending beyond the supplied
/// extent rather than silently clipping it. Multiple records are retained
/// as ambiguity, even if they happen to describe the same correspondence.
/// Repeated uses of the same evidence index are counted only once per span.
pub fn aggregate(duration: Option<f64>, observations: &[Observation]) -> io::Result<Coverage> {
    if duration.is_some_and(|d| !d.is_finite() || d <= 0.0) {
        return Err(io::Error::other("invalid coverage duration"));
    }
    let mut events = Vec::new();
    for obs in observations {
        if duration.is_some_and(|d| obs.range.end > d) {
            return Err(io::Error::other("coverage outside known duration"));
        }
        for (time, start) in [(obs.range.start, true), (obs.range.end, false)] {
            events.push(Event {
                time,
                index: obs.evidence_index,
                start,
                ambiguous: obs.ambiguous,
            });
        }
    }
    events.sort_unstable_by(|a, b| {
        a.time
            .total_cmp(&b.time)
            .then(a.start.cmp(&b.start))
            .then(a.index.cmp(&b.index))
    });
    let mut active = BTreeMap::<usize, (usize, usize)>::new();
    let mut spans = Vec::new();
    let mut previous = 0.0;
    for event in events {
        emit(
            &mut spans,
            previous,
            event.time,
            &active,
            duration.is_some(),
        );
        let count = active.entry(event.index).or_default();
        if event.start {
            count.0 += 1;
            count.1 += usize::from(event.ambiguous);
        } else {
            count.0 -= 1;
            count.1 -= usize::from(event.ambiguous);
            if count.0 == 0 {
                active.remove(&event.index);
            }
        }
        previous = event.time;
    }
    if let Some(end) = duration {
        emit(&mut spans, previous, end, &active, true);
    }
    Ok(Coverage {
        duration_seconds: duration,
        spans,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(start: f64, end: f64, index: usize, ambiguous: bool) -> Observation {
        Observation {
            range: Range::new(start, end).unwrap(),
            evidence_index: index,
            ambiguous,
        }
    }

    #[test]
    fn union_counts_overlap_once_and_retains_sorted_provenance() {
        let input = [obs(5.0, 9.0, 7, false), obs(2.0, 7.0, 3, false)];
        let coverage = aggregate(Some(10.0), &input).unwrap();
        assert_eq!(coverage.observed_seconds(), 7.0);
        assert_eq!(coverage.ambiguous_seconds(), 2.0);
        assert_eq!(coverage.unconfirmed_seconds(), Some(3.0));
        assert_eq!(coverage.spans[2].evidence_indices, vec![3, 7]);
        assert_eq!(
            coverage,
            aggregate(Some(10.0), &[input[1], input[0]]).unwrap()
        );
    }

    #[test]
    fn repeated_index_does_not_inflate_coverage() {
        let input = [obs(1.0, 4.0, 1, false), obs(2.0, 5.0, 1, false)];
        let coverage = aggregate(Some(6.0), &input).unwrap();
        assert_eq!(coverage.observed_seconds(), 4.0);
        assert_eq!(coverage.ambiguous_seconds(), 0.0);
        assert_eq!(coverage.spans.len(), 3);
    }

    #[test]
    fn ambiguity_is_local_and_unknown_extent_has_no_fraction() {
        let input = [obs(1.0, 5.0, 1, false), obs(2.0, 3.0, 1, true)];
        let coverage = aggregate(None, &input).unwrap();
        assert_eq!(coverage.observed_seconds(), 4.0);
        assert_eq!(coverage.ambiguous_seconds(), 1.0);
        assert_eq!(coverage.unconfirmed_seconds(), None);
        assert_eq!(coverage.observed_fraction(), None);
        assert_eq!(coverage.spans.len(), 3);
        assert_eq!(coverage.spans[1].status, Status::Ambiguous);
    }

    #[test]
    fn empty_evidence_does_not_assert_unique_content() {
        let coverage = aggregate(Some(6.0), &[]).unwrap();
        assert_eq!(coverage.spans[0].status, Status::Unconfirmed);
        assert_eq!(coverage.unconfirmed_seconds(), Some(6.0));
        assert_eq!(coverage.observed_fraction(), Some(0.0));
        assert!(aggregate(None, &[]).unwrap().spans.is_empty());
    }

    #[test]
    fn invalid_ranges_and_durations_fail_closed() {
        assert!(Range::new(f64::NAN, 1.0).is_err());
        assert!(Range::new(0.0, f64::INFINITY).is_err());
        assert!(Range::new(-1.0, 1.0).is_err());
        assert!(Range::new(1.0, 1.0).is_err());
        assert!(aggregate(Some(0.0), &[]).is_err());
        assert!(aggregate(Some(f64::NAN), &[]).is_err());
        assert!(aggregate(Some(4.0), &[obs(3.0, 5.0, 0, false)]).is_err());
    }
}
