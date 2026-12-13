//! Bounded normal-rate containment search on already sampled rasters.
//! This is an experimental pairwise window search, not a library index.
use super::{
    SpatialFrame,
    comparison::{FrameMatch, PreparedFrame, compare_prepared},
    retrieval::{rank_coarse_starts, rank_starts},
    temporal::{
        AlignedPair, MAX_ALIGNED_PAIRS, MotionLag, SequenceCheck, eligible_for_multilag,
        motion_lags_from_strict, verify_aligned_sequence,
    },
    verification::verify_similarity,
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

/// Scheduled-grid proposal only. Pixel evidence guides native refinement;
/// it is not sufficient to accept a video match.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetProposal {
    pub target_start_index: usize,
    pub approximate_offset_seconds: f64,
    pub passing_frames: usize,
    pub mean_passing_correlation: f64,
    pub anchor: FrameMatch,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProposalSearch {
    pub pages: usize,
    pub eligible_offsets: usize,
    pub selected_offsets: usize,
    pub anchor_comparisons: usize,
    pub suppressed_posting_keys: usize,
    pub eligible_proposals: usize,
    pub coarse_added_offsets: usize,
    pub proposals: Vec<OffsetProposal>,
}

/// Retrieve a bounded list of approximate offsets without requiring motion
/// agreement on the synthetic grid. Require at least half the query frames
/// to pass under one anchor's fixed geometry. Rank by passing frame count,
/// then mean passing correlation, then earlier offset. Keep at most one
/// proposal per offset. The per-page and global limits can miss matches;
/// these proposals require independent native timestamp verification.
pub fn propose_sampled_offsets(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    per_page: usize,
    limit: usize,
) -> io::Result<ProposalSearch> {
    propose_sampled_offsets_with_profile(
        query,
        target,
        per_page,
        limit,
        OffsetRetrieval::Descriptor,
    )
}

/// Separate opt-in retrieval profile. Hybrid preserves the descriptor
/// selections and unions up to per_page additional coarse-ranked starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OffsetRetrieval {
    #[default]
    Descriptor,
    Hybrid,
}

pub fn propose_sampled_offsets_with_profile(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    per_page: usize,
    limit: usize,
    profile: OffsetRetrieval,
) -> io::Result<ProposalSearch> {
    if !(5..=MAX_ALIGNED_PAIRS).contains(&query.len())
        || target.len() > MAX_PAGED_TARGET_SAMPLES
        || !(1..=MAX_TARGET_SAMPLES).contains(&per_page)
        || !(1..=256).contains(&limit)
    {
        return Err(io::Error::other("invalid offset proposal budget"));
    }
    validate(query)?;
    validate(target)?;
    let left: Vec<_> = query.iter().map(|s| PreparedFrame::new(s.frame)).collect();
    let anchors = [query.len() / 2, 0, query.len() - 1];
    let mut report = ProposalSearch::default();
    for (begin, end) in pages(query.len(), target.len()) {
        let page = &target[begin..end];
        let right: Vec<_> = page.iter().map(|s| PreparedFrame::new(s.frame)).collect();
        let ranked = rank_starts(&left, &right, &anchors, per_page);
        report.pages += 1;
        report.eligible_offsets += page.len() - query.len() + 1;
        report.suppressed_posting_keys += ranked.suppressed_keys;
        let mut starts = ranked.starts;
        if profile == OffsetRetrieval::Hybrid && per_page <= page.len() - query.len() {
            let old = starts.len();
            starts.extend(
                rank_coarse_starts(query, page, [0, query.len() / 2, query.len() - 1])
                    .into_iter()
                    .take(per_page),
            );
            starts.sort_unstable();
            starts.dedup();
            report.coarse_added_offsets += starts.len() - old;
        }
        report.selected_offsets += starts.len();
        for start in starts {
            report.anchor_comparisons += anchors.len();
            let best = evaluate_offset(query, page, &left, &right, &anchors, start, begin + start)?;
            if let Some(hit) = best {
                report.eligible_proposals += 1;
                report.proposals.push(hit);
            }
        }
        report.proposals.sort_by(proposal_order);
        report.proposals.truncate(limit);
    }
    Ok(report)
}

fn evaluate_offset(
    query: &[TimedFrame<'_>],
    page: &[TimedFrame<'_>],
    left: &[PreparedFrame<'_>],
    right: &[PreparedFrame<'_>],
    anchors: &[usize],
    start: usize,
    global_start: usize,
) -> io::Result<Option<OffsetProposal>> {
    let mut best: Option<OffsetProposal> = None;
    for &index in anchors {
        let Some(anchor) = compare_prepared(&left[index], &right[start + index])?.result else {
            continue;
        };
        let mut passing = 0;
        let mut sum = 0.0;
        for (q, t) in query.iter().zip(&page[start..start + query.len()]) {
            let check = verify_similarity(q.frame, t.frame, anchor.geometry.transform)?;
            if check.accepted {
                passing += 1;
                sum += check.correlation.unwrap_or(0.0);
            }
        }
        if passing * 2 < query.len() {
            continue;
        }
        let candidate = OffsetProposal {
            target_start_index: global_start,
            approximate_offset_seconds: page[start].seconds - query[0].seconds,
            passing_frames: passing,
            mean_passing_correlation: sum / passing as f64,
            anchor,
        };
        if best
            .as_ref()
            .is_none_or(|old| proposal_order(&candidate, old).is_lt())
        {
            best = Some(candidate);
        }
    }
    Ok(best)
}

/// A diagnostic does not alter selection or promote an audited offset.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetAudit {
    pub target_start_index: usize,
    pub selected_by_index: bool,
    /// One-based page-local descriptor rank; None when ranking was bypassed.
    pub page_rank: Option<usize>,
    pub coarse_rank: Option<usize>,
    pub selected_by_profile: bool,
    pub proposal: Option<OffsetProposal>,
}

/// Inspect up to nine known scheduled starts using exactly the same page
/// boundaries, index budget and geometry gates as ordinary retrieval.
/// An unselected start is evaluated for diagnosis only.
pub fn audit_sampled_offsets(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    per_page: usize,
    starts: &[usize],
) -> io::Result<Vec<OffsetAudit>> {
    audit_sampled_offsets_with_profile(query, target, per_page, starts, OffsetRetrieval::Descriptor)
}

pub fn audit_sampled_offsets_with_profile(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    per_page: usize,
    starts: &[usize],
    profile: OffsetRetrieval,
) -> io::Result<Vec<OffsetAudit>> {
    if !(5..=MAX_ALIGNED_PAIRS).contains(&query.len())
        || target.len() > MAX_PAGED_TARGET_SAMPLES
        || !(1..=MAX_TARGET_SAMPLES).contains(&per_page)
        || starts.len() > 9
        || starts
            .iter()
            .any(|&i| i >= target.len().saturating_sub(query.len() - 1))
    {
        return Err(io::Error::other("invalid offset audit request"));
    }
    validate(query)?;
    validate(target)?;
    let left: Vec<_> = query.iter().map(|s| PreparedFrame::new(s.frame)).collect();
    let anchors = [query.len() / 2, 0, query.len() - 1];
    let mut result = Vec::new();
    for (begin, end) in pages(query.len(), target.len()) {
        let eligible_end = end - query.len() + 1;
        let watched: Vec<_> = starts
            .iter()
            .copied()
            .filter(|&i| i >= begin && i < eligible_end)
            .collect();
        if watched.is_empty() {
            continue;
        }
        let page = &target[begin..end];
        let right: Vec<_> = page.iter().map(|s| PreparedFrame::new(s.frame)).collect();
        let ranked = rank_starts(&left, &right, &anchors, per_page);
        let coarse =
            if profile == OffsetRetrieval::Hybrid && per_page <= page.len() - query.len() {
                rank_coarse_starts(query, page, [0, query.len() / 2, query.len() - 1])
            } else {
                Vec::new()
            };
        for i in watched {
            let coarse_rank = coarse
                .iter()
                .position(|&start| start == i - begin)
                .map(|r| r + 1);
            let selected_by_index = ranked.starts.contains(&(i - begin));
            result.push(OffsetAudit {
                target_start_index: i,
                selected_by_index,
                coarse_rank,
                selected_by_profile: selected_by_index
                    || coarse_rank.is_some_and(|rank| rank <= per_page),
                page_rank: ranked.ranks.as_ref().map(|ranks| ranks[i - begin]),
                proposal: evaluate_offset(query, page, &left, &right, &anchors, i - begin, i)?,
            });
        }
    }
    result.sort_by_key(|a| a.target_start_index);
    Ok(result)
}

fn proposal_order(a: &OffsetProposal, b: &OffsetProposal) -> std::cmp::Ordering {
    b.passing_frames
        .cmp(&a.passing_frames)
        .then(
            b.mean_passing_correlation
                .total_cmp(&a.mean_passing_correlation),
        )
        .then(a.target_start_index.cmp(&b.target_start_index))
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
