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

## Pairwise geometry checkpoint

The bounded frame-pair matcher compares at most 192 × 192 descriptors.
Both nearest-neighbor directions require a unique match (squared distance
at most 8,000 and a strict 0.8 distance-ratio test). The optional
`QuarterTurns` profile evaluates four descriptor orientations while
keeping geometry continuous. It is not arbitrary-angle invariance.

The similarity estimator uses deterministic exhaustive two-point consensus
(up to 18,336 minimal hypotheses), bidirectional raster residual bounds,
at least six spatially separated inliers, at least 35% correspondence
support, and nondegenerate 2D spread in both rasters. Least-squares
refinement is rechecked against the same constraints. Scale is bounded
from 0.25 to 4.0 in decoded coordinates. No affine, reflected or temporal
fit is claimed. These thresholds are experimental, not calibrated.

Run the observational benchmark with:

```sh
cargo run --release --locked -p uncopy-core --example spatial_matrix > spatial-matrix.csv
```

Three independently seeded multiscale textures, three square raster sizes
and eight transformations give 72 positive cases per profile; nine
unrelated pairs are negative controls. A positive requires the estimated
mapping to agree with the known transform within three pixels on a separate
nine-point grid. Report extraction, retrieval and geometry time separately.
This matrix has no real video decode or compression; use the existing
FFmpeg extraction tests and future decoded-video repeatability controls for
that layer. The initial upright result was 57/72 positive cases, zero of
nine unrelated proposals, with quarter turns and combined transforms the
primary weaknesses. The dedicated Spatial research workflow uploads CSV.

Next: improve descriptor repeatability, add encoded-video and independent
pixel/temporal verification, and design bounded library retrieval. This
pairwise implementation must not be applied naively to every frame pair
in a media library.

The two-profile sweep recovered 57/72 upright and 63/72 quarter-turn
cases, with union coverage of 66/72. Neither profile flagged an unrelated
control. The quarter-turn profile lost the three upright combined cases;
keep both profiles and avoid assuming that minimum orientation distance
improves every retrieval. On the same run the median descriptor retrieval
was 0.646 ms upright versus 2.000 ms with four orientations. The union is
an observational upper bound, not a validated automatic model selector.
The CSV gate protects each of the 54 simple cases in both profiles, all
nine quarter turns in the orientation-aware profile, and the three
previously recovered combined cases in the upright profile. It also
rejects wrong fits and unrelated proposals. New positive recovery is
allowed; known misses are not mandatory failures until improved.

## Gradient-oriented, pixel-checked frame cascade

Estimate a directed gradient over a circular weighted neighborhood and
sample each patch in that orientation. The original upright extractor is
unchanged. The oriented profile recovered 70/72 generated positive cases,
including all nine combined transforms; both 64-pixel downscale misses
were recovered upright. The pixel check uses a two-pixel grid in the
lower-scale coordinate system, bilinear sampling, at least 64 overlap
samples and 25% of the sampling grid, distributed textured tiles (at
least four, with at least 75% agreeing at correlation 0.75 or higher),
and overall positive correlation of at least 0.80. This is separate
from descriptor matching but uses the same raster data. It does not
validate entire video intervals or guarantee arbitrary small insets.

The automatic frame comparison attempts upright geometry plus pixel checks
first and falls back once to gradient-oriented features when necessary.
The measured cascade recovered all 72 generated positive pairs (57 upright,
15 fallback). After encoding constant-frame videos with MPEG-4 quality
settings 3 and 6 and decoding at requested 0.5 seconds, it recovered 67/72
(56 upright, 11 fallback). The five misses are combined transforms at
(seed, resolution) = (42,64), (42,128), (91,128), (173,96), (173,128).
No incorrect accepted fits or unrelated proposals in either matrix. The
encoded fixtures are constant frames, not moving-video/PTS validation.
The new CSV gate requires all raster and all previously recovered codec
cases, rejecting incorrect accepted fits and new misses; the five known
codec misses remain explicit exceptions. Natural-media validation,
independent timestamps, temporal aggregation, and indexing remain open.

## Aligned-sequence corroboration checkpoint

`verify_aligned_sequence` takes 5–32 caller-aligned frame pairs and one
fixed similarity proposal. Times must be monotonic, nonnegative, finite,
with at most one second between samples, at least one second sampled span,
and left-to-right offset drift no more than 125 ms. Dimensions must stay
constant on each side. Each sampled pair must pass pixel verification.
For adjacent pairs, compare luminance changes at the same mapped grid
positions. Require distributed informative agreement on at least two
transitions and half of all transitions, without contradictory informative
changes. One-sided motion counts as informative, not as missing evidence.
Frozen sequences cannot establish temporal support. These are conservative
experimental criteria; localized or slow motion may be rejected.

This API does not find the matching time offset, decode measured PTS,
interpolate missing observations or establish contiguous interval coverage.
The encoded control uses independently encoded changing synthetic frames,
known geometry, and scheduled seek positions; it does not prove PTS accuracy.
No ordinary matching or existing cache behavior changes.

## Automatic normal-rate sampled containment

`discover_sampled_excerpts` searches a full 5–32-sample query over a
maximum of 256 target samples. Timelines must lie on regular 4 Hz
schedules (1 ms input tolerance); their origins can differ. The middle,
first and last query samples act as alternative anchors for each eligible
start. Lazily prepared descriptors are reused within the search. An anchor
proposal is accepted only if the existing aligned-sequence checker accepts
the entire query. Each offset is returned separately, along with its anchor,
sampled times and corroboration diagnostics. Both upright and oriented
frame comparison behavior are retained. The first pixel-accepted geometry
at each anchor is used; there is no exhaustive alternate-geometry search.

`discover_paged_excerpts` permits up to 8,192 target samples (about 34
minutes at 4 Hz). The 256-sample pages overlap by query length minus one,
partitioning eligible starts without duplicates. Query descriptors survive
across pages; target descriptor memory is bounded by one page. Caller-owned
rasters remain in memory. The work is still linear in target length, not
an indexed lookup. This is a bounded research API; excessive lengths and
irregular schedules are rejected rather than silently truncated.

Generated controls include two occurrences of a five-second transformed
query, rejection of a single-frame decoy, first and last eligible starts,
frozen sequences, malformed inputs and independently encoded samples with
an unknown start. Page tests cover a boundary-spanning excerpt and the
last possible start; the partition test checks a 4,801-sample target (a
20-minute sampled span) and the configured maximum. Paged partitioning is
not a benchmark of decoding or searching a real 20-minute clip. No partial
query, variable-rate, sub-grid, affine or moving-region discovery is claimed.
Next: build candidate retrieval and persistent spatial cache contracts,
then connect measured-timestamp decoding and library-level discovery.

## Page-local approximate retrieval and real-video benchmark

The optional `discover_ranked_excerpts` path indexes frame-level distinct
12-bit sign sketches across four descriptor bands and two isolated
profiles. Score eligible time offsets from the three query anchors,
weighting rarer frame postings more heavily and suppressing keys present
in over 64 frames per page. Retain the requested top-k eligible offsets
per page with deterministic ties; process them in increasing time order.
When the budget covers all eligible offsets, bypass the index and return
the exhaustive report. The verification thresholds are unchanged.
This heuristic can miss real offsets: no match after a limited ranked
search is inconclusive. The repeated-excerpt fixture retains exact evidence
at 16 of 62 eligible offsets. That does not establish a general recall or
runtime guarantee. Both profiles' descriptors are prepared to construct
postings, which can dominate runtime even when fewer offsets are evaluated.

The new `decode_spatial_batch` decodes up to 64 4 Hz samples per bounded
FFmpeg process. It validates each PGM raster length and requires exactly
the requested count. The scheduled samples are not measured PTS; the fps
filter can duplicate/drop input frames and separate seek batches can have
boundary effects. The generated 4 Hz codec fixture verifies batch versus
single seek equality, short-read rejection and embedded excerpt recovery.

The `spatial_search_bench` example decodes both selected windows once,
then measures exhaustive and ranked searches on the same rasters. See
[tools/README.md](../tools/README.md) for PowerShell instructions. Decode
and search costs are separate, and the output includes exact evidence
parity, missed/added starts, observed sample endpoints and geometry. No
source media is modified; no persistent spatial cache is used. Natural
media results will guide candidate retrieval and verification research.

### Localized-motion correction

Real-video identity self-controls exposed a false contradiction: perfect
motion correlation could fail the minimum tile-spread gate. Spatially
limited consistent changes are now neutral, not contradictory. The
positive gates (distributed support on at least two transitions and half
of all transitions, every frame passing, no contradictory transitions)
remain unchanged. One-sided or discordant motion is still a veto. A
sequence consisting solely of localized motion remains insufficient.
The regression fixture uses 44×96 portrait rasters with broad changes,
followed by changes confined to one tile, and a one-sided frozen control.
This correction does not solve incorrect sampling phase or timestamp
origins, or establish that a natural-video candidate has been recovered.

### Multi-baseline motion research

Four natural-video windows independently identified the same approximate
sample offset with identity geometry and every aligned frame passing,
while individual transition contradictions vetoed every strict match.
The diagnostic now compares 250, 500 and 1000 ms frame differences at
each valid start for the eight strongest reported alignments and the
identity self-control. A separate experimental corroboration flag
requires 12 or more sampled frames, all pixel checks passing, at least
half of adjacent transitions agreeing, at most one third contradictory,
and at least 75% of differences at both longer baselines agreeing.
Overlapping motion differences are not independent observations. This
flag is not used by discovery, is not a calibrated confidence or a
verified match, and must be tested on natural positive/negative data
before any promotion. Generated controls cover an isolated repeated
sample, independent motion on a shared background, wrong offset and
freezing. Scheduled sample origins remain distinct from measured PTS.

### Opt-in multi-baseline search

Append `--multilag` to `spatial_search_bench` with 12–32 query samples.
It runs strict exhaustive/ranked searches as before, then experimental
strict-first exhaustive/ranked searches on the same decoded inputs.
A strict hit always takes precedence at the same offset; fallback hits
are labeled `verification=experimental_multilag` and retain their failed
strict verdict plus all lag checks. Report exact evidence equality,
missed/added starts, new starts and whether strict evidence is preserved.
Only strict failures satisfying the adjacent and pixel prerequisites
invoke the additional longer-baseline checks. The research thresholds
are unchanged; the profile remains opt-in and is not production evidence.
Use known positive windows and wrong-offset or unrelated-video controls.
Two natural-video windows corroborated the expected alignment under the
research criterion while all 14 other reported offsets failed. Those
selected diagnostics are not an exhaustive false-positive measurement.

### Native timestamp probe

`spatial_pts_probe QUERY TARGET QUERY_START TARGET_START COUNT SIZE`
compares native selected frame pairs against the regular fps-filter samples
at a supplied candidate alignment. It reports exact rational PTS on
FFmpeg's normalized input timeline, observed per-pair offsets, identity
pixel checks and byte-identical raster counts. No timestamp is inferred
from the requested sampling grid. Native selection takes the first frame
in each occupied quarter-second bucket, skipping empty buckets; it is
not a nearest-frame alignment algorithm and pairs by index only. The
first bucket may be partial. Separate seeks can still have boundary effects.
Use 1–64 samples and long-edge size 64/96/128. Incomplete decodes, missing
or nonmonotonic PTS, or unexpected metadata counts are errors. No changes
to strict or multilag discovery, persistent caches or production decoding.
Generated controls include fractional seeks at 30 fps and sparse 2 fps
input, which must not synthesize duplicate frames.

### Bounded native identity refinement

Run `spatial_pts_refine QUERY TARGET QUERY_START APPROX_OFFSET QUERY_COUNT TARGET_NATIVE_COUNT SIZE`
to refine an already known approximate normal-rate identity alignment.
The query uses native samples; the dense target seek is based on the first
actual query PTS rather than the requested origin. Exact low-resolution
rasters vote for a unique offset within ±125 ms (1 ms bins, five supporting
query samples minimum). The chosen offset then pairs each query sample
to the nearest target PTS, without target reuse or reordering, with at
most 50 ms residual. Strict motion verification is reported separately.
A result is not proof of byte-identical source footage, and no unique
offset is inconclusive. The dense target must cover the entire local
query span (up to 256 frames); reduce query count if high frame rate
makes the target window too short. No production matching or caching
changes. A generated initial-gap fixture tests offset recovery and
rejection of wrong or ambiguous offsets.

### Fixed-geometry native refinement without exact equality

The exact identity reference recovered all 80 sampled raster pairs in
four local windows of a natural-media pair, with a consistent normalized
PTS offset and zero contradictory motion checks. All four passed the
strict verifier, including a query with an initial video timestamp gap.
This is one known pair, not a population-wide accuracy estimate.

The separate `refine_native_similarity` experiment accepts a supplied
left-to-right raster similarity. It sweeps a bounded 1 ms offset grid
within ±125 ms, pairs by nearest native timestamps with no reuse and
at most 50 ms residual, deduplicates assignments and caches pixel checks.
Every aligned frame and strict temporal verification must pass.
Report the number of distinct, pixel-passing and strict-passing
assignments; rank accepted assignments by mean pixel correlation and
timing residual. Multiple passing assignments are not a unique alignment.
The reported offset is a grid estimate, unlike exact identity voting.
This does not estimate geometry or arbitrary playback rates and is not
a global search, automatic fallback or production confidence score.

Append `--similarity A B TX TY` to `spatial_pts_refine`, where the map is
`x' = A*x - B*y + TX, y' = B*x + A*y + TY` in decoded raster pixels.
Use `--similarity 1 0 0 0` for unchanged geometry after re-encoding.
Synthetic translated/brightness-adjusted changing rasters, frozen
controls, wrong offset and incorrect geometry are covered by regression
tests. No private media or paths are stored in the repository.

### Automatic local geometry refinement

A CRF 28 re-encoded natural-video excerpt passed fixed-identity native
refinement: 20/20 frame checks, 19/19 motion checks, mean correlation
0.999895796, maximum timing residual 1.667 ms. Five of 59 distinct
assignments passed strict verification, so this is not unique alignment.

Append `--auto` to `spatial_pts_refine` instead of supplying coefficients.
It tests identity plus up to eight feature-derived similarities from
three query anchors, with at most nine native target samples nearest each
anchor's approximate time. Both descriptor profiles propose geometry;
anchor pixel checks, correlation and inlier count guide proposal order.
Models within 0.25 raster pixels at all four corners of an already
tested model are skipped. These are heuristic budgets; counters report
skipped proposals and compared versus eligible anchor pairs. All tested
models use the unchanged strict native refinement. The winning model
is ranked by mean pixel correlation and timing residual, not calibrated
confidence, and different overlaps or multiple passing models can be
ambiguous. No global offset search, rate changes, library integration or
production decoder/cache changes. A generated translated/brightness
positive and frozen/wrong-offset controls exercise automatic geometry.

### Multi-anchor geometry polishing fallback

Five of six reported natural-video variants passed automatic local
refinement (re-encoding, resize, both right-angle rotations and
brightness/contrast); the centered crop failed, despite 32 pixel-passing
anchor proposals. The combined variant has no report. All five successes
had 20/20 frame and 19/19 motion agreement. This is one source excerpt,
not an independent accuracy sample.

If the original nine-model search yields no strict result, rank all
pixel-passing proposals by their best passing pixel correlation at each
of three anchors. Independently selected anchor frames only guide model
proposals; they are not sequence evidence. Polish up to four distinct
seeds against their fixed anchor pairs using bounded center-relative
scale, rotation and translation coordinate descent. Verify the resulting
models using the same common-offset native refinement and strict
sequence gates. At most 13 models are tested in total. The original
successful path is unchanged. Report consensus candidate and polished
model counts; preserve the original feature proposal as provenance.
A generated smooth-texture crop fixture tests improvement over perturbed
geometry and strict local verification. This still assumes a similarity,
not an affine or moving transform; raster aspect rounding can limit fit.

### Adaptive resolution and failure diagnostics

The same centered-crop natural-video sample passed strict local refinement
at 64 px (20/20 frame, 19/19 motion checks) but failed at 96 and 128 px.
This does not prove that affine geometry is needed or that low resolution
is generally superior. The combined variant was an unreadable MP4
(container metadata missing), so it is excluded from accuracy counts.

Use `spatial_pts_refine ... SIZE --adaptive` to try the requested size
and then lower supported sizes (128, 96, 64 in descending order).
Stop at the first strict acceptance, label the accepted resolution and
retain prior failed attempts. Each size is decoded independently; never
mix raster geometry across sizes, silently accept decode errors or
change strict thresholds. The existing `--auto` remains single-size.
Failed automatic models now report eligible assignments, the largest
passing pixel prefix, all-frame pixel pass counts, invalid timing counts,
and best motion-rejected alignment with transition correlations.
FFmpeg failure reports include a bounded stderr tail and the decoder side.
These diagnostics are not accepted evidence. Multi-resolution search
increases the number of hypotheses and needs negative-control validation.

### Bounded retrieval-to-native verification bridge

The adaptive crop and combined-transform positives both passed (64 and
128 px respectively), while both presumed negative windows returned no
match at all three resolutions. The high-resolution crop had 18/19
agreeing motion checks under near-correct geometry; its single veto
remains unresolved. Rejection output now exposes contradictory transition
indices and agreeing/informative tile counts. No thresholds changed.

Use `spatial_discover_refine QUERY TARGET QUERY_START QUERY_COUNT TARGET_START TARGET_COUNT SIZE PER_PAGE PROPOSALS DENSE_COUNT`.
The supplied target range is a search domain, not a known offset. Decode
scheduled 4 Hz rasters in bounded batches, rank page-local descriptor
postings, evaluate up to three geometries per selected start and keep
proposals with at least half the frames passing spatial checks. Retain
up to PROPOSALS (1–32 in the example) globally by frame count and mean
passing correlation. These are proposals, not accepted matches.
Decode the query native samples once and dense target samples per
retained offset, then require unchanged automatic strict native
verification at the same raster size. Report all retained starts,
verified hypotheses and decode errors; multiple neighboring proposals
may describe the same occurrence. No silent partial success on decode
errors. Explicit bounded search (up to 8192 scheduled target samples);
no persistent index, library integration, adaptive cross-resolution
retrieval, rate changes, automatic EOF handling or guaranteed recall.
Scheduled sample origins can differ from native PTS and the local
±125 ms refinement radius can miss offsets. A generated regression
exercises a scheduled motion failure rescued by native verification.

### Unknown-offset retrieval audit

Two natural-media cropped-query searches over 5000 scheduled target
samples produced identical shortlisted offsets, none near the known
approximately 579 s occurrence. All 16 shortlisted candidates failed
strict native verification, with no decoder errors. Of 4981 eligible
offsets, 676 were selected and 55 passed the spatial proposal gate.
This is a retrieval/shortlist miss, not proof of which gate failed.
Average measured decoding time was about 61 s, retrieval 4 s and
native candidate verification 10 s.

Append `--audit EXPECTED_OFFSET` to `spatial_discover_refine` to inspect
nine scheduled starts within one second of a known offset, using the
same page boundaries and index budget. Report whether each was selected,
its one-based page rank (None if ranking bypassed), whether it would
pass the spatial proposal gate, its global rank among the top 256
selected proposals, and whether it is shortlisted. Unselected starts
are evaluated only for diagnostics, never added to verification.
An absent global rank means the offset was not among those 256.
The original native shortlist, thresholds and sampling batches remain
unchanged. Scheduled progress messages use stdout to avoid Windows
PowerShell NativeCommandError for ordinary progress.

### Independent centered-containment retrieval

The natural crop audit isolated a descriptor-selection miss: the 579 s
scheduled start ranked 82nd in a page with a budget of 32, despite
20/20 passing spatial frames and mean correlation 0.949114173.
Seven of nine audited starts would pass the proposal gate; none were
selected. Increasing the descriptor budget to 96 admits the expected
start, but does not guarantee shortlist admission or native verification.

Use `--hybrid` on spatial_discover_refine to union the existing
descriptor selections with up to the same number of independently
ranked coarse starts per page. The second ranker uses 8x8 pooled
luminance sketches under four centered crop scales (0.5, 0.625, 0.8, 1)
and four quarter turns. Rank using three anchor appearances plus
informative differences between adjacent anchors, with one common
geometry per hypothesis. All scores are proposal cues, never evidence.
The hybrid may evaluate up to twice the original per-page geometry
budget; the final native shortlist budget and strict verifier are
unchanged. Descriptor-only remains the default. Combine with
`--audit EXPECTED_OFFSET` to see descriptor rank, coarse rank,
union selection and global proposal rank. These fixed hypotheses
do not cover arbitrary translations, reflections or affine changes.
A generated centered-crop/quarter-turn rank test is included.
Natural-media retrieval recovery remains to be demonstrated.

### Natural hybrid discovery success and scheduled batch experiment

The natural centered-crop search over 5000 scheduled samples recovered
the expected occurrence at 579.005 s under the hybrid profile. The
scheduled 579 s offset was 82nd in descriptor ranking and 8th in coarse
ranking, 4th globally among spatial proposals; strict native verification
passed 19/19 motion checks with zero contradictions. All other 15
shortlisted proposals were rejected. Retrieval time was 4.252 s, versus
4.149 s descriptor-only; selected offsets increased from 676 to 1264.
This is one natural positive case, not calibrated recall or specificity.
Decode took 65.605 s and refinement 10.631 s.

Append `--batch-size 256 --compare-batches` to spatial_discover_refine
to test longer scheduled FFmpeg batches against the default 64-frame
batches on the same files and search domain. Report separate decode
times, raster equality and differing sample indices, plus retained
proposal equality and starts if rasters differ. Continue the audited
search and native refinement using the requested batch size. The
reference path is decoded in the same process, not reused from disk.
A 5000-frame target needs 20 rather than 79 scheduled subprocesses;
this does not guarantee a corresponding speedup. FFmpeg sampling can
differ across seek boundaries, and a longer subprocess can exceed the
existing 30-second timeout. Strict verification, default batch limit,
native decoder and production caches remain unchanged. The generated
4 Hz fixture tests exact seam parity and rejection of over-budget or
incomplete batches. No assumption of natural-media parity is made.
