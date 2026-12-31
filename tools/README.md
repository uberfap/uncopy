# Evidence evaluation

Run with Python 3 (standard library only). These developer tools do not
change matching, thresholds, the Rust API, or the fingerprint cache.

## Saturated longer-edit replay

With FFmpeg and ffprobe on PATH, use the generated lossless controls to compare
candidate binaries against independent known intervals. `saturation_histogram_controls.py`
requires a release binary of the preceding longer-query checkpoint `f9f3d419`
(without histogram admission):

    python tools/saturation_histogram_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy
    python tools/saturation_histogram_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy --standard

The fixture is generated entirely in a temporary directory, tests both file
orders, checks every aligned timestamp and rotation, confirms that unique and
negative footage remain unmatched, and asserts zero warm decodes and invariant
fingerprint payloads. The second command uses an independently generated
native 4 Hz fixture. This is not a deletion-safety certificate.
The exact-anchor fallback has separate stronger, lossless controls (the
reference must be checkpoint `2419542c`, with histogram admission):

    python tools/saturation_exact_anchor_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy
    python tools/saturation_exact_anchor_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy --standard

These stage bounded raw video on temporary disk instead of holding a 34,000-frame
source in memory. They verify every timestamp, duplicate-location ambiguity,
negative and unique footage, exact cache payloads and residual work accounting.
Additional modes are `--short` (same histogram reference), `--lossy` and
`--mixed` (exact-only reference), and `--motion-negative` (histogram reference).
The last reproduces unrelated low-amplitude same-key footage previously
accepted by replay and requires all old false intervals to be withheld.
`saturation_motion_sensitivity.py` compares the prior and guarded builds on
genuine low-amplitude and slow true cuts, static footage, and (with `--crop`)
a direct crop/mirror plus H.264 re-encoding. No completeness or deletion-safety
claim is implied.
See [replay limits](../docs/saturation-replay.md).

## Exact parity between builds

From the repository root:

    python tools/evidence.py compare alpha8-evidence.json alpha9-evidence.json --require-counters

Exit 0 means the same evidence multisets and, with the flag, the same
historically invariant matching counters. Exit 1 means a difference; exit 2
means invalid input. Paths, timestamps, motion, review scores, ambiguity,
aligned positions and spatial evidence must agree exactly. Array ordering of
matches and input records is ignored, but multiplicity is not. Affected issue paths and recovered prefix boundaries must also agree.
Local, photometric, rotation and reverse matches are checked separately, including pass presence,
profile, cadence, skips and suppression counters. Elapsed time and allocated
thumbnail capacity are ignored. Ordinary withheld-motion/edge counters and
optional saturation-replay/adaptive-crop presence and coverage limits are also
compared, while their work counters remain diagnostic only.
Diagnostic strings (which may contain changing FFmpeg process addresses and
elapsed times) are reported separately. Add --require-diagnostics if exact
diagnostic text is required. A changed input/decoder can cause differences
that are not matcher regressions.

Timing, memory and pruning telemetry are reported separately for each cadence.
The old and new posting-candidate counters are intentionally not compared:
alpha.9 counts reached unique eligible postings, whereas alpha.8 and alpha.10 onward
counted candidates before group pruning. The tree-pruned fraction is based
on visited/pruned band memberships, including future and duplicate entries,
not the fraction of unique candidates eliminated.

A globally limited ordinary search (suppressed, withheld, unresolved replay or
crop, or lossy paths) cannot establish complete recall or cleared negative
pairs. The label evaluator still reports returned prediction precision and
unmatched expected records, with a separate observed recall lower bound and
unresolved counts; it exits nonzero and withholds completed recall in that case.

## SubRip packet review

    python tools/subtitle_packet_review.py left.mkv right.mkv

This standalone read-only check supplements the pair report's metadata-only subtitle
inventory. It emits JSON to stdout. Each comparable pair of absolute subtitle stream
indices has **two separate booleans**: ordered packet payload equality (actual bytes,
not a text heuristic) and ordered PTS/duration equality (exact rational seconds).
Equal payloads with unequal timing are not a playback match. Reordered and duplicate
tracks retain all direct candidate indices; matches are not a one-to-one assignment.
No subtitle text or packet bytes are emitted. Reports contain local paths and hashes.

The profile covers nonempty Matroska SubRip streams without codec-private or packet
side data. Other codecs, malformed or missing timing, probe warnings, caps, empty
packet sequences and failed file revalidation stay inconclusive (no booleans).
An inventoried absence of subtitle streams is distinct from a failed inventory.
This does not compare language, default/forced flags, fonts, attachments, chapters,
rendering or semantic equivalence, or certify intact media / permission to delete.
It compares the packets ffprobe actually demuxes, not packets a truncated source
might once have contained. There is no offset correction or text normalization.

Install ffprobe on PATH. The tool hashes and copies two bounded local regular files
into a private temporary directory and rehashes the original paths before offering
comparisons. Budget for up to 256 MiB temporary disk and repeated sequential reads.
Per file: at most 128 MiB input, eight subtitle streams, 4,096 packets / 256 KiB
payload per stream, 2 MiB raw packet-probe output and 15 seconds per probe.
Tighten budgets with `--max-source-bytes` or `--max-packets`; partial prefixes never
qualify for equality. Exit 0 means a report was produced, not that every file or
track was comparable. Original pair reports and scanner defaults are unchanged.

## Alignment review groups

    python tools/evidence.py groups memo-evidence.json
    python tools/evidence.py groups alpha12-evidence.json --require-export

The first command reconstructs connected review groups from an older
ranked evidence report without re-decoding or matching video. The second
also requires that the native `review_groups` export agrees with the
independently reconstructed partition, representative, top-rank tie count,
and union durations (with a small floating-point tolerance). The default
output is aggregate counts; add `--details` to include match-index lists.
Exit 1 indicates an inconsistent export or a required but missing export.
This validates organization of existing evidence, not detection accuracy.

## Accuracy against independent truth

A label manifest identifies **exhaustively annotated direct file pairs**.
For each pair, list all true shared intervals and the expected left-to-right
time map. Empty intervals explicitly identify a negative pair. Paths must
match the JSON report exactly (including case and separators).

Example manifest:

    {
      "schema_version": 1,
      "pairs": [
        {
          "left": "source.mp4",
          "right": "excerpt.mp4",
          "stratum": "1-3s",
          "intervals": [
            {
              "left_interval": [12, 14],
              "right_interval": [0, 2],
              "rate": 1,
              "offset_seconds": -12,
              "transform": "Identity",
              "spatial_match": "FullFrame"
            }
          ]
        },
        {
          "left": "source.mp4",
          "right": "unrelated.mp4",
          "stratum": "hard-negative",
          "intervals": []
        }
      ]
    }

Intervals are start/end seconds. The affine map is right = rate * left +
offset. Transform and spatial match are optional exact requirements; omit
them if the label concerns only temporal evidence. Paths may be in either
order; the evaluator inverts the map and orientation when necessary.
A stratum groups pairs for separate metrics. Include repeated occurrences
as separate true alignments. Never infer labels from Uncopy's predictions.

    python tools/evidence.py evaluate evidence.json labels.json
    python tools/evidence.py evaluate evidence.json labels.json --threshold 0 --threshold 2 --minimum-iou 0.5 --time-tolerance 0.5

A candidate must pass interval IoU on **both** sides and agree with the
annotated time map within the stated tolerance at both ends of their common
left interval. Defaults are IoU 0.5 and 0.5 seconds. Maximum-cardinality
one-to-one assignment prevents duplicate predictions from inflating recall
and avoids greedy-assignment artifacts. Unassigned predictions on labeled
pairs count as false positives; unassigned truths count as false negatives.
This is interval detection accuracy, not duration-weighted coverage or
deletion safety. The negative-pair alert rate counts each explicit negative
pair once, regardless of how many predictions it produces.

The output includes precision/recall by score threshold and by stratum,
counts of predictions outside labeled pairs, and missing/partial/failed
labeled inputs. Affected pairs are excluded, explicitly listed, and cause
exit 1 so a decoder failure cannot silently improve the reported metrics.
Undefined ratios are null. A successful evaluation does not imply good
accuracy. The review score is a duration-sensitive ranking heuristic, not
a calibrated confidence probability.

Use independent natural footage, with held-out sources split before
threshold selection. Include short excerpts, all orientations, lossy
re-encodes, crops, overlays, rate changes, repetitive/static scenes, shared
intros, and hard negatives. Report each stratum separately; do not treat
synthetic regressions as evidence of population-wide accuracy. Avoid
publishing private media paths or truth annotations without permission.

## Tests

    python -m unittest discover -s tools -p "test_*.py"



## Experimental higher-resolution verification measurements

```sh
python tools/detail_probe.py evidence.json uncopy-review.json --samples 7 --jobs 4 --output detail-evidence.json
```

This offline research tool reads reviewed alignment indices, checks the
record identity against the original schema-1 evidence, and seeks to
stratified actual aligned timestamp pairs using local FFmpeg. It applies the
reported normalized 64-grid regions and left-to-right orientation, then
compares 16/64/128-pixel RGB errors, signed luminance-gradient error and
cosine similarity, and edge energy. It does not choose thresholds or alter
the scanner, cache, source files, or report. Output contains anonymous
alignment indices, labels, measurements, timestamps, motion metadata and
a source report digest, not paths or notes. Only confirmed and false-positive
individual annotations are measured. Incomplete measurements are excluded
from aggregate summaries; failed samples are reported. Overlay exclusions
are not supported. The first implementation uses approximate single-frame
FFmpeg seeks, not exact decoded PTS verification; timing and resampling can
affect scores. A high score is not a calibrated probability. The sample
count and worker count bound the experiment; avoid untrusted reports,
which specify local files to decode. A negative candidate does not establish
a negative pair. Evaluate held-out labeled examples before changing matcher
defaults.

### Timing refinement for weak spatial agreement

```sh
python tools/detail_refine.py evidence.json uncopy-review.json detail-evidence.json --jobs 4 --output refined-detail.json
```

This optional follow-up selects complete baseline records with median gradient
cosine below 0.6 (adjustable using `--max-cosine`), independent of verdict.
The exact report-byte digest and annotation identities are checked. It reuses
the recorded timestamp pairs, excluding any that cannot support every trial
within the right source's duration. Five fixed right-time corrections cover
plus/minus one matching sample period, at half-period increments. A single
offset is chosen using alternating calibration samples; remaining samples
are held out to test that offset against zero correction. No per-frame
optimization is allowed. At least four common samples are required, and
incomplete or undefined calibration trials are not used to select an offset.
The output contains numerical diagnostics and match indices, not file paths.
This is a timing sensitivity experiment, not evidence that the revised
alignment is globally correct or that any particular threshold generalizes.
It does not modify scan evidence, cache or media.

## Local acoustic benchmark

```sh
python tools/audio_benchmark.py --uncopy target/release/uncopy --sources 12 --output audio-benchmark.json ./Videos
```

Samples a seeded selection of existing media files, extracts 20 seconds of decoded
mono audio from each, and creates 1.5, 3 and 6 second excerpts with fractional
start offsets, AAC encoding and gain adjustment. All generated media and the raw
native report are temporary. Only generated case IDs, aggregate timings, counts
and known-alignment recall are exported. No original media path is exported.
A known case is detected when both interval IoUs are at least 0.5 and the audio
offset is within 0.15 s. Duplicate predictions do not inflate recall. Decode
issues count against the prepared cases; skipped preparation is reported separately.
Other pairs are unlabeled, not assumed unrelated. This is controlled excerpt
recall on natural sound, not general library precision or audiovisual recall.
Requires FFmpeg/ffprobe on PATH and an experimental build supporting
`find-audio --json-report`. Output must not exist. Use `--seed` for another
source selection; the same seed is reproducible with the same input paths.

Add `--diagnostics` to probe each generated pair at the nearest expected hop
and its two neighbors. This independently reports raw pair-local landmark votes,
rank (ignoring library-wide caps), informative and agreeing windows, and runs
from the unchanged verifier even when retrieval would not select them. PCM
energy and quiet-window counts help distinguish silence from fingerprinting
failures. The probe does not alter discovery. Only generated IDs and measurements
are exported, and probe time is excluded from scan timing.

The diagnostic summary separates exactly zero decoded PCM on both sides from
non-silent cases and unknown/one-sided silence. Silent cases remain in the original
all-case strata; the signal strata report non-silent recall separately. Quiet-window
counts retain the historical RMS 32 definition and add an RMS 8 count for the
low-signal experiment. No benchmark thresholds depend on these counts.

With diagnostics enabled, the benchmark also summarizes outcomes by duration.
A missed case with an aligned oracle run meets the same interval IoU and
offset criteria as a detection, but only in the pair-local probe. Its best
pair-local rank and maximum vote count are reported; this does not prove which
global retrieval limit caused the miss. Cases without such a run, cases with
no jointly informative windows, digital silence, decode issues and unavailable
diagnostics are counted separately. The probe tests only three adjacent
offsets; absence of an aligned oracle run is not proof of impossibility.

## Exact acoustic report comparison

```sh
python tools/audio_compare.py audio-before.json audio-after.json
```

Checks match records (including duplicates and order), issue records and
retrieval counters, while separately reporting measured stage timings and
cache telemetry. Exit status 1 means evidence differed; status 2 means an
invalid input or output. The printed summary does not contain match or issue
paths. Optional `--output comparison.json` writes a new file without overwriting.
This compares two runs on the same inputs; equality is not a precision metric.

## Generated acoustic quality controls

```sh
python tools/audio_controls.py --uncopy target/release/uncopy --output audio-controls.json
```

Creates nine short deterministic WAV fixtures: one known reference/excerpt
pair and seven independent, noisy, repetitive, tonal or silent controls.
Reports the known positive and 35 designed negative pairs separately,
including the number of flagged pairs and candidate intervals. Missing
decodes are excluded from the observable negative denominator and cause
a nonzero exit; the known positive is also required. Negative rates are
observational, not a release gate or an estimate of real-world precision.
No private media or external recordings are needed.

## Acoustic profile matrix

```sh
python tools/audio_profiles.py --uncopy target/release/uncopy --output audio-profile-matrix.json
```

Runs six configurations on identical generated controls and six challenging
excerpts (1.5, 3 and 6 seconds, AAC or interrupted audio). All measured runs
reuse the same primed cache. Cold/warm and serial/parallel results must be
exactly equivalent; the baseline control positive and 35 designed negative
pairs are regression gates. Experimental recall, negative counts and candidate
counts are recorded without assuming they generalize to natural audio.
CI uploads the full generated-only JSON matrix as an artifact.

## Independent audiovisual evidence association

```sh
python tools/audiovisual_evidence.py visual.json audio.json --output audiovisual.json
```

Associates existing visual and acoustic evidence by exact unordered source
paths. Output contains indices into both unchanged reports, not copied paths.
Pair-level co-occurrence is not proof of synchronization. Audio times are
relative to first decoded PCM, whereas video times are relative to first
decoded video frame. For time-map checks, optionally supply an `--origins`
JSON object mapping each exact source path to its first PCM sample's time
relative to its first video frame (seconds). Missing corrections remain
unknown; no zero-offset assumption is made. The tool checks common
reported spans on both sides and endpoint residuals against a configurable
`--tolerance` (default 0.15 s). This is an offline association, not joint
retrieval, track equality, a calibrated confidence or deletion advice.
Generated CI controls verify that the two modalities can independently
match the same or different file pairs.

## Visual transformation coverage matrix

```sh
python tools/visual_profiles.py --uncopy target/release/uncopy --output visual-profile-matrix.json
```

CI uploads results from six profiles on 24 generated positives and five
negative controls. A hit requires at least 0.5 interval IoU on both timelines
and signed endpoint time-map residuals within 0.5 s. Combined crop cases
also check region coordinates. The short cases use five or six seconds of
source footage, including a three-second accelerated output.

CI requires identity in every profile, the short quarter turn in dense,
padded and accelerated crops in extended, grayscale and color grading in
photometric, and reversed footage in reverse. Three fixed-angle cases
require the correct source direction and signed angle within three degrees.
The rotation pass must reject identity and quarter turns. Local search must
recover both compared rectangles within two grid units for two independent
crop pairs and two five-second insets, including subcell shifts and reversed
file order. Identity must produce no local mappings. Each profile must
reject unrelated footage, unrelated padded footage, an unrelated scene
with a copied central patch, a frozen frame and a still inset on moving footage. Other positives remain
observational. All four independent passes must preserve
ordinary dense matches exactly. Small photometric fixtures must run at 8 Hz.
These synthetic checks do not estimate recall or precision on real libraries.

Use `--seed 91 --control-seed 975` for an alternate run. The report records
both seeds. CI uses the defaults of 42 and 733.

## Mixed-library local retrieval stress benchmark

```sh
python tools/local_stress.py --uncopy target/release/uncopy --seed 42 --distractors 8 --output local-stress-42.json
```

Generates two independent source videos, three five-second insets per
source (half-size, shifted half-size and three-quarter-size), unrelated
videos with a shared static logo, and frozen/copied-patch controls.
Relationships between insets of the same original are related alternatives,
not negative pairs. The copied central patch is a below-scope control for
large-region detection, not a claim that no pixel correspondence exists.
Reports temporal/geometry error, recall by scale, missed relationships,
flagged negative pairs, retained candidates per file, and available local
retrieval diagnostics. Negative and recall counts are observational by
default; pass `--strict` to gate both.

Use `--baseline path/to/reference/uncopy` to compare two binaries against
the exact same generated files and verify unchanged ordinary evidence.
The report includes newly missed relationships, newly flagged negatives,
local evidence equality, and deltas for available retrieval counters.
CI requires all intended hits and no negative alerts on seeds 42 and 91.
On the research PR, the pinned reference is the last validated sharded
revision (`56e6ce2`). An additional 50-file library uses four source
families and 32 distractors, then checks evidence parity at four workers:

```sh
python tools/local_stress.py --uncopy target/release/uncopy --families 4 --distractors 32 --seed 173 --repeat-jobs 4 --output local-stress-173.json
```

An additional seed 211 library includes 12 repetitive static checkerboard
backgrounds with independently changing centers (`--patterned-distractors
12`). Use `--diagnose-misses` to rerun each missed required relationship
in isolation on both candidate and reference. Recovery in isolation
suggests a library-context retrieval or ranking issue; a second miss
requires pair-level descriptor/geometry/verification investigation.

CI gates all four libraries against unexpected missed relationships and
any designed negative alert. Seed 173 explicitly permits only the remaining source-2 shifted-inset
miss. The recovered source-0 relationship is now a required hit. When a reference
binary is present, newly missed or newly flagged pairs also fail the run,
even if aggregate recall is unchanged. The output records permitted
misses and gate failures. Seed 173 also sweeps caps 0, 8 and 4 on the
same generated files using the same binary (`--shard-sweep 0 8 4`).
Caps 8 and 4 recovered all 12 intended seed-173 relationships and must
retain them (`--require-complete-caps 8 4`). Cap 0 remains observational
for recall. All alternatives must preserve ordinary evidence and reject
designed negatives. No absolute timing
gate is imposed. Small synthetic fixtures do not
establish natural-media accuracy or large-library performance.

### Previous-release ordinary evidence parity

The visual matrix optionally runs a previous published binary on the identical
fixtures using `--release-reference`. CI pins the commit behind alpha.6.
All 29 pairs are compared in dense mode, with an additional six pairs in
adaptive and micro modes. The gate compares schema, video inventory, partial
and recovered timeline records, match records, review groups and issues.
Version strings, timing and unrelated experimental diagnostics are excluded.
A field difference fails the matrix and is included in its JSON artifact.
This tests generated footage only and does not establish real-library parity.

## Real-video spatial search benchmark (alpha.6 research)

Build from `experiment/spatial-features` with FFmpeg on PATH:

```powershell
cargo build --release --locked -p uncopy-core --example spatial_search_bench
$query = Read-Host "Path to a known short excerpt"
$target = Read-Host "Path to the longer video containing it"
$targetStart = [int](Read-Host "Start of a 30-second search window (seconds)")
& .\target\release\examples\spatial_search_bench.exe $query $target 0 20 $targetStart 120 96 16 | Tee-Object -FilePath spatial-real-96-k16.txt
```

Arguments after the two paths: query start seconds, query sample count,
target start seconds, target sample count, long-edge pixels (64/96/128),
and ranked offset limit per page (1–256). At 4 Hz, 20 samples cover a
4.75-second sampled span; 120 cover 29.75 seconds. Use a query window
with changing footage, and choose a target window that fully contains the
known occurrence. Both requested windows must fit the actual footage.
For short clips or short target windows reduce counts; query must contain
5–32 samples, target must contain at least as many and at most 8,192.

The benchmark first decodes identical shared inputs for both profiles,
then runs exhaustive and ranked search. Compare `exact_evidence_equal`,
`missed_starts`, `added_starts`, hit timestamps, per-mode search seconds
and candidate counts. No hits in either profile is not a successful recall
test even if exact parity is true. Record expected offsets separately.
Repeat at k=32 or k=64 if a ranked hit is missing; try 64/128 resolution
only after establishing a baseline. No measured PTS, persistent cache or
library-wide scan is implied. A decode timeout, short read or missed known
relationship is useful diagnostic evidence, not proof of no shared footage.

For failure-stage analysis, append `--diagnose` (target at most 256
samples). This prints dimensions, three query anchor self-controls, both
profiles' feature and mutual correspondence counts, geometry proposal counts,
pixel-check coverage and correlation, and the five strongest candidate frame
pairs per anchor/profile. No thresholds or matching verdicts are changed.
Diagnostic work is additional to the reported search timings. Confirm the
known occurrence is inside the tested window before interpreting missed
matches; the diagnostics do not search fractional time offsets.

Sequence diagnostics additionally verify the query against itself with identity
geometry, and evaluate both profiles' pixel-accepted anchors on their full
eligible alignment windows. Report the eight strongest distinct offsets,
frame and transition correlations (scaled by 1000), failed frames,
contradictory motion, and the number of proposals passing every frame check.
These are diagnostics only; alternate profiles do not change the production
cascade. The known offset must lie inside the selected window. A fractional
target start (e.g. 300.125 rather than 300.0) changes the scheduled sampling
phase; it is not measured timestamp recovery.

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

## Generated spatial storage and shortlist benchmark (alpha.7)

Run from the checkout with Python 3 and FFmpeg on PATH.

```sh
cargo build --release --locked -p uncopy-core --example spatial_cache_bench
python3 tools/spatial_cache_bench.py target/release/examples/spatial_cache_bench > spatial-cache.csv
```

On Windows use `target/release/examples/spatial_cache_bench.exe`. The driver
creates two deterministic FFV1 fixture families in temporary directories.
CI includes the CSV in the Spatial research artifact. Check the exit status
before using the file. A failed gate may leave partial output.

Each seed and schedule has two rows. Cold and warm refer to the application's
whole-window raster cache. Timing columns use microseconds. The direct decode
and separate grid, compact page and index trials are measured once per case
and repeated on both rows. Do not sum those repeated values. Grid and sketch
sizes cover the target only. The overlapping requests are 0..64 and 52..136.
The 256-sample batch already covers this entire short target on the first read.
For smaller batches the second request decodes the remaining 72 samples.

The timed pipeline includes cache access, raster equality checks, hybrid
retrieval, native decoding, strict verification including an unrelated
control, and comparison to the direct reports. Cache opening, generation,
the direct reference and separate compact index trials are outside that timer.
The compact trial compares one worker with fresh pages against three with
the restored target, then checks the shortlisted outcomes with fresh native
decodes. Peak postings include overflow markers and exclude allocation
overhead. See [the spatial library notes](../docs/spatial-library-roadmap.md)
for coverage and known limitations.

### Streaming library stress test

```sh
cargo run --release --locked -p uncopy-core --example spatial_library_bench
```

For each of two seeds, write 33 temporary compact pages for 32 generated
targets. Search 2,848 eligible offsets using two or eight pages per shard
and one or three workers. Require both occurrences in a longer file
(including one across the page boundary and the final eligible start),
an isolated occurrence in a second file and two of four repeated occurrences
in another target. The two-offset file cap necessarily omits two known
starts. The 36-offset global cap must also bind. The remainder of the
shortlist includes distractors. These are unverified candidates.

CI records the complete process peak resident set in KiB with GNU time.
This includes fixture generation, page I/O, allocation and all searches.
It cannot isolate the index alone. Search wall time includes page loads.
Preparation is measured once per seed. The two shard sizes need not
rank offsets identically. Worker counts must give identical results and
diagnostics for the same shard size. This test uses generated rasters
and exercises neither codecs nor native verification.

### Encoded verification and budget comparison

```sh
cargo run --release --locked -p uncopy-core --example spatial_library_bench -- --native
```

This separate run encodes the same two 32-file libraries and their queries
with FFV1. It checks every scheduled raster against the originals, including
the last occurrence at EOF. CI uploads `spatial-native-library.csv`. The
baseline and wide runs verify the entire retained list. The prioritized
run spends twelve attempts on the reordered wide list. The gate compares
the complete native reports and normalized timestamps at shared offsets.
The CSV reports target decoding, refinement, verification wall time and
reordering separately. The query decode is shared across the three trials.

Additional independent controls require a recovered quarter turn, rejection
of a shared static background with unrelated center motion, copied anchors,
frozen and nearly frozen clips, and a one-frame shift. Duplicating frames
at 8 fps tests insufficient coverage and multiple passing assignments.
A missing file followed by a valid one tests failure isolation.

### Search selected video windows

This research example uses a private cache and prints diagnostic text.
In PowerShell, from the repository root with FFmpeg on PATH, run the
following with a five-second query and two targets of at least 30 seconds.

```powershell
cargo build --release --locked -p uncopy-core --example spatial_library_search
$query = Read-Host "Query video"
$first = Read-Host "First target"
$second = Read-Host "Second target"
$cache = Join-Path $env:LOCALAPPDATA "uncopy-spatial-research"
& .\target\release\examples\spatial_library_search.exe $cache 96 12 $query 0 20 $first 0 120 $second 0 120
```

The first three arguments are the cache directory, long-edge pixels
(64, 96 or 128) and maximum native attempts (1–256). Supply one query
and one or more targets as groups of path, starting seconds and 4 Hz
sample count. Query length is 5–32 samples. Targets must cover at least
the query length and may contain up to 8,192 samples each. The example
holds one scheduled window at a time and uses 64-sample cache batches.
A requested scheduled window beyond EOF fails. Each target has a one-based
file ID in argument order.

The example uses eight pages per shard, four candidates per target,
256 globally and 256 dense native frames per attempt. It reads the full
source content again before printing results. Rerunning the same command
can reuse pages and rasters. Native verification always runs afresh.
Report assignments, geometry and actual query and paired target PTS
separately from the scheduled offsets. Check omitted counts, unaligned
starts, failures and skipped attempts. No result can establish absence
of shared content. Keep caches and decoder diagnostics private.

The generated CI smoke test passes `--library-example` and the executable
path to `tools/spatial_cache_bench.py`. It requires cold/warm candidate
and native output equality, both expected occurrences, no accepted
unrelated target, and zero scheduled decodes on the warm run.


## Resumable decoder checkpoint benchmark

Compare ordinary decoding with isolated fresh checkpoint caches, then verify
each warm scan against its cold reference. Use a release executable, FFmpeg and
ffprobe on PATH. The tool does not control OS file caches or competing workloads.

```powershell
python tools/checkpoint_benchmark.py --uncopy target/release/uncopy.exe --output-dir bench --generated --seconds 5 --preset quick --progress
```

Presets: quick (ordinary and continuous B4, one repeat, four passes);
standard (ordinary, segmented B4 and continuous B4, one repeat, six passes);
exhaustive (ordinary and segmented/continuous B1/B4, two repeats, twenty
passes). Override repeats explicitly if needed. Alternatively use
`--profiles segmented:1 continuous:4`. Presets and explicit profiles are
mutually exclusive with legacy `--batch` and `--continuous` flags.

For a real-media quick test, replace `--generated --seconds 5` with
`--library PATH --seconds 60`. Automatic selection uses a conservative
H264 MP4 metadata prefilter, two files and a 65–180 second duration range
by default. It cannot certify eligibility; the actual decoder and evidence
gates remain authoritative. Use `--count`, `--min-duration`, and
`--max-duration` to change selection, or pass explicit file paths after
`--` instead.

The summary is updated atomically after each pass. `status: running` and
`valid: false` indicate an unfinished suite, not necessarily a failed
pass. Inspect individual problems. The rough remaining time uses measured
cold/warm pass costs, including hashing and validation, with phase medians
for profiles not yet measured. It is not a guarantee and does not include
setup or all report-writing overhead. A complete valid suite has exact
matching evidence and fingerprint-payload parity within each trial.
Keep input paths, logs and reports private. Do not compare concurrent runs
as controlled performance measurements.


Compare two completed benchmark suites (the summary files and their
adjacent per-pass JSON reports must be retained):

```powershell
python tools/checkpoint_compare.py path/to/baseline/summary.json path/to/candidate/summary.json
```

The comparator requires identical input hashes and sizes, tool versions and
pinned FFmpeg/ffprobe binary hashes, platform, checkpoint settings, repeat count
and complete profile matrices. Legacy summaries lacking exact binary hashes
must be regenerated. It independently checks each suite against its first
ordinary cold pass, then compares each cross-build pair, invariant counters
and complete recorded fingerprint payload digest multisets. It also checks
report/summary decode counters and rejects zero-decode cold or fresh-decode
warm claims before showing timing comparisons. Generated
controls use their known fixture names rather than their temporary directory
paths. Exit 2 means incomparable or incomplete input; exit 1 means parity
failed; exit 0 means the compared evidence and recorded payload digests agree.
Timing comparisons include each build's own ordinary baseline and are
observational, not controlled hardware performance claims.


The integrated checkpoint build also accepts `--decoder-threads 1..8`.
The setting applies to every profile (including the ordinary reference)
and is included in suite provenance. Cross-build comparisons require
the same decoder thread budget. Compare different budgets as separate
experiments, not as identical-setting transport comparisons.

```powershell
python tools/checkpoint_benchmark.py --uncopy target/release/uncopy.exe --output-dir bench --generated --seconds 5 --preset quick --decoder-threads 4 --progress
```

The generated quick suite covers four passes and is also run in Linux CI.


### Focused integrated checkpoint matrix

Use one selected input set to compare ordinary and continuous decoding,
each with one and four input decoder threads. The default is eight
passes (four cold and four warm); an optional older checkpoint-enabled
`--reference` executable adds ordinary and continuous one-thread
profiles for twelve passes. Every pass uses an independent profile cache
and must agree with the first ordinary reference in exact evidence,
diagnostic/invariant counters and recorded fingerprint payload digests.
A failed pass stops the matrix. Interrupted and failed summaries cannot
be mistaken for complete valid suites.

```powershell
python tools/checkpoint_matrix.py --uncopy target/release/uncopy.exe --output-dir bench --generated
```

For real media use `--library PATH` instead of `--generated`; default
windows are 60 seconds for real inputs and five seconds for generated
fixtures. The same conservative selection limits apply. Use `--threads`
(2–8), `--jobs`, `--batch` and `--repeat` as appropriate. All input and
executable hashes are checked around each pass. Reports remain local.
Timing is observational; do not infer controlled acceleration from
concurrent workloads or a single pair of short inputs.


### Real checkpoint interruption and fragmented recovery gate (#90)

The recovery gate runs the actual CLI, not a decoder shim. It uses a fresh
private run directory for each case and never changes source media or an existing
cache. Install FFmpeg/ffprobe and Python `psutil` (for process-tree sampling and
Windows termination). From a release build, run:

```powershell
python tools/checkpoint_recovery_gate.py --uncopy target/release/uncopy.exe --output-dir bench --generated
```

This produces separate 65-second H.264 fractional-CFR controls with and without
black borders, using short and long GOPs respectively. For a representative
Windows check, replace `--generated` with two or more explicitly selected local
CFR H.264 MP4 paths, preferably one with stable borders and one without. They
are checked independently. The default window is 30 seconds for explicit files;
use `--seconds 5` or another suitable size to ensure at least five windows.
The header prefilter limits inputs to eligible CFR metadata and 30 minutes;
actual decode timestamps and overlap checks remain authoritative. Files are not
copied, moved or modified. A new run directory holds all caches and reports.

Each input gets an ordinary reference and a continuous cold checkpoint pass.
The gate blocks final fingerprint publication **only inside a separate disposable
cache**, retaining all raw records, then truncates one interior record and removes
another separated by verified records. Fragment repair must restore every other
window and launch exactly two decoders for the two gaps. Independently, the tool
terminates a newly started scanner when it observes a published checkpoint; a
proper prefix and no completed fingerprint must remain. Resume must decode only
the missing suffix plus one-second lookbehind. If the scanner finishes before
interruption is observed, the gate fails; use a longer clip or smaller windows.
Both recovery paths must complete a subsequent zero-decode warm scan.

The gate requires exact ordinary/continuous payload and evidence parity, exact
complete checkpoint file parity for the same profile, zero continuous raw-grid
spool bytes, unchanged source/executable/FFmpeg identities, exact planned logical
record writes and border replay reads (including restored records), and raw
record cleanup after successful publication. An interrupted or failed suite
never gets `valid: true`. Per-process-tree RSS and I/O counters are sampled;
shared pages may be counted twice, short-lived peaks can be missed, and logical
record bytes are not physical disk traffic. Report wall time, samples, bytes and
memory as observations, not controlled hardware performance claims. The local
summary and native logs contain diagnostics; keep them private. Generated Linux
success is not evidence that the physical Windows acceptance gate has passed.

Local Linux verification (uncopy 0.6.5 at `277e3be840abf6aedc7a07df4561c64114d2e3db`,
FFmpeg 7.1.6): both generated cases passed at batch/thread settings 1/1 and 4/4.
Each case had 14 windows, 523 selected grids, and zero continuous spool bytes
versus 6,426,624 ordinary spool bytes. Each fragmented repair restored 12
windows and decoded 96 grids in two gap sessions. The borderless case had
zero border replay; the padded case reread 2,493,487 packed bytes and wrote
381,532 bytes during fragmented repair. Actual interruptions left proper
prefixes of 1, 1, 3 and 4 verified windows, respectively; every recovery and
warm pass preserved the reference payload exactly. All warm passes had
zero decoder launches. These are generated controls, not representative
Windows or controlled throughput measurements.


### Beta.4 mixed-library performance gate

`beta4_decoder_gate.py` compares the ordinary software profile, the
automatic CPU-budget profile, and the same budget with continuous
automatic checkpoint admission. An optional older executable adds an
ordinary reference. The default is six cold/warm passes (eight with a
reference). Each profile/trial gets its own fresh fingerprint cache;
OS caches and competing workloads are not controlled.

```powershell
python tools/beta4_decoder_gate.py --uncopy target/release/uncopy.exe --output-dir beta4-gate --generated
```

For representative input, replace `--generated` with `--library PATH`.
The default selection screens up to 500 video paths in deterministic
order, chooses eight byte-distinct files lasting 30–300 seconds, and
tries to balance long checkpoint-eligible H.264 with sequential
admission candidates. It refuses an insufficient mixed set instead of
silently reducing the workload. Metadata is only a shortlist: actual
decoder admission and timestamp validation remain authoritative.
Use `--count`, `--min-duration`, `--max-duration`, `--max-probes`,
`--checkpoint-min` and `--seconds` to adjust the bounds if needed.
With `--resources`, optional psutil host monitoring and NVIDIA
device-wide observations report sampled memory/resource statistics.
Install psutil in the Python environment for host RSS observations.
Unavailable telemetry is reported as unavailable, not zero memory.

All passes must analyze the same distinct inputs, preserve exact
fingerprint payloads, evidence, invariant counters and diagnostics,
exercise both admission paths, retain a stable resolved CPU budget,
and perform zero decoding when warm. Generated controls also require
the planted excerpt localizations and no static negative matches.
The gate stops on failure and emits no aggregate on an incomplete or
invalid suite. Input and executable hashes are checked outside the
timed scans. Summary JSON omits input paths and media hashes; raw native
reports and logs are local and may contain private paths. Do not upload
those reports publicly. Use the same representative input set for
comparisons; deterministic screening is not statistical sampling.

`--repeat 2` reverses profile order for the second trial. The default
single trial is a short feedback gate, not a basis for default promotion.
Physical hardware decoder validation is separate. Passing generated
controls does not close the representative Windows release gate.

If an ordinary baseline fails on a damaged or unsupported file, retain
that failed report. Inspect its local native report and, if appropriate,
start a new workload with explicit repeatable `--exclude-file PATH`
arguments. The selector replaces excluded inputs before probing, requires
the full requested mixed input count, and records aggregate exclusion
counts without publishing paths. This is a new benchmark population,
not a successful retry of the original workload. Do not ignore decoder
errors or use this option to claim full-library correctness.


### Adversarial media segment controls

Run the three source-timestamp controls against a local CLI build:

```sh
python3 tools/test_adversarial_segments.py
python3 tools/adversarial_media.py --segment-controls --uncopy target/release/uncopy --output adversarial-segments
```

The output directory must be new. The controls compare overlapping excerpts
(`HL`), reordered scenes (`AJ`) and a unique two-second replacement (`AN`).
For each modality, `pairs.json` reports overlap with each planted segment and
flags wrong offsets, out-of-support records and overextended matches separately
from pair-level detection. The offset tolerance is a diagnostic matching
criterion, not a deletion margin. Missing or partial evidence never certifies
that material is unique or safe to remove. The nested segment results are
diagnostic; the four existing smoke controls remain the benchmark gate.


## Ordinary forward temporal evidence

Compare a candidate forward motion gate against the replay-only checkpoint
`ebd71d3`:

    python tools/ordinary_motion_guard_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy
    python tools/ordinary_motion_guard_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy --brightness-negative
    python tools/ordinary_motion_guard_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy --codec-sweep

The controls use generated independent negative and known source excerpts,
including non-native temporal phase, and check full measured-record parity
where previous true evidence exists. They verify withheld ordinary runs make
unified pair scope incomplete, not evidence of absence. See
[ordinary temporal evidence](../docs/ordinary-temporal-evidence.md).

### Bounded adaptive crop and fixed-crop signed motion

`python tools/adaptive_crop_controls.py --uncopy target/release/uncopy [--reference /path/to/prior/uncopy]` creates independent asymmetric/oriented crop+H.264, exact half-step, two-sided partial, repeated CFR, low-amplitude independent and localized unique-overlay FFmpeg fixtures. It verifies measured crop geometry/time relations, incomplete-scope telemetry, strict work ceilings and that retained repeat occurrences remain ambiguous. See `docs/adaptive-crop-recovery.md` for limits; it does not establish deletion safety.

`python tools/saturation_truncated_replay_controls.py --uncopy target/release/uncopy [--reference /path/to/prior/uncopy]` tests a previously admitted but coarse-capped replay, exact later offsets, independently generated negative, mild H.264 query and competing early/late repeat. It checks budget ceilings, completed-hypothesis reuse, worker parity and exact preservation of prior measured evidence apart from derived ambiguity.

`thumbnail_parity.py` defaults to strict cross-binary record and fingerprint
parity. The matching-accuracy gate uses the explicit `--allow-motion-filtering`
mode when comparing the signed-motion candidate to the immutable pre-feature
baseline. This still requires exact cold/warm parity within each binary,
identical fingerprint bytes and cache-corruption repair, unchanged retrieval
counters and measured planted alignments, no unrelated static matches, and a
strict decrease in off-target alternatives accompanied by withheld-motion
telemetry whenever records change. Any reselected alternative must remain in
an existing same-pair/orientation/region/rate and overlapping offset neighborhood
within one quarter second. This allowance is fixture-specific, not a general
exception to matching parity or an absence/deletion guarantee.

### Independent PCM pair-report provenance

The structural consumer `validate_pair_report.py` rejects native PCM probes
that disagree about a pair's rate or selected stream indices. When a track
inventory is reported, concrete edge observations must refer to its sole audio
stream on each side, exactly matching mono PCM s16le at the reported native
rate. Missing/unavailable inventory is not promoted to independent evidence,
and this check does not replay audio or prove continuous coverage.

### Local worker-sweep artifact replay

Before emitting an advisory recommendation, `decoder_worker_sweep.py`
now reopens every exact cold/warm scanner report and retained fingerprint
cache from the fresh sweep directory. It verifies source identity, actual
scanner counters, completed payload multiset and evidence/scope parity
against the ordinary software reference and corresponding cold pass.
Missing, aliased or inconsistent artifacts invalidate the sweep even when
the summary claims success. This is post-run artifact validation, not an
independent media decode or validation of a native Windows workflow.
