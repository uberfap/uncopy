# Alpha.9 geometric proposal research

Alpha.8's [final fixture artifact](https://github.com/uberfap/uncopy/actions/runs/49145560828/artifacts/16689483157) identifies five encoded combined-transform raster misses. Correct known geometry passes existing independent pixel checks; mutual descriptor correspondences do not supply enough geometric support. Crop+rotation encoded excerpts were retrieved but not verified; heavily combined transforms were not shortlisted.

## Direct registration proposal (opt-in)

Search a center-relative similarity grid: seven scales from 0.5 to 2, 24 rotations at 15-degree increments and 49 translations across +/- one quarter of target extent. At most 8,232 sparse 8x8 scores; keep one translation per scale/angle, then at most 12 seeds and 972 denser 16x16 refinement evaluations. Return at most four distinct proposals. These scores are not acceptance evidence; small/flat rasters produce no candidates, and the bounded grid can miss unusual geometry.

The native fallback first runs unchanged automatic refinement and returns any successful baseline report verbatim. On failure it proposes from at most three nearest native anchor pairs, requires all three anchor windows to pass the unchanged dense pixel check at a common geometry, polishes at most four candidates, and runs unchanged strict native PTS alignment and motion verification. It never uses a diagnostic ground truth. Independent dense proposals do not fabricate descriptor correspondence records.

Repository example: set `UNCOPY_SPATIAL_DENSE=1` to opt in. Normal CLI and original experimental verification API remain unchanged. The full encoded raster matrix reports baseline, direct-proposal recovery, wrong fits, model budgets and timing separately; the encoded library fixture repeats the original positive and hard-negative controls with the optional fallback. Positive recall is observational until exact results and false-positive controls have been reviewed. No source mutation, cache schema changes, or acceptance threshold reductions.

Next: compare failure counts and geometry error across seeds, resolutions and codec levels; add multi-frame descriptor consensus, crop/aspect-ratio and temporal controls, and independently improve retrieval of heavy transforms. Do not merge before exact-head CI and evidence parity against the immutable alpha.8 release.
