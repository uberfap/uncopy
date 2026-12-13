# Alpha.6 research: higher-resolution spatial correspondence

Baseline: alpha.5 release commit `d623d4fe1dada2bbf3d4b0876b2cfc589e6b731d`.
This plan is not a claim of implemented functionality.

## Goal

Discover independently cropped, resized, translated and rotated portions of
recorded footage without requiring a predetermined inset scale. Return the
matched space/time regions and explicit geometric mapping, with corroboration
from independent frames. Do not equate spatial or acoustic matches with
whole-file replaceability.

## Implementation checkpoints

1. **Feature extraction and cache contract.** Prototype a separate, bounded
   higher-resolution decode path, preserving presentation timestamps, input
   aspect ratio and orientation conventions. Measure 64-, 96- and 128-pixel
   long-edge luminance frames, corner response, descriptor repeatability,
   decoder cost and memory. Do not replace or reinterpret existing visual
   fingerprints. Use separately versioned cache identity and validation
   before persisting new features.
2. **Correspondence retrieval.** Evaluate scale-aware local descriptors
   with frequency weighting, bounded postings and temporal support. Compare
   index/query work and recall with the alpha.5 16/8-file shard profiles.
   Avoid unbounded all-pairs feature comparisons.
3. **Geometry.** Establish translation and isotropic scale first, then
   similarity transforms with rotation; require spatially distributed
   inliers and consistent temporal correspondence. Fit affine models only
   after the simpler models are validated. Keep proposal and verification
   evidence distinct; verify against independent image regions and times.
4. **Robustness and performance.** Add deterministic generated fixtures for
   noncanonical scales, independent crops, short intervals, combined
   transformations, repetitive content and frozen/shared-patch controls.
   Measure cold/warm cache parity, worker determinism, memory and retrieval
   limits. Record known misses rather than silently relaxing verification.
5. **Evidence and review.** Design an independent, explicitly opt-in report
   collection with source/target coordinate conventions, model parameters,
   confidence limitations, coverage and unverified regions. Assess schema
   and reviewer compatibility before GUI integration.

## Release gates

- Retain alpha.5 fixture gates and ordinary visual evidence parity.
- Verify independently measured geometry and time errors for new cases.
- Report negative controls, incomplete work, cache/resource limits and
  natural-media validation gaps.
- Keep production main unchanged until a separately reviewed release.
- Record meaningful checkpoints in the unreleased alpha.6 changelog.

## Initial scope exclusions

Moving insets, perspective, nonrigid motion, variable rate, alternate
audio/subtitle completeness and automated deletion are not part of the
first geometric prototype. Existing independent acoustic evidence remains
separate. No absolute performance or recall promises precede measurements.

## First extraction checkpoint

The independent `uncopy_core::spatial_features` module provides bounded
single-frame grayscale decoding at 64/96/128 long-edge pixels. FFmpeg
rotation and coded pixel aspect are retained; sample aspect ratio and
actual presentation timestamps are not yet represented. A frame yields
at most 192 deterministic corner proposals (64 each at radii 4, 8, 12)
with 64-component mean-centered, L2-normalized luminance descriptors.
The descriptor is not rotation invariant. No persistent cache or spatial
interval evidence is emitted. Generated landscape/portrait/flat decoding
controls and exact patch translation tests precede retrieval research.
