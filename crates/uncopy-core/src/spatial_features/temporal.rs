//! Corroborate a fixed spatial proposal over caller-aligned samples.
//! This is not a temporal search, timestamp decoder, or interval detector.
use super::{
    SpatialFrame,
    correspondence::Similarity,
    verification::{MotionCheck, PixelCheck, verify_motion, verify_similarity},
};
use std::io;

pub const MAX_ALIGNED_PAIRS: usize = 32;

/// Times are caller-supplied sample times, not necessarily measured PTS.
/// Left-to-right time offset is expected to remain constant.
#[derive(Clone, Copy, Debug)]
pub struct AlignedPair<'a> {
    pub left_seconds: f64,
    pub right_seconds: f64,
    pub left: &'a SpatialFrame,
    pub right: &'a SpatialFrame,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SequenceCheck {
    pub offset_seconds: f64,
    pub sampled_span_seconds: f64,
    pub frames: Vec<PixelCheck>,
    pub transitions: Vec<MotionCheck>,
    pub agreeing_transitions: usize,
    pub contradictory_transitions: usize,
    pub accepted: bool,
}

/// Require 5–32 aligned pairs, at least one second of sampled span,
/// gaps no larger than one second, and offset drift <= 125 ms.
/// The same supplied geometry must pass every frame's pixel check.
/// At least two informative transitions and half of all transitions
/// must show consistent spatially distributed luminance changes, with
/// no contradictory informative transitions. Consistent but spatially limited
/// changes are neutral and do not count as positive support. Frozen sequences are not
/// accepted. Rejection means insufficient support, not proof of difference.
pub fn verify_aligned_sequence(
    pairs: &[AlignedPair<'_>],
    model: Similarity,
) -> io::Result<SequenceCheck> {
    if !(5..=MAX_ALIGNED_PAIRS).contains(&pairs.len()) {
        return Err(io::Error::other("invalid aligned pair count"));
    }
    let first = pairs[0];
    let last = pairs[pairs.len() - 1];
    let offset = first.right_seconds - first.left_seconds;
    let dimensions = |f: &SpatialFrame| (f.width(), f.height());
    for pair in pairs {
        if !pair.left_seconds.is_finite()
            || !pair.right_seconds.is_finite()
            || pair.left_seconds < 0.0
            || pair.right_seconds < 0.0
            || !offset.is_finite()
            || (pair.right_seconds - pair.left_seconds - offset).abs() > 0.125
            || dimensions(pair.left) != dimensions(first.left)
            || dimensions(pair.right) != dimensions(first.right)
        {
            return Err(io::Error::other("invalid aligned sample sequence"));
        }
    }
    for adjacent in pairs.windows(2) {
        let dl = adjacent[1].left_seconds - adjacent[0].left_seconds;
        let dr = adjacent[1].right_seconds - adjacent[0].right_seconds;
        if !(dl > 0.0 && dl <= 1.0 && dr > 0.0 && dr <= 1.0) {
            return Err(io::Error::other("invalid aligned sample gap"));
        }
    }
    let span = last.left_seconds - first.left_seconds;
    if span < 1.0 || last.right_seconds - first.right_seconds < 1.0 {
        return Err(io::Error::other("insufficient aligned sample span"));
    }
    let frames = pairs
        .iter()
        .map(|pair| verify_similarity(pair.left, pair.right, model))
        .collect::<io::Result<Vec<_>>>()?;
    let transitions = pairs
        .windows(2)
        .map(|w| verify_motion(w[0].left, w[1].left, w[0].right, w[1].right, model))
        .collect::<io::Result<Vec<_>>>()?;
    let agreeing = transitions.iter().filter(|t| t.accepted).count();
    let contradictory = transitions.iter().filter(|t| t.contradictory).count();
    let accepted = frames.iter().all(|f| f.accepted)
        && agreeing >= 2
        && agreeing * 2 >= transitions.len()
        && contradictory == 0;
    Ok(SequenceCheck {
        offset_seconds: offset,
        sampled_span_seconds: span,
        frames,
        transitions,
        agreeing_transitions: agreeing,
        contradictory_transitions: contradictory,
        accepted,
    })
}

/// Diagnostic motion support at multiple baselines on a regular 4 Hz grid.
/// Longer frame differences can be less sensitive to sampling-phase errors
/// than consecutive differences. Overlapping differences are not independent.
#[derive(Clone, Debug, PartialEq)]
pub struct MotionLag {
    pub lag_samples: usize,
    pub checks: Vec<MotionCheck>,
}

impl MotionLag {
    pub fn agreeing(&self) -> usize {
        self.checks.iter().filter(|check| check.accepted).count()
    }

    pub fn contradictory(&self) -> usize {
        self.checks
            .iter()
            .filter(|check| check.contradictory)
            .count()
    }
}

/// A separately reported research hypothesis, not a discovery verdict.
/// Retain the strict sequence check and require stronger corroboration at
/// both longer baselines before considering limited adjacent disagreement.
#[derive(Clone, Debug, PartialEq)]
pub struct MultiLagDiagnostic {
    pub strict: SequenceCheck,
    pub lags: Vec<MotionLag>,
    pub corroborated: bool,
}

/// Compare all available 250, 500 and 1000 ms endpoint differences.
/// The experimental flag requires at least 12 samples, every frame passing
/// spatial verification, half of adjacent transitions agreeing, at most
/// one third contradicting, and at least three quarters agreement at each
/// longer baseline. These uncalibrated gates must not replace the strict
/// discovery verdict until natural-video positive and negative validation.
pub fn diagnose_motion_lags(
    pairs: &[AlignedPair<'_>],
    model: Similarity,
) -> io::Result<MultiLagDiagnostic> {
    let strict = verify_aligned_sequence(pairs, model)?;
    for adjacent in pairs.windows(2) {
        let dl = adjacent[1].left_seconds - adjacent[0].left_seconds;
        let dr = adjacent[1].right_seconds - adjacent[0].right_seconds;
        if (dl - 0.25).abs() > 0.001 || (dr - 0.25).abs() > 0.001 {
            return Err(io::Error::other(
                "motion lag diagnostics require a 4 Hz grid",
            ));
        }
    }
    motion_lags_from_strict(pairs, model, strict)
}

pub(super) fn eligible_for_multilag(strict: &SequenceCheck) -> bool {
    strict.frames.len() >= 12
        && strict.frames.iter().all(|f| f.accepted)
        && strict.agreeing_transitions * 2 >= strict.transitions.len()
        && strict.contradictory_transitions * 3 <= strict.transitions.len()
}

// The caller has already checked the regular sample grid and strict
// verification contract. Reuse the expensive pixel and adjacent checks.
pub(super) fn motion_lags_from_strict(
    pairs: &[AlignedPair<'_>],
    model: Similarity,
    strict: SequenceCheck,
) -> io::Result<MultiLagDiagnostic> {
    let mut lags = vec![MotionLag {
        lag_samples: 1,
        checks: strict.transitions.clone(),
    }];
    for lag in [2, 4] {
        let checks = pairs
            .iter()
            .zip(pairs.iter().skip(lag))
            .map(|(a, b)| verify_motion(a.left, b.left, a.right, b.right, model))
            .collect::<io::Result<Vec<_>>>()?;
        lags.push(MotionLag {
            lag_samples: lag,
            checks,
        });
    }
    let corroborated = eligible_for_multilag(&strict)
        && lags[1..]
            .iter()
            .all(|lag| lag.agreeing() * 4 >= lag.checks.len() * 3);
    Ok(MultiLagDiagnostic {
        strict,
        lags,
        corroborated,
    })
}
