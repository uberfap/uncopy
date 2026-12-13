//! Bounded automatic geometry proposals for local native PTS refinement.
use super::{
    comparison::{FrameMatch, diagnose_frames},
    correspondence::Similarity,
    timestamps::{SimilarityRefinement, TimestampedFrame, refine_native_similarity},
};
use std::io;

const ANCHOR_LIMIT: usize = 9;
const MODEL_LIMIT: usize = 8;
const IDENTITY: Similarity = Similarity {
    a: 1.0,
    b: 0.0,
    tx: 0.0,
    ty: 0.0,
};

#[derive(Clone, Debug, PartialEq)]
pub struct AutoNativeMatch {
    pub model: Similarity,
    /// None denotes the independent identity hypothesis.
    pub anchor: Option<FrameMatch>,
    pub strict_passing_alignments: usize,
    pub refinement: SimilarityRefinement,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AutoNativeReport {
    pub eligible_anchor_pairs: usize,
    pub compared_anchor_pairs: usize,
    pub pixel_passing_proposals: usize,
    pub similar_proposals_skipped: usize,
    pub budget_proposals_skipped: usize,
    pub tested_models: usize,
    pub strict_passing_models: usize,
    pub best: Option<AutoNativeMatch>,
}

fn similar_model(a: Similarity, b: Similarity, width: usize, height: usize) -> bool {
    [0.0, (width - 1) as f64].into_iter().all(|x| {
        [0.0, (height - 1) as f64].into_iter().all(|y| {
            let (ax, ay) = a.map(x, y);
            let (bx, by) = b.map(x, y);
            (ax - bx).hypot(ay - by) <= 0.25
        })
    })
}

fn consider(
    report: &mut AutoNativeReport,
    query: &[TimestampedFrame],
    target: &[TimestampedFrame],
    approximate_offset: f64,
    model: Similarity,
    anchor: Option<FrameMatch>,
) -> io::Result<()> {
    let result = refine_native_similarity(query, target, approximate_offset, model)?;
    report.tested_models += 1;
    if let Some(refinement) = result.best {
        report.strict_passing_models += 1;
        let candidate = AutoNativeMatch {
            model,
            anchor,
            strict_passing_alignments: result.strict_passing_alignments,
            refinement,
        };
        let better = report.best.as_ref().is_none_or(|best| {
            candidate.refinement.mean_pixel_correlation > best.refinement.mean_pixel_correlation
                || (candidate.refinement.mean_pixel_correlation
                    == best.refinement.mean_pixel_correlation
                    && candidate.refinement.max_time_error_seconds
                        < best.refinement.max_time_error_seconds)
        });
        if better {
            report.best = Some(candidate);
        }
    }
    Ok(())
}

/// Try identity and up to eight distinct feature-derived geometries. Use
/// three query anchors and at most nine native target samples nearest each
/// approximate anchor time within 125 ms. Both descriptor profiles propose
/// models; passing anchor proposals are ordered by pixel correlation, then
/// inlier count. Models within 0.25 raster pixels at all four corners of an
/// already tested model are skipped. These are explicit heuristic budgets:
/// a miss is inconclusive, and multiple passing models/assignments need
/// not identify a unique alignment. No global offset or rate search.
pub fn refine_native_auto(
    query: &[TimestampedFrame],
    target: &[TimestampedFrame],
    approximate_offset: f64,
) -> io::Result<AutoNativeReport> {
    let mut report = AutoNativeReport::default();
    // The identity refinement also validates the input contract.
    consider(
        &mut report,
        query,
        target,
        approximate_offset,
        IDENTITY,
        None,
    )?;

    let mut proposals = Vec::new();
    for index in [query.len() / 2, 0, query.len() - 1] {
        let q = &query[index];
        let expected = q.seconds() + approximate_offset;
        let mut candidates: Vec<_> = target
            .iter()
            .enumerate()
            .filter_map(|(j, t)| {
                let error = (t.seconds() - expected).abs();
                (error <= 0.125).then_some((j, error))
            })
            .collect();
        report.eligible_anchor_pairs += candidates.len();
        candidates.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        for (j, _) in candidates.into_iter().take(ANCHOR_LIMIT) {
            report.compared_anchor_pairs += 1;
            for diagnostic in diagnose_frames(&q.frame, &target[j].frame)? {
                if let (Some(geometry), Some(pixels)) = (diagnostic.geometry, diagnostic.pixels)
                    && pixels.accepted
                {
                    proposals.push(FrameMatch {
                        profile: diagnostic.profile,
                        geometry,
                        pixels,
                    });
                }
            }
        }
    }
    report.pixel_passing_proposals = proposals.len();
    proposals.sort_by(|a, b| {
        b.pixels
            .correlation
            .unwrap_or(0.0)
            .total_cmp(&a.pixels.correlation.unwrap_or(0.0))
            .then(b.geometry.inliers.len().cmp(&a.geometry.inliers.len()))
    });
    let mut tested = vec![IDENTITY];
    for anchor in proposals {
        let model = anchor.geometry.transform;
        if tested
            .iter()
            .any(|&old| similar_model(model, old, query[0].frame.width(), query[0].frame.height()))
        {
            report.similar_proposals_skipped += 1;
            continue;
        }
        if tested.len() > MODEL_LIMIT {
            report.budget_proposals_skipped += 1;
            continue;
        }
        tested.push(model);
        consider(
            &mut report,
            query,
            target,
            approximate_offset,
            model,
            Some(anchor),
        )?;
    }
    Ok(report)
}
