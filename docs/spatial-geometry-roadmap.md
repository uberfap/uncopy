# Alpha.9 geometric proposal research

Alpha.8's [final fixture artifact](https://github.com/uberfap/uncopy/actions/runs/49145560828/artifacts/16689483157) identifies five encoded combined-transform raster misses. Correct known geometry passes existing independent pixel checks; mutual descriptor correspondences do not supply enough geometric support. Crop+rotation encoded excerpts were retrieved but not verified; heavily combined transforms were not shortlisted.

## Direct registration proposal (opt-in)

Search a center-relative similarity grid: seven scales from 0.5 to 2, 24 rotations at 15-degree increments and 49 translations across +/- one quarter of target extent. At most 8,232 sparse 8x8 scores; keep one translation per scale/angle, then at most 12 seeds and 972 denser 16x16 refinement evaluations. Return at most four distinct proposals. These scores are not acceptance evidence; small/flat rasters produce no candidates, and the bounded grid can miss unusual geometry.

The native fallback first runs unchanged automatic refinement and returns any successful baseline report verbatim. On failure it proposes from at most three nearest native anchor pairs, requires all three anchor windows to pass the unchanged dense pixel check at a common geometry, polishes at most four candidates, and runs unchanged strict native PTS alignment and motion verification. It never uses a diagnostic ground truth. Independent dense proposals do not fabricate descriptor correspondence records.

Repository example: set `UNCOPY_SPATIAL_DENSE=1` to opt in. Normal CLI and original experimental verification API remain unchanged. The full encoded raster matrix reports baseline, direct-proposal recovery, wrong fits, model budgets and timing separately; the encoded library fixture repeats the original positive and hard-negative controls with the optional fallback. Positive recall is observational until exact results and false-positive controls have been reviewed. No source mutation, cache schema changes, or acceptance threshold reductions.

Next: compare failure counts and geometry error across seeds, resolutions and codec levels; add multi-frame descriptor consensus, crop/aspect-ratio and temporal controls, and independently improve retrieval of heavy transforms. Do not merge before exact-head CI and evidence parity against the immutable alpha.8 release.

## Multi-anchor descriptor proposals

A separate shared-geometry estimator pools two or three hypothesized frame pairs (at most 192 mutual matches total). The original one-frame estimator uses the same internal solver with unchanged gates; the pooled estimator additionally requires at least two retained inliers from each of at least two observations. The original spatial separation rule prevents repeatedly observing the same coordinate from manufacturing six distinct supports. A bounded helper extracts both existing descriptor profiles independently, retains at most 64 mutual matches per pair, and never claims accepted evidence. The opt-in native fallback evaluates common geometry only after independent pixel and full PTS/motion verification. Deterministic fixtures exercise recovery from two individually insufficient three-match observations, repeated coordinates, and one-anchor dominance.

Set `UNCOPY_SPATIAL_POOL=1` for the separate pooled fallback in the repository example (mutually exclusive with dense). Successful alpha.8 baseline results are returned unchanged in both modes. The generated library experiments compare all three profiles, require identity and rotate-resize recoveries, reject accepted hard negatives and check exact positive native offsets. No success claim for the new fallback is made until the artifact is reviewed.

## Release scope

Alpha.9 is the final alpha, not a deadline to enable every experimental
matcher by default. Preserve known misses and publish only after exact-head
validation; subsequent development targets beta readiness. See
[beta-readiness.md](beta-readiness.md).

## Full-sequence retrieval alternative

The new `shortlist_sequence` operates on the original fixed sketch pages,
without posting construction or a separate on-disk format. Score every owned
start with the existing appearance/change-mask consistency function, testing
four query crop scales as well as four target scales and quarter turns.
Rank before per-file/global truncation rather than only reordering the
retained anchor-vote candidates. Scores above chance are proposals, not
matches. This is a linear full-start scan with more arithmetic per offset;
it is intentionally an opt-in comparison, not a performance improvement
claim. `UNCOPY_SPATIAL_SEQUENCE=1` selects it in the repository example;
CI measures it with dense verification, compared to the same verifier on
posting-based retrieval. The baseline APIs and cache identities remain
unchanged. Nonorthogonal rotation and severe crop remain potential misses.

## Additional encoded cases

Each of the four retrieval/verification profiles also observes 180-degree
rotation, a rotated portrait excerpt embedded in a padded landscape video,
and a displaced crop. The query and target may have different raster
aspect ratios. A reversed-time excerpt is a hard negative for normal-rate
forward-only verification; no acceptance is allowed for this control.
The CSV now retains the accepted similarity model as well as native offset,
so geometry can be audited separately from retrieval. Positive recall for
these new cases is observational. Unit tests require exact successful
baseline-report parity for both fallbacks and rejection of reversed motion.

The comparative CSV records ordered candidate starts, accepted candidate
starts, native offsets and fitted models, expected-start verdict, fallback
model counts, preparation/retrieval time and total wall time. A separate
checker requires the same case inventory in all four profiles, unchanged
candidate order and preservation of each successful baseline model for
geometry-only fallbacks. It writes stage-specific positive recovery,
false-acceptance and cost summaries, without treating a different
retrieval profile as evidence-equivalent.

## First measured dense-registration gains

The [complete spatial workflow 49150983140](https://github.com/uberfap/uncopy/actions/runs/49150983140)
passed on the initial dense fallback implementation (`56e2b5c`). The
[artifact](https://github.com/uberfap/uncopy/actions/runs/49150983140/artifacts/16692006513)
contains all 81 encoded raster rows and both 12-case video profiles.

- Baseline correct geometries: 67/72 positives. Dense alone: 66/72.
  Union: 70/72. Newly recovered combined-transform cases are (seed,size)
  (42,64), (42,128), (173,96), with maximum grid errors 0.179, 0.453,
  and 0.128 pixels. Zero incorrect accepted dense geometries across all
  81 rows, including nine unrelated controls. Median dense proposal time
  10.447 ms on the CI runner (single raster-pair search, not video scan).
- Original encoded library: 6/8 positives shortlisted, 4/8 verified.
  Dense fallback: same 6/8 shortlisted, 6/8 verified. Both crop+rotation
  excerpts recovered at exactly 2 seconds. Four negative controls
  rejected in both profiles. Heavy combined transforms still fail shortlist.

Retain the dense fallback as opt-in. The confirmed new raster and native
crop/rotation recoveries are now regression gates. Additional pooled and
full-sequence profiles and rectangular fixtures require separate validation.

## Expanded transformed-video checkpoint

[Spatial workflow 49151761402](https://github.com/uberfap/uncopy/actions/runs/49151761402)
passed for `dd640c8`. Its [artifact](https://github.com/uberfap/uncopy/actions/runs/49151761402/artifacts/16691164862)
contains four profiles over 14 positive and six negative generated encoded
excerpts (two seeds). All accepted positive offsets were within the
fixture's 125 ms tolerance; no negative control was accepted.

| Profile | Retrieved / 14 | Verified / 14 | Accepted negative / 6 | Summed fixture wall (s) |
| --- | ---: | ---: | ---: | ---: |
| Original | 11 | 7 | 0 | 9.689 |
| Pooled descriptors | 11 | 7 | 0 | 11.491 |
| Dense fallback | 11 | 11 | 0 | 11.785 |
| Full sequence + dense | 14 | 12 | 0 | 11.748 |

| Positive case | Original verified / 2 | Sequence + dense verified / 2 |
| --- | ---: | ---: |
| Identity | 2 | 2 |
| Rotate and resize | 2 | 2 |
| Crop and rotate | 0 | 2 |
| Rotate 180 degrees | 2 | 2 |
| Portrait in landscape | 0 | 2 |
| Off-center crop | 1 | 2 |
| Heavy combined | 0 | 0 |

The full-sequence profile recovers all three previously omitted starts,
including both heavy combined cases. Those two still fail verification.
The original and dense profiles share the shortlist; dense recovers both
crop+rotation and both portrait embeddings without changing acceptance
gates. The pooled profile demonstrates no additional recovery here.
These are small, generated, five-second fixtures; timings are summed
per-trial walls, not a large-library performance estimate. The new
per-case gates preserve the confirmed retrieval and verification gains.
Do not enable these research profiles as production defaults on this
basis alone. Beta should prioritize integrated, tested production behavior.
