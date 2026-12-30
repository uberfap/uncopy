# Unified pair report — beta.1 contract

Status: initial implementation on the beta branch, not a shipped or frozen schema. The existing
visual and acoustic JSON formats remain separate and unchanged. The new
`analyze-pair` text preview is not a parser contract. The machine-readable export is described below.

## Identity and scope

Use a distinct top-level format discriminator (`uncopy.pair-analysis`) and integer schema version. Include Uncopy version,
the explicitly selected left/right canonical paths and their content
digests, byte length where available, and requested stage profiles and
budgets. Require lossless path serialization or reject unsupported path
encoding before publication. Bind evidence to these source versions,
not simply to matching path text. Revalidation detects current changed
content but is not a guarantee against transient concurrent edits.

Every stage should distinguish not requested, unavailable/error,
completed within profile, and incomplete due to reported limits/issues.
A successful invocation is not an exhaustive search guarantee. Keep
unknown numeric fields null rather than zero, and distinguish an empty
successful stream inventory from an unavailable inventory. Record issues
and suppressed searches; do not silently discard failures.

## Evidence namespaces

| Section | Required content and restrictions |
| --- | --- |
| Exact | Byte-identity evidence and original group provenance. No storage-reclamation claim. |
| Ordinary visual | Original record index, orientation/direction, two interval extents, paired PTS, transform, rate, crop/region, motion/error/review and ambiguity. Existing match semantics unchanged. |
| Acoustic intervals | Original record index and direction, decoded PCM intervals and verification counters. Not per-track identification or native video PTS. |
| Spatial | Explicit experimental profile and budgets; ranked proposals separate from checked outcomes. Verified assignments retain query and target integer PTS/time base, similarity model, native offset, raster profile and strict checks. Rejected, unaligned, failed and skipped candidates remain distinct. Sparse samples do not certify continuous coverage. |
| Stream inventories | Absolute container stream index, kind, codec, optional reported duration, attached-picture role, optional rate/channels/layout. No metadata equality implies content equality. |
| Decoded audio streams | Per-stream decode result and decoded f64 PCM SHA-256, rate, channel count, layout evidence, and all directly equal counterpart indices. No timestamp, packet or metadata preservation claim. |
| Directional assessments | Observed/unconfirmed/ambiguous extents per modality and potential track counterparts with explicit unknowns. No transitive inference, or proof of uniqueness from a missing candidate. |

Indices in a coverage span must resolve within its own evidence namespace;
do not conflate visual indices, acoustic indices, stream indices or
spatial candidate indices. Preserve the original direction rather than
silently inverting an asymmetric transform. Never add visual and audio
seconds together. Unknown duration means no coverage fraction.

## Track conclusions

The first stream-content profile is decoded audio sample equality;
layout unknown is a separate weaker observation. Include direction-specific
no-equality-reported and incomplete states. A different sample hash may
still represent re-encoded, trimmed, shifted or modified shared audio.
A missing same-kind stream is a metadata observation, not proof that its
content cannot appear elsewhere. Whole-file byte equality is a separate
case. Subtitle, attachment, additional video and data content comparisons
are not implemented by this profile and must remain unverified.

## Publication and tests

- Use an explicit new output option/format, never reinterpret old reports.
- Preflight destination before expensive work; never overwrite existing
  files or source media. Use same-directory temporary output and atomic
  no-clobber publication where supported. Fail closed on invalid evidence.
- Check current source identity before export; document race limitations.
- Deterministic serialization and finite numeric validation, including
  paths with quotes, Unicode and control characters.
- Round-trip or independent parser tests for exact-only, embedded visual
  and spatial excerpts, reordered audio tracks, missing track inventory,
  incomplete analysis, invalid indices, and stale source identity.
- Require strict preservation of alpha.9 ordinary evidence on Linux and
  Windows. No promotion of experimental profiles without measured positive
  and hard-negative controls. No automatic deletion or keep-one verdict.
- Treat schema stability as an RC.1 freeze gate, not a promise about this
  draft. Beta.2 may add the desktop view after the contract is implemented.

## Implemented exporter checkpoint

`analyze-pair --json-report FILE` emits format `uncopy.pair-analysis`,
schema 1. Visual/acoustic reports are embedded as `visual.evidence` and
`acoustic.evidence`, preserving their original match arrays and meanings.
`direct_records` identifies selected records and direction; coverage indices
refer to the corresponding nested legacy `matches` array. The new exporter
uses serde_json and same-directory tempfile no-clobber publication.
It revalidates the sources before export and before publishing. Legacy
exporters retain their existing formats. Unknown numeric fields retain null
semantics; the Python validator checks coverage continuity for every direct
record, stream roles, decoded sample equality in both directions and native
assignment budgets. It does not recompute diagnostic scores. Compact,
buffered output reduces disk usage. The exporter still materializes the
envelope and coverage references in memory. Highly overlapping records can
produce many references. Keep the original JSON for reviews keyed to its
exact bytes. Regeneration or whitespace changes produce a different key.

Experimental spatial CLI uses an explicit left/right scheduled window,
64-pixel long edge, at most four candidates, 256 target native frames by default and
sequence+dense profile. The target sample count is required (5–4096,
at least the query count); query defaults to 20 samples, both starts to
zero. Native timestamps are exact normalized filter PTS with time bases;
model coordinates refer to decoded aspect-preserving grayscale rasters.
The report includes best and rejected assignments and model diagnostics,
not every tested alignment or original descriptor feature. No continuous
coverage is inferred. This is not a full-video spatial search.

Example: `uncopy analyze-pair a.mp4 b.mp4 --visual --audio --audio-tracks 8 --json-report pair.json`.
For an explicit spatial window add `--spatial-cache CACHE --spatial-target-samples 80`.
Exact-only, stale-snapshot, and generated native-assignment regressions are
included. Independent subtitle and attachment content matching remains pending.

A high-frame-rate target may exhaust a consecutive native frame budget
before the last query sample. `--spatial-target-frames N` explicitly sets
that budget (5–256, at least the query sample count). Shorten the query
for high-rate targets when 256 frames cannot cover its time extent.
An unaligned result is inconclusive; inspect native target timestamps
and shortlisted offsets before interpreting a missed occurrence.

Native alignment offsets are relative to the actual query frame timestamps,
not necessarily the requested query start. A query may start at nonzero
normalized PTS even when its requested window starts at zero. Inspect
`query_times` and `target_times` together when interpreting an occurrence.
The high-rate regression compares the former 128-frame budget (unaligned)
with the new default 256-frame budget (verified at the planted offset),
without altering pixel or motion acceptance criteria.

## Pair execution profiles

`--visual-cache DIR` reuses strict ordinary visual fingerprints (including
compatible caches from `find-excerpts`); `--audio-cache DIR` enables strict
acoustic interval caching. Use distinct directories for different modalities.
`--jobs 2` and `--audio-workers 2` allow both selected files to be processed
concurrently. `--hwaccel cuda` (or another supported backend), `--scale-first`
and `--recover-partial` apply only to ordinary visual decoding. Requested
hardware acceleration is not proof of actual GPU decoding. Experimental
hardware/scale profiles have separate fingerprint cache identities.
The outer snapshot remains strictly source-bound. Cache hits avoid fingerprint
decoding, not all hashing, matching or decoded track comparisons.
The visual execution object records requested hardware and cache counters.

## Review partition and independent consumer validation

The optional visual `review` object partitions original direct record
indices into priority (no higher-ranked overlap), competing and unranked.
Ties, disjoint lower-ranked alignments and all competing records remain
available. It is a presentation aid, not confidence, unique occurrence
selection or changed coverage. The CLI shows up to 20 priority-first
records by default; `--all-alignments` restores the full text listing.

Run `python tools/validate_pair_report.py pair.json` to check the schema,
source identities, directional evidence references, coverage accounting,
review partition, native timestamp assignments and stream references.
This standalone consumer does not read media or establish source freshness,
match correctness or completeness. It accepts older schema-1 reports
without the additive review partition and rejects unsupported versions.

## Experimental CUDA thumbnail profile

`--hwaccel cuda-thumbnail` requests CUDA hardware surfaces, Lanczos
`scale_cuda` to 64×64 NV12, then `hwdownload` before the existing timestamp
selection and RGB conversion. It transfers all decoded frames at thumbnail
size, not full resolution. The software and ordinary `cuda` profiles are
unchanged. This is a separate cache identity and resampling profile, not
bitwise evidence parity. Requires a compatible NVIDIA driver, codec and
FFmpeg build with `scale_cuda`. Unsupported hardware, pixel formats or
rotation/filter chains may fail; there is no silent substitution of a
software fingerprint into this namespace. Inspect issues and partial inputs.
`--scale-first` has no effect on its filters; omit it when benchmarking.
The profile does not accelerate spatial native verification or audio.

Use `python tools/decoder_benchmark.py --uncopy EXE --output-dir RESULTS
--jobs 4 --warm a.mp4 b.mp4` after other scans stop. Each combination uses a
fresh cache and records timings, issues, original reports and exact evidence
comparisons. Provide a small labeled positive/negative subset, not an entire
library. A different evidence result needs review; do not promote this profile
on speed alone. GPU execution cannot be validated on the standard CI runners.


When software is requested the harness runs it first, regardless of option
order. Use `--` before input paths when they follow a variable-length option
such as `--profiles software cuda` or `--jobs 1 2`. A nonzero exit flags
execution failures, incomplete inventories, evidence differences from the
reference, or decoding on a warm pass. Inspect each row’s `problems` and
the local JSON and logs. A change in evidence requires review and does not
by itself prove either profile is more accurate. A GPU-only selection has
no software comparison. Each finished pass is checkpointed independently.

## CUDA surface recovery and diagnostics

For ordinary visual scans or pair analysis, opt into `--hwaccel cuda-fallback`
to restart a file in software after FFmpeg exits unsuccessfully with
`No decoder surfaces left`. The hardware prefix is discarded before a new
software process starts at the beginning. An invalid NAL diagnostic alone,
a timeout or an unavailable device does not select this retry. Existing
timeline recovery and explicit partial recovery still apply. A failed
restart is a scan issue. Partial results remain incomplete.

Completed hardware fingerprints share the ordinary CUDA key. Retained
software restarts bypass cache writes, even when complete. Expect those
files to be decoded again on a warm scan. The visual report's additive
`decoder` object records the requested policy and a `software_fallbacks`
list with path, reason and cache status. Pair JSON includes it under
`visual.evidence`. Requested acceleration is not proof of GPU execution.

For comparisons use the three strict profiles. Choose two to six short
representative files, including a known relationship and a source that hit
the surface error. Keep damaged bitstreams in a separate recovery test.
The benchmark hashes the executable and selected files outside each timed
pass and stops on a change. A cold pass starts with an empty Uncopy cache.
It does not flush the operating system file cache. The recorded sampled
throughput includes retry work and is distinct from retained samples.

Each ordinary matching pass reports `suppressed_band_histogram`. Entry K
counts oriented sample queries that lost K of their four bands to the
posting cap. Weight each entry by K and sum to recover the suppressed
lookup total. `fully_suppressed_samples` counts positions losing every
band under every orientation. Neither quantity measures missed matches.
A surviving band may still retrieve a vote. The posting limit and
verification thresholds are unchanged.

### Visual boundary support

`visual.boundary_support` is an additive diagnostic in schema version 1.
For each direct record index, it gives the first and last aligned visual
sample timestamps on the requested left and right sides, and the estimated
leading/trailing extents beyond those sample timestamps. The original
estimated intervals, evidence indices and coverage fields are unchanged.
`unavailable` means the aligned timestamps could not support the diagnostic.
The first and last samples do not establish continuous coverage between
them or verify any extrapolated edge. This field is not a deletion margin.

Opt in with `analyze-pair --visual --probe-visual-edges --json-report FILE`.
`visual.native_edge_probes` checks up to two nonambiguous, full-frame,
zero-offset, normal-rate identity matches. Each probe reads at most 16
consecutive native frames per file and compares paired normalized timestamps
and 128-pixel grayscale rasters. It reports the first observed difference
following an equal anchor, only the checked horizon if no difference was
observed, or an explicit inconclusive status. An observed difference strictly
inside an estimated record can shorten that record in the separate
`visual.probe_capped_coverage` view. The original intervals and coverage
are preserved. No result or inconclusive evidence never extends or shortens
a record. Other records remain estimates and can still cover the same region.
This does not certify full-resolution color, continuous duration, or safe
removal. Transforms, nonzero offsets and unpaired timestamps are excluded.

The desktop pair reviewer presents the reported sample anchor, last equal
checked raster and first observed difference (or inconclusive result), and the
separate probe-capped visual timelines. It reconstructs the eligible record
selection and anchor from the original aligned timestamps and validates the
cap cross-references and every contributing interval. The keep-one panel
presents a separate capped footage estimate without changing the original
retention calculations. This checks report consistency, not source pixels.

For a local producer-to-desktop check, reuse the byte-verified A/N fixtures
from `tools/adversarial_media.py --smoke`. Generate a report in each file
order with `analyze-pair --visual --probe-visual-edges --json-report FILE`,
then run `node --experimental-strip-types desktop/tests/check-generated-pair.mjs FILE --native-visual-splice`
from the repository root. This checks the planted 7-second difference and
separate capped evidence while retaining the original estimates.

### Acoustic boundary review

Opt in with `analyze-pair --audio --probe-audio-edges --json-report FILE`.
The additive `acoustic.pcm_edge_probes` object records bounded native
sample comparisons near estimated trailing edges. It uses the decoded
PCM ordinal timeline of the acoustic report, not container PTS, and
requires one same-rate mono `pcm_s16le` stream per file, an exact native
sample offset and an informative equal anchor. No resampling or offset
search is performed. At most two records among the first 16 are probed;
both half-second windows must fit in the first 30 seconds.

An observed first unequal sample strictly inside both estimated
extents can shorten only that record in the separate
`acoustic.probe_capped_coverage` view; other records, raw acoustic
evidence and original coverage are preserved. Inconclusive, no
difference, over-budget and unprobed records are not capped. Native
sample disagreement is not a classification of unrelated audio and
this view does not certify continuous coverage, timing, metadata,
or safe removal. See [the PCM probe contract](pcm-edge-probe.md).

The desktop pair reviewer presents the original perceptual estimate alongside a
separate native PCM edge review when present in the report. It validates the
record indices, paired sample ordinals, bounded window and cap coverage before
showing the first observed difference and the two probe-capped timelines. The
retention panel shows the capped sound estimate separately; its original
retention calculations are unchanged. Reports without this optional extension
retain their existing presentation.
