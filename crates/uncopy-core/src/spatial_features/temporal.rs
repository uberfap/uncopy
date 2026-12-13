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
    let contradictory = transitions
        .iter()
        .filter(|t| t.contradictory)
        .count();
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
