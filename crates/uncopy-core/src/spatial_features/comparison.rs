//! A bounded two-profile frame-pair cascade. Not a video interval matcher.
use super::{
    SpatialFrame,
    correspondence::{GeometryProposal, correspond, estimate_similarity},
    extract_oriented_spatial_features, extract_spatial_features,
    verification::{PixelCheck, verify_similarity},
};
use std::io;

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

/// Test the cheaper upright descriptors first. If geometry is absent or
/// fails pixel checks, try gradient-oriented extraction once. Stop only
/// after a passing pixel check. No exhaustive library search is performed.
pub fn compare_frames(left: &SpatialFrame, right: &SpatialFrame) -> io::Result<FrameComparison> {
    for (index, profile) in [FrameProfile::Upright, FrameProfile::GradientOriented]
        .into_iter()
        .enumerate()
    {
        let extract = match profile {
            FrameProfile::Upright => extract_spatial_features,
            FrameProfile::GradientOriented => extract_oriented_spatial_features,
        };
        let a = extract(left);
        let b = extract(right);
        let matches = correspond(&a, &b)?;
        let Some(geometry) = estimate_similarity(&a, &b, &matches)? else {
            continue;
        };
        let pixels = verify_similarity(left, right, geometry.transform)?;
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
