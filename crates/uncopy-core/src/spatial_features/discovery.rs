//! Bounded normal-rate containment search on already sampled rasters.
//! This is an experimental pairwise window search, not a library index.
use super::{
    SpatialFrame,
    comparison::{FrameMatch, PreparedFrame, compare_prepared},
    temporal::{AlignedPair, MAX_ALIGNED_PAIRS, SequenceCheck, verify_aligned_sequence},
};
use std::io;

pub const MAX_TARGET_SAMPLES: usize = 256;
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
    pub sequence: SequenceCheck,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExcerptSearch {
    pub candidate_offsets: usize,
    pub anchor_comparisons: usize,
    pub frame_proposals: usize,
    pub verified_sequences: usize,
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
    let mut report = ExcerptSearch::default();
    if target.len() < query.len() {
        return Ok(report);
    }
    let left: Vec<_> = query.iter().map(|s| PreparedFrame::new(s.frame)).collect();
    let right: Vec<_> = target.iter().map(|s| PreparedFrame::new(s.frame)).collect();
    let anchors = [query.len() / 2, 0, query.len() - 1];
    for start in 0..=target.len() - query.len() {
        report.candidate_offsets += 1;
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
            if sequence.accepted {
                report.matches.push(SampledExcerpt {
                    target_start_index: start,
                    query_start_seconds: query[0].seconds,
                    query_last_sample_seconds: query[query.len() - 1].seconds,
                    target_start_seconds: window[0].seconds,
                    target_last_sample_seconds: window[window.len() - 1].seconds,
                    anchor_index,
                    anchor,
                    sequence,
                });
                break;
            }
        }
    }
    Ok(report)
}
