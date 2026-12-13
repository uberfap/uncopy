//! A bounded two-profile frame-pair cascade. Not a video interval matcher.
use super::{
    SpatialFeature, SpatialFrame,
    correspondence::{
        GeometryObservation, GeometryProposal, correspond, estimate_shared_similarity,
        estimate_similarity,
    },
    extract_oriented_spatial_features, extract_spatial_features,
    verification::{PixelCheck, verify_similarity},
};
use std::{cell::OnceCell, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameProfile {
    Upright,
    GradientOriented,
}

/// Retain the winning proposal and pixel diagnostics; a successful frame
/// match must still be corroborated across independent video timestamps.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameMatch {
    pub profile: FrameProfile,
    pub geometry: GeometryProposal,
    pub pixels: PixelCheck,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FrameComparison {
    pub attempts: usize,
    pub result: Option<FrameMatch>,
}

// Prepared descriptors remain private to bounded frame and window searches.
// A rejected upright comparison does not repeatedly extract the same
// oriented features when a later offset references the same sample.
pub(super) struct PreparedFrame<'a> {
    frame: &'a SpatialFrame,
    upright: OnceCell<Vec<SpatialFeature>>,
    oriented: OnceCell<Vec<SpatialFeature>>,
}

impl<'a> PreparedFrame<'a> {
    pub(super) fn new(frame: &'a SpatialFrame) -> Self {
        Self {
            frame,
            upright: OnceCell::new(),
            oriented: OnceCell::new(),
        }
    }

    pub(super) fn features(&self, profile: FrameProfile) -> &[SpatialFeature] {
        match profile {
            FrameProfile::Upright => self
                .upright
                .get_or_init(|| extract_spatial_features(self.frame)),
            FrameProfile::GradientOriented => self
                .oriented
                .get_or_init(|| extract_oriented_spatial_features(self.frame)),
        }
    }
}

/// Test the cheaper upright descriptors first. If geometry is absent or
/// fails pixel checks, try gradient-oriented extraction once. Stop only
/// after a passing pixel check. No exhaustive library search is performed.
pub fn compare_frames(left: &SpatialFrame, right: &SpatialFrame) -> io::Result<FrameComparison> {
    compare_prepared(&PreparedFrame::new(left), &PreparedFrame::new(right))
}

pub(super) fn compare_prepared(
    left: &PreparedFrame<'_>,
    right: &PreparedFrame<'_>,
) -> io::Result<FrameComparison> {
    for (index, profile) in [FrameProfile::Upright, FrameProfile::GradientOriented]
        .into_iter()
        .enumerate()
    {
        let a = left.features(profile);
        let b = right.features(profile);
        let matches = correspond(a, b)?;
        let Some(geometry) = estimate_similarity(a, b, &matches)? else {
            continue;
        };
        let pixels = verify_similarity(left.frame, right.frame, geometry.transform)?;
        if pixels.accepted {
            return Ok(FrameComparison {
                attempts: index + 1,
                result: Some(FrameMatch {
                    profile,
                    geometry,
                    pixels,
                }),
            });
        }
    }
    Ok(FrameComparison {
        attempts: 2,
        result: None,
    })
}

/// Independent diagnostic for one extraction profile. A geometry is only
/// a proposal; a pixel check may reject it. No thresholds are changed.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameDiagnostic {
    pub profile: FrameProfile,
    pub left_features: usize,
    pub right_features: usize,
    pub correspondences: usize,
    pub geometry: Option<GeometryProposal>,
    pub pixels: Option<PixelCheck>,
}

/// Examine both profiles even when the first passes. Intended for bounded
/// failure analysis, not library-wide retrieval or production evidence.
pub fn diagnose_frames(
    left: &SpatialFrame,
    right: &SpatialFrame,
) -> io::Result<Vec<FrameDiagnostic>> {
    let left = PreparedFrame::new(left);
    let right = PreparedFrame::new(right);
    let mut result = Vec::with_capacity(2);
    for profile in [FrameProfile::Upright, FrameProfile::GradientOriented] {
        let a = left.features(profile);
        let b = right.features(profile);
        let matches = correspond(a, b)?;
        let geometry = estimate_similarity(a, b, &matches)?;
        let pixels = geometry
            .as_ref()
            .map(|g| verify_similarity(left.frame, right.frame, g.transform))
            .transpose()?;
        result.push(FrameDiagnostic {
            profile,
            left_features: a.len(),
            right_features: b.len(),
            correspondences: matches.len(),
            geometry,
            pixels,
        });
    }
    Ok(result)
}

/// Build common geometry from distinct, already hypothesized frame pairs.
/// Each profile is pooled independently; at most 64 best mutual matches
/// per pair enter the bounded estimator. No pixel or timestamp acceptance
/// is implied. Callers must verify the model against the complete sequence.
pub fn propose_shared_frames(
    pairs: &[(&SpatialFrame, &SpatialFrame)],
) -> io::Result<Vec<(FrameProfile, GeometryProposal)>> {
    if !(2..=3).contains(&pairs.len())
        || pairs.iter().any(|(left, right)| {
            left.width() != pairs[0].0.width()
                || left.height() != pairs[0].0.height()
                || right.width() != pairs[0].1.width()
                || right.height() != pairs[0].1.height()
        })
    {
        return Err(io::Error::other("inconsistent pooled raster dimensions"));
    }
    let prepared: Vec<_> = pairs
        .iter()
        .map(|(left, right)| (PreparedFrame::new(left), PreparedFrame::new(right)))
        .collect();
    let mut result = Vec::new();
    for profile in [FrameProfile::Upright, FrameProfile::GradientOriented] {
        let mut matches = Vec::new();
        for (left, right) in &prepared {
            let mut local = correspond(left.features(profile), right.features(profile))?;
            local.sort_by_key(|m| (m.distance, m.left, m.right));
            local.truncate(64);
            matches.push(local);
        }
        let observations: Vec<_> = prepared
            .iter()
            .zip(&matches)
            .map(|((left, right), matches)| GeometryObservation {
                left: left.features(profile),
                right: right.features(profile),
                matches,
            })
            .collect();
        if let Some(model) = estimate_shared_similarity(&observations)? {
            result.push((profile, model));
        }
    }
    Ok(result)
}
