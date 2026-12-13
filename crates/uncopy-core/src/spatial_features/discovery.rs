//! Bounded normal-rate containment search on already sampled rasters.
//! This is an experimental pairwise window search, not a library index.
use super::{
    SpatialFrame,
    comparison::{FrameMatch, PreparedFrame, compare_prepared},
    retrieval::rank_starts,
    temporal::{
        AlignedPair, MAX_ALIGNED_PAIRS, MotionLag, SequenceCheck, eligible_for_multilag,
        motion_lags_from_strict, verify_aligned_sequence,
    },
};
use std::io;

pub const MAX_TARGET_SAMPLES: usize = 256;
/// Explicit upper bound for the paged, still-linear research search.
pub const MAX_PAGED_TARGET_SAMPLES: usize = 8192;
pub const SAMPLE_PERIOD_SECONDS: f64 = 0.25;

#[derive(Clone, Copy, Debug)]
pub struct TimedFrame<'a> {
    pub seconds: f64,
    pub frame: &'a SpatialFrame,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SampledExcerpt {
    pub target_start_index: usize,
    pub query_start_seconds: f64,
    pub query_last_sample_seconds: f64,
    pub target_start_seconds: f64,
    pub target_last_sample_seconds: f64,
    pub anchor_index: usize,
    pub anchor: FrameMatch,
    /// Unchanged strict verdict, even for an experimental recovery.
    pub sequence: SequenceCheck,
    /// Present only for an opt-in multi-baseline recovery that failed strict verification.
    pub experimental_motion_lags: Option<Vec<MotionLag>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExcerptSearch {
    pub pages: usize,
    pub candidate_offsets: usize,
    pub selected_offsets: usize,
    pub suppressed_posting_keys: usize,
    pub anchor_comparisons: usize,
    pub frame_proposals: usize,
    pub verified_sequences: usize,
    pub multilag_checks: usize,
    pub matches: Vec<SampledExcerpt>,
}

fn validate(samples: &[TimedFrame<'_>]) -> io::Result<()> {
    if let Some(first) = samples.first() {
        for (i, sample) in samples.iter().enumerate() {
            let expected = first.seconds + i as f64 * SAMPLE_PERIOD_SECONDS;
            if !sample.seconds.is_finite()
                || sample.seconds < 0.0
                || (sample.seconds - expected).abs() > 0.001
                || (sample.frame.width(), sample.frame.height())
                    != (first.frame.width(), first.frame.height())
            {
                return Err(io::Error::other("invalid 4 Hz sampled raster sequence"));
            }
        }
    }
    Ok(())
}

/// Search the full 5–32 sample query inside up to 256 target samples.
/// Both timelines must be regular 4 Hz schedules; their origins may differ.
/// Evaluate up to three anchor pairs per eligible offset, reusing lazily
/// extracted descriptors. Accept only a spatial proposal corroborated by
/// the entire aligned query. Report each accepted offset separately.
///
/// Sample times describe observations, not proven interval endpoints or
/// measured PTS. Partial query matches, sub-grid offsets, non-normal rate,
/// moving geometry and longer windows are not searched. Reject over-budget
/// inputs explicitly rather than silently truncating the search.
pub fn discover_sampled_excerpts(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
) -> io::Result<ExcerptSearch> {
    if !(5..=MAX_ALIGNED_PAIRS).contains(&query.len()) || target.len() > MAX_TARGET_SAMPLES {
        return Err(io::Error::other(
            "sampled excerpt search budget exceeded or query too short",
        ));
    }
    validate(query)?;
    validate(target)?;
    let left: Vec<_> = query.iter().map(|s| PreparedFrame::new(s.frame)).collect();
    search_page(query, target, &left, None, false)
}

fn search_page(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    left: &[PreparedFrame<'_>],
    ranked_limit: Option<usize>,
    multilag: bool,
) -> io::Result<ExcerptSearch> {
    let mut report = ExcerptSearch::default();
    if target.len() < query.len() {
        return Ok(report);
    }
    report.pages = 1;
    let right: Vec<_> = target.iter().map(|s| PreparedFrame::new(s.frame)).collect();
    let anchors = [query.len() / 2, 0, query.len() - 1];
    report.candidate_offsets = target.len() - query.len() + 1;
    let starts = if let Some(limit) = ranked_limit {
        let ranked = rank_starts(left, &right, &anchors, limit);
        report.suppressed_posting_keys = ranked.suppressed_keys;
        ranked.starts
    } else {
        (0..report.candidate_offsets).collect()
    };
    report.selected_offsets = starts.len();
    for start in starts {
        let mut fallback = None;
        for anchor_index in anchors {
            report.anchor_comparisons += 1;
            let comparison = compare_prepared(&left[anchor_index], &right[start + anchor_index])?;
            let Some(anchor) = comparison.result else {
                continue;
            };
            report.frame_proposals += 1;
            let window = &target[start..start + query.len()];
            let aligned: Vec<_> = query
                .iter()
                .zip(window)
                .map(|(l, r)| AlignedPair {
                    left_seconds: l.seconds,
                    right_seconds: r.seconds,
                    left: l.frame,
                    right: r.frame,
                })
                .collect();
            report.verified_sequences += 1;
            let sequence = verify_aligned_sequence(&aligned, anchor.geometry.transform)?;
            let strict = sequence.accepted;
            let (sequence, experimental_motion_lags) = if strict {
                (sequence, None)
            } else if multilag && fallback.is_none() && eligible_for_multilag(&sequence) {
                report.multilag_checks += 1;
                let diagnostic =
                    motion_lags_from_strict(&aligned, anchor.geometry.transform, sequence)?;
                if !diagnostic.corroborated {
                    continue;
                }
                (diagnostic.strict, Some(diagnostic.lags))
            } else {
                continue;
            };
            let hit = SampledExcerpt {
                target_start_index: start,
                query_start_seconds: query[0].seconds,
                query_last_sample_seconds: query[query.len() - 1].seconds,
                target_start_seconds: window[0].seconds,
                target_last_sample_seconds: window[window.len() - 1].seconds,
                anchor_index,
                anchor,
                sequence,
                experimental_motion_lags,
            };
            // A later strict hit takes precedence over an earlier fallback.
            // Preserve the strict reference's choice and evidence.
            if strict {
                report.matches.push(hit);
                fallback = None;
                break;
            }
            fallback = Some(hit);
        }
        if let Some(hit) = fallback {
            report.matches.push(hit);
        }
    }
    Ok(report)
}

/// Partition eligible starts into disjoint ranges. Adjacent pages share
/// exactly query_len - 1 target samples, but no eligible start is repeated.
fn pages(query_len: usize, target_len: usize) -> impl Iterator<Item = (usize, usize)> {
    let starts = target_len.saturating_sub(query_len - 1);
    let stride = MAX_TARGET_SAMPLES - query_len + 1;
    (0..starts)
        .step_by(stride)
        .map(move |start| (start, (start + MAX_TARGET_SAMPLES).min(target_len)))
}

/// Search a longer, already sampled target in overlapping bounded pages.
/// Descriptor storage is limited to the query and one 256-sample page;
/// the caller still owns all raster samples. The query descriptors are
/// reused across pages. Search work remains linear in eligible offsets.
/// The 8192-sample limit is about 34 minutes at 4 Hz. Larger targets need
/// caller-managed partitioning or future indexed retrieval.
pub fn discover_paged_excerpts(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
) -> io::Result<ExcerptSearch> {
    discover_paged(query, target, None, false)
}

/// Approximate retrieval: evaluate at most `limit_per_page` ranked offsets.
/// Offsets not selected are not verified; missing matches are inconclusive.
/// Compare against the exhaustive paged search before using this profile.
pub fn discover_ranked_excerpts(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    limit_per_page: usize,
) -> io::Result<ExcerptSearch> {
    if !(1..=MAX_TARGET_SAMPLES).contains(&limit_per_page) {
        return Err(io::Error::other("invalid ranked offset budget"));
    }
    discover_paged(query, target, Some(limit_per_page), false)
}

/// Experimental strict-first multi-baseline discovery. A strict hit
/// always wins over a fallback at the same offset. A fallback retains
/// the failed strict verdict and its additional lag evidence. This does
/// not change existing discovery APIs or establish a production verdict.
/// The optional ranked limit has the same recall caveat as ranked search.
pub fn discover_multilag_excerpts(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    limit_per_page: Option<usize>,
) -> io::Result<ExcerptSearch> {
    if limit_per_page.is_some_and(|limit| !(1..=MAX_TARGET_SAMPLES).contains(&limit)) {
        return Err(io::Error::other("invalid ranked offset budget"));
    }
    discover_paged(query, target, limit_per_page, true)
}

fn discover_paged(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    ranked_limit: Option<usize>,
    multilag: bool,
) -> io::Result<ExcerptSearch> {
    if !(5..=MAX_ALIGNED_PAIRS).contains(&query.len()) || target.len() > MAX_PAGED_TARGET_SAMPLES {
        return Err(io::Error::other(
            "paged excerpt search budget exceeded or query too short",
        ));
    }
    validate(query)?;
    validate(target)?;
    let left: Vec<_> = query.iter().map(|s| PreparedFrame::new(s.frame)).collect();
    let mut report = ExcerptSearch::default();
    for (start, end) in pages(query.len(), target.len()) {
        let page = search_page(query, &target[start..end], &left, ranked_limit, multilag)?;
        report.pages += page.pages;
        report.candidate_offsets += page.candidate_offsets;
        report.selected_offsets += page.selected_offsets;
        report.suppressed_posting_keys += page.suppressed_posting_keys;
        report.anchor_comparisons += page.anchor_comparisons;
        report.frame_proposals += page.frame_proposals;
        report.verified_sequences += page.verified_sequences;
        report.multilag_checks += page.multilag_checks;
        report
            .matches
            .extend(page.matches.into_iter().map(|mut hit| {
                hit.target_start_index += start;
                hit
            }));
    }
    report.matches.sort_by_key(|hit| hit.target_start_index);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partition_covers_every_eligible_start_once() {
        for query_len in [5, 21, 32] {
            for target_len in [0, 4, 5, 21, 32, 255, 256, 257, 4801, 8192] {
                let actual: Vec<_> = pages(query_len, target_len)
                    .flat_map(|(start, end)| {
                        assert!(end - start <= MAX_TARGET_SAMPLES);
                        start..end - query_len + 1
                    })
                    .collect();
                let expected: Vec<_> = (0..target_len.saturating_sub(query_len - 1)).collect();
                assert_eq!(actual, expected);
            }
        }
    }
}
