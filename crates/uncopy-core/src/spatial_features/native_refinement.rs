//! Bounded automatic geometry proposals for local native PTS refinement.
use super::{
    comparison::{FrameMatch, diagnose_frames, propose_shared_frames},
    correspondence::Similarity,
    dense_geometry::propose_dense,
    timestamps::{
        SimilarityRefinement, SimilarityRefinementReport, TimestampedFrame,
        refine_native_similarity,
    },
    verification::verify_similarity,
};
use std::io;

const ANCHOR_LIMIT: usize = 9;
const MODEL_LIMIT: usize = 8;
const POLISH_LIMIT: usize = 4;
const IDENTITY: Similarity = Similarity {
    a: 1.0,
    b: 0.0,
    tx: 0.0,
    ty: 0.0,
};

#[derive(Clone, Debug, PartialEq)]
pub struct AutoNativeMatch {
    pub model: Similarity,
    /// Original feature proposal, not necessarily the polished model.
    /// None denotes identity or a fallback without a single feature anchor.
    pub anchor: Option<FrameMatch>,
    pub strict_passing_alignments: usize,
    pub refinement: SimilarityRefinement,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelDiagnostic {
    pub model: Similarity,
    pub report: SimilarityRefinementReport,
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
    pub consensus_candidates: usize,
    pub polished_models: usize,
    pub dense_anchor_pairs: usize,
    pub dense_coarse_evaluations: usize,
    pub dense_refinement_evaluations: usize,
    pub dense_tested_models: usize,
    pub pooled_proposals: usize,
    pub pooled_tested_models: usize,
    pub models: Vec<ModelDiagnostic>,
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
    if let Some(refinement) = result.best.clone() {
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
    report.models.push(ModelDiagnostic {
        model,
        report: result,
    });
    Ok(())
}

type AnchorPairs = Vec<(usize, usize)>;
type AnchorConsensus = (f64, AnchorPairs);

// Proposal-only score: choose the best pixel-passing native frame at each
// anchor. Independent choices are deliberately NOT used as sequence evidence.
// Full verification below still requires one common offset and strict motion.
fn anchor_consensus(
    query: &[TimestampedFrame],
    target: &[TimestampedFrame],
    anchors: &[(usize, Vec<usize>)],
    model: Similarity,
) -> io::Result<Option<AnchorConsensus>> {
    let mut pairs = Vec::new();
    let mut sum = 0.0;
    for (i, candidates) in anchors {
        let mut best: Option<(usize, f64)> = None;
        for &j in candidates {
            let pixels = verify_similarity(&query[*i].frame, &target[j].frame, model)?;
            if pixels.accepted
                && let Some(correlation) = pixels.correlation
                && best.is_none_or(|(_, score)| correlation > score)
            {
                best = Some((j, correlation));
            }
        }
        let Some((j, correlation)) = best else {
            return Ok(None);
        };
        sum += correlation;
        pairs.push((*i, j));
    }
    Ok(Some((sum / anchors.len() as f64, pairs)))
}

fn fixed_score(
    query: &[TimestampedFrame],
    target: &[TimestampedFrame],
    pairs: &[(usize, usize)],
    model: Similarity,
) -> io::Result<Option<f64>> {
    if !(0.25..=4.0).contains(&model.scale()) {
        return Ok(None);
    }
    let mut sum = 0.0;
    for &(i, j) in pairs {
        let check = verify_similarity(&query[i].frame, &target[j].frame, model)?;
        if !check.accepted {
            return Ok(None);
        }
        sum += check.correlation.unwrap_or(0.0);
    }
    Ok(Some(sum / pairs.len() as f64))
}

// Coordinate descent in center-relative raster coordinates. Changing scale
// or angle about the center reduces coupling to translation. Fixed anchor
// pairs prevent chasing unrelated frames during optimization.
fn polish_model(
    query: &[TimestampedFrame],
    target: &[TimestampedFrame],
    pairs: &[(usize, usize)],
    mut model: Similarity,
    mut score: f64,
) -> io::Result<Similarity> {
    let width = query[0].frame.width();
    let height = query[0].frame.height();
    let (cx, cy) = ((width - 1) as f64 / 2.0, (height - 1) as f64 / 2.0);
    let extent = width.max(height) as f64;
    for step in [1.0, 0.5, 0.25, 0.125] {
        for _ in 0..2 {
            for axis in 0..4 {
                let origin = model;
                for direction in [-1.0, 1.0] {
                    let delta = direction * step;
                    let mut candidate = origin;
                    match axis {
                        0 => candidate.tx += delta,
                        1 => candidate.ty += delta,
                        2 => {
                            let da = 2.0 * delta / extent;
                            candidate.a += da;
                            candidate.tx -= da * cx;
                            candidate.ty -= da * cy;
                        }
                        _ => {
                            let db = 2.0 * delta / extent;
                            candidate.b += db;
                            candidate.tx += db * cy;
                            candidate.ty -= db * cx;
                        }
                    }
                    if let Some(value) = fixed_score(query, target, pairs, candidate)?
                        && value > score
                    {
                        model = candidate;
                        score = value;
                    }
                }
            }
        }
    }
    Ok(model)
}

/// Try identity and up to eight distinct feature-derived geometries. Use
/// three query anchors and at most nine native target samples nearest each
/// approximate anchor time within 125 ms. Both descriptor profiles propose
/// models; passing anchor proposals are ordered by pixel correlation, then
/// inlier count. Models within 0.25 raster pixels at all four corners of an
/// already tested model are skipped. These are explicit heuristic budgets:
/// a miss is inconclusive, and multiple passing models/assignments need
/// not identify a unique alignment. If the initial search fails, rank all
/// proposals by three-anchor pixel consensus and polish up to four models
/// before another strict temporal check. No global offset or rate search.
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
    let mut anchor_windows = Vec::new();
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
        let selected: Vec<_> = candidates
            .into_iter()
            .take(ANCHOR_LIMIT)
            .map(|(j, _)| j)
            .collect();
        for &j in &selected {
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
        anchor_windows.push((index, selected));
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
    for anchor in &proposals {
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
            Some(anchor.clone()),
        )?;
    }
    if report.best.is_none() {
        let mut consensus = Vec::new();
        for anchor in proposals {
            let model = anchor.geometry.transform;
            if let Some((score, pairs)) = anchor_consensus(query, target, &anchor_windows, model)? {
                consensus.push((score, pairs, anchor));
            }
        }
        report.consensus_candidates = consensus.len();
        consensus.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut seeds = Vec::new();
        for (score, pairs, anchor) in consensus {
            let model = anchor.geometry.transform;
            if seeds.iter().any(|&old| {
                similar_model(model, old, query[0].frame.width(), query[0].frame.height())
            }) {
                continue;
            }
            if seeds.len() == POLISH_LIMIT {
                break;
            }
            seeds.push(model);
            let polished = polish_model(query, target, &pairs, model, score)?;
            report.polished_models += 1;
            // Keep the original anchor proposal as provenance, not as the
            // final model. Never relax the full sequence's acceptance gates.
            consider(
                &mut report,
                query,
                target,
                approximate_offset,
                polished,
                Some(anchor),
            )?;
        }
    }
    Ok(report)
}

/// Opt-in fallback after the original automatic refinement fails. Search
/// at most one nearest native frame per query anchor, retain proposals
/// corroborated by all three anchors, then run the unchanged strict native
/// alignment and temporal checks. No independent direct-registration score
/// can accept a video match. The original successful result is untouched.
pub fn refine_native_auto_with_dense(
    query: &[TimestampedFrame],
    target: &[TimestampedFrame],
    approximate_offset: f64,
) -> io::Result<AutoNativeReport> {
    let mut report = refine_native_auto(query, target, approximate_offset)?;
    if report.best.is_some() {
        return Ok(report);
    }
    let anchors = fallback_anchors(query, target, approximate_offset);
    if anchors.is_empty() {
        return Ok(report);
    }
    let mut models = Vec::new();
    for (i, candidates) in &anchors {
        let proposals = propose_dense(&query[*i].frame, &target[candidates[0]].frame);
        report.dense_anchor_pairs += 1;
        report.dense_coarse_evaluations += proposals.coarse_evaluations;
        report.dense_refinement_evaluations += proposals.refinement_evaluations;
        for proposal in proposals.proposals {
            if let Some((score, pairs)) = anchor_consensus(query, target, &anchors, proposal.model)?
            {
                models.push((proposal.model, score, pairs));
            }
        }
    }
    models.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut tested = Vec::new();
    let (width, height) = (query[0].frame.width(), query[0].frame.height());
    for (model, score, pairs) in models {
        if tested.len() >= POLISH_LIMIT {
            break;
        }
        if tested
            .iter()
            .any(|&old| similar_model(old, model, width, height))
        {
            continue;
        }
        tested.push(model);
        let model = polish_model(query, target, &pairs, model, score)?;
        report.dense_tested_models += 1;
        consider(&mut report, query, target, approximate_offset, model, None)?;
    }
    Ok(report)
}

fn fallback_anchors(
    query: &[TimestampedFrame],
    target: &[TimestampedFrame],
    approximate_offset: f64,
) -> Vec<(usize, Vec<usize>)> {
    let mut anchors = Vec::new();
    for index in [query.len() / 2, 0, query.len() - 1] {
        let expected = query[index].seconds() + approximate_offset;
        let mut candidates: Vec<_> = target
            .iter()
            .enumerate()
            .filter_map(|(j, frame)| {
                let error = (frame.seconds() - expected).abs();
                (error <= 0.125).then_some((j, error))
            })
            .collect();
        candidates.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        let selected: Vec<_> = candidates
            .into_iter()
            .take(ANCHOR_LIMIT)
            .map(|(j, _)| j)
            .collect();
        if selected.is_empty() {
            return Vec::new();
        }
        anchors.push((index, selected));
    }
    anchors
}

/// An independent alternative fallback that pools weak mutual descriptor
/// matches at the three nearest anchor pairs. It requires a shared model
/// and unchanged strict sequence verification. No dense registration search
/// is performed, so its recovery and cost can be measured independently.
pub fn refine_native_auto_with_pool(
    query: &[TimestampedFrame],
    target: &[TimestampedFrame],
    approximate_offset: f64,
) -> io::Result<AutoNativeReport> {
    let mut report = refine_native_auto(query, target, approximate_offset)?;
    if report.best.is_some() {
        return Ok(report);
    }
    let anchors = fallback_anchors(query, target, approximate_offset);
    if anchors.is_empty() {
        return Ok(report);
    }
    let pairs: Vec<_> = anchors
        .iter()
        .map(|(i, candidates)| (&query[*i].frame, &target[candidates[0]].frame))
        .collect();
    if pairs.iter().any(|(left, right)| {
        left.width() != pairs[0].0.width()
            || left.height() != pairs[0].0.height()
            || right.width() != pairs[0].1.width()
            || right.height() != pairs[0].1.height()
    }) {
        return Ok(report);
    }
    let proposals = propose_shared_frames(&pairs)?;
    report.pooled_proposals = proposals.len();
    let mut models = Vec::new();
    for (_, proposal) in proposals {
        if let Some((score, pairs)) = anchor_consensus(query, target, &anchors, proposal.transform)?
        {
            models.push((proposal.transform, score, pairs));
        }
    }
    models.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut tested = Vec::new();
    let (width, height) = (query[0].frame.width(), query[0].frame.height());
    for (model, score, pairs) in models {
        if tested
            .iter()
            .any(|&old| similar_model(old, model, width, height))
        {
            continue;
        }
        tested.push(model);
        let model = polish_model(query, target, &pairs, model, score)?;
        report.pooled_tested_models += 1;
        consider(&mut report, query, target, approximate_offset, model, None)?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial_features::{SpatialFrame, verification::bilinear};

    fn smooth_texture(seed: u32) -> SpatialFrame {
        let mut state = seed;
        let grid: Vec<_> = (0..17 * 17)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect();
        let grid = SpatialFrame::new(17, 17, grid).unwrap();
        let mut pixels = Vec::new();
        for y in 0..96 {
            for x in 0..96 {
                pixels.push(
                    bilinear(&grid, x as f64 / 6.0, y as f64 / 6.0)
                        .unwrap()
                        .round() as u8,
                );
            }
        }
        SpatialFrame::new(96, 96, pixels).unwrap()
    }

    fn timestamped(pts: i64, frame: SpatialFrame) -> TimestampedFrame {
        TimestampedFrame {
            pts,
            time_base_num: 1,
            time_base_den: 1000,
            frame,
        }
    }

    #[test]
    fn polish_center_crop_improves_fixed_geometry_across_frames() {
        let truth = Similarity {
            a: 0.8,
            b: 0.0,
            tx: 9.5,
            ty: 9.5,
        };
        let mut query = Vec::new();
        let mut target = Vec::new();
        for i in 0..8 {
            let frame = smooth_texture(1000 + i as u32 * 99);
            let mut pixels = Vec::new();
            for y in 0..96 {
                for x in 0..96 {
                    let (u, v) = truth.map(x as f64, y as f64);
                    pixels.push(bilinear(&frame, u, v).unwrap().round() as u8);
                }
            }
            query.push(timestamped(
                i * 250,
                SpatialFrame::new(96, 96, pixels).unwrap(),
            ));
            target.push(timestamped(i * 250 + 10022, frame));
        }
        let seed = Similarity {
            a: 0.79,
            b: 0.006,
            tx: 10.4,
            ty: 9.0,
        };
        let anchors = vec![(0, 0), (4, 4), (7, 7)];
        let before = fixed_score(&query, &target, &anchors, seed)
            .unwrap()
            .unwrap();
        let model = polish_model(&query, &target, &anchors, seed, before).unwrap();
        let after = fixed_score(&query, &target, &anchors, model)
            .unwrap()
            .unwrap();
        assert!(after > before, "{before} -> {after}");
        assert!(similar_model(model, truth, 96, 96) || after > 0.99);
        let result = refine_native_similarity(&query, &target, 10.0, model).unwrap();
        assert!(result.best.is_some(), "{result:?}");
        let wrong = refine_native_similarity(&query, &target, 9.0, model).unwrap();
        assert!(wrong.best.is_none());
    }

    #[test]
    fn fallback_preserves_successful_baseline_and_rejects_reversed_motion() {
        let query: Vec<_> = (0..5)
            .map(|i| timestamped(i * 250, smooth_texture(900 + i as u32 * 71)))
            .collect();
        let target: Vec<_> = query
            .iter()
            .map(|frame| timestamped(frame.pts + 2000, frame.frame.clone()))
            .collect();
        let baseline = refine_native_auto(&query, &target, 2.0).unwrap();
        assert!(baseline.best.is_some());
        assert_eq!(
            baseline,
            refine_native_auto_with_dense(&query, &target, 2.0).unwrap()
        );
        assert_eq!(
            baseline,
            refine_native_auto_with_pool(&query, &target, 2.0).unwrap()
        );
        let reversed: Vec<_> = target
            .iter()
            .zip(target.iter().rev())
            .map(|(time, frame)| timestamped(time.pts, frame.frame.clone()))
            .collect();
        assert!(
            refine_native_auto_with_dense(&query, &reversed, 2.0)
                .unwrap()
                .best
                .is_none()
        );
        assert!(
            refine_native_auto_with_pool(&query, &reversed, 2.0)
                .unwrap()
                .best
                .is_none()
        );
    }
}
