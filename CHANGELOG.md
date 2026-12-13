# Changelog

Notable user-facing changes are recorded here. Published tags are immutable.
See [GitHub Releases](https://github.com/uberfap/uncopy/releases) for earlier releases
and [the technical reference](docs/README.md) for algorithm history.

## 0.6.0-alpha.6 — Unreleased

Research branch for a dedicated higher-resolution spatial feature engine.
- Add a separate bounded grayscale frame probe at 64/96/128 pixels and deterministic multiscale corner/normalized patch descriptors. These are frame-level proposals only; no spatial interval matching, persistent feature cache or verified presentation timestamps yet.

- Add bounded mutual nearest-neighbor spatial descriptor retrieval with ambiguity rejection, optional orthogonal descriptor comparison, and deterministic two-point similarity consensus with outlier rejection and least-squares refinement. Require spatially distributed support in both rasters; reject duplicate-position support. No temporal matching or verified shared-footage verdict is emitted.
- Add a dedicated generated raster benchmark measuring estimated geometry against known scale, rotation and translation at 64/96/128 pixels. The initial upright profile recovered 57/72 intended transformations and produced no fit for nine unrelated controls. The quarter-turn profile recovered 63/72 (all nine 90-degree cases, but lost three upright combined-transform cases); either profile covered 66/72, with no unrelated proposals in either profile. These results are synthetic frame-level measurements, not library recall.

- Add gradient-oriented patch extraction and distributed pixel-domain geometry verification, plus an automatic upright-first, gradient-oriented fallback. Generated raster cascade: 72/72 correct positive fits; MPEG-4 constant-frame codec experiment: 67/72; no incorrect accepted fits or unrelated proposals among nine negative controls per experiment. The five codec misses are combined transforms. No temporal or library-wide matching is implemented.

- Add fixed-geometry verification across caller-aligned sequences, requiring distributed spatially consistent frame changes and rejecting frozen or contradictory transitions. This is a bounded normal-rate sample corroboration API, not automatic interval discovery. Add generated moving-raster and encoded-sequence controls.

- Add bounded automatic normal-rate query containment search on already sampled 4 Hz rasters. Search every eligible offset with up to three anchor comparisons, reuse lazily extracted descriptors, and require full-query geometric and temporal corroboration. Report sampled timestamps and repeated occurrences. Add paged search with overlapping target pages, unique candidate starts, and explicit limits (32 query samples, 256 target samples per page, 8,192 per paged target). Synthetic controls include a five-second excerpt repeated twice, an isolated matching-frame decoy, frozen inputs, and a separately encoded target with an unknown start. This is not a persistent index, measured PTS decoder, or library-wide retrieval engine.

- Add optional page-local descriptor-posting retrieval with explicit per-page candidate budgets and counters. Keep exhaustive search as a reference. A two-occurrence synthetic five-second query retained exact match evidence at 16 of 62 eligible starts; full-budget ranked search equals the exhaustive report. Add batched 4 Hz FFmpeg raster decoding (up to 64 samples per subprocess), with explicit short-output errors, and a real-video `spatial_search_bench` example comparing both search modes on identical rasters. Ranked recall and runtime on natural footage remain unmeasured.

## 0.6.0-alpha.5 — 2026-12-13

Experimental discovery prerelease. The independent acoustic and transformed-visual passes are opt-in.

### Experimental acoustic matching

- Add opt-in spectral-landmark acoustic interval retrieval, bounded candidate voting and offset verification, with independent acoustic evidence and persistent cache support.
- Measure short, noisy, interrupted and re-encoded audio against generated positive and negative controls. Shared audio alone is not evidence of shared footage or track equality.
- Associate independent audio and video reports using explicit stream origins where available.

### Experimental visual matching

- Add independent photometric, reverse-playback, fixed-angle center rotation and local-region search passes.
- Extend cropped and padded footage discovery, including joint crop/playback-rate experiments.
- Discover translated overlaps and fixed half-size and three-quarter-size insets, with RGB and temporal motion corroboration.
- Bound local target indexes in shards while retaining eligibility for cross-shard comparisons. Prefer at most 16 files per shard, configurable via experimental `--local-shard-files`. Prioritize rare descriptors and target diversity, isolate incompatible patch scales, and screen weak candidates before expensive geometric refinement.
- Add integral RGB sums, deterministic hash-based hypothesis accumulation and detailed local retrieval workload/timing diagnostics.
- Keep the new visual passes opt-in and separate from ordinary evidence, timeline reconstruction and desktop review.

### Validation and known limitations

- Generated transformation matrices, multi-shard tests, mixed-library stress fixtures and worker-count parity checks cover the new passes.
- The generated visual transformation matrix covered 24/24 positive cases across its tested profiles and flagged no designed negative case (5 controls). The acoustic matrix's signal-aware profile detected 6/6 challenging excerpts versus 4/6 in the baseline; no designed negative pair was flagged among 35 controls. Cold/warm acoustic evidence and serial/parallel verification evidence were identical in these tests.
- At the measured intermediate optimization revision, local-stage elapsed time fell by roughly 25–30% across the three small synthetic libraries. Natural-footage accuracy and large-library throughput remain unestablished.
- Repetitive descriptors, bounded admission, unsupported spatial transformations and incomplete content/track coverage remain limitations. Missing matches are inconclusive; matches do not authorize file deletion.
- The validated candidate passed all four CI workflows, including ordinary evidence parity against published alpha.4 in 41 generated pair/sampling combinations. The publication workflow reruns the release gates on main. Registry publication is a separate verified step.
- The preferred 16-file target shard cap recovered one previously missed relationship on the 50-file library (11/12), at the cost of roughly twice the posting visits compared with the earlier one-shard optimization. Peak indexed postings fell from 203,252 to 80,449; this is not process memory. Across four stress libraries the measured result is 32/33 intended relationships and zero of 2,104 designed negative pairs flagged. The remaining known miss is recovered in isolation and with an 8- or 4-file shard cap on the same library (12/12). The 8-file option used 1.175 s locally versus 0.734 s for 16 files, with no designed negatives and unchanged ordinary evidence; this is a measured higher-recall alternative, not a general accuracy guarantee. All figures describe synthetic controls at validated checkpoints, not a population-wide accuracy estimate.

## 0.6.0-alpha.4 — 2026-12-12

- Validate evidence, detail and log destinations before visual scans; preserve create-new protection at export.
- Handle closed terminal pipes without panicking or losing requested evidence and native logs; report other output errors.
- Bound stalled visual and normalized-audio decoding with progress-based watchdogs, and apply fixed timeouts to metadata and single-frame requests.
- Restrict core FFmpeg input protocols to local files. Timeouts reject visual fingerprints rather than caching them as complete evidence.
- Reject non-Unicode native paths before creating schema-1 evidence. Reviewers reject potentially ambiguous legacy path strings and duplicate video identities.
- Extract the schema-1 reader, grouping and bounded local preview helpers into the unpublished `uncopy-review` crate, shared by both GUI applications.
- Enforce Tauri Rust formatting and strict Clippy, run desktop compatibility checks on CLI report changes, and test the actual CLI exporter against the shared reader.
- No intended matching, fingerprint cache or review schema changes. Experimental acoustic retrieval is not included in this release.

## 0.6.0-alpha.3 — 2026-12-12

- Publish `uncopy-core` and the CLI package `uncopy` on crates.io.
- Rename the Cargo package `uncopy-cli` to `uncopy` without changing the executable name or CLI commands.
- Include package-specific README and license files, a Rustdoc example and versioned core dependency.
- Add workspace archive validation and an opt-in Trusted Publishing workflow.
- No intended matching, evidence schema or cache format changes.

## 0.6.0-alpha.2 — 2026-12-12

- Integrate the Tauri/Svelte desktop reviewer, synchronized playback, comparison tools, audio audition and quality diagnostics.
- Save and restore review sessions locally; validate portable review imports across versions.
- Add opt-in high-resolution visual verification with timing, geometry, motion and descriptive corroboration hints.
- Bind verification sidecars to the exact evidence report with BLAKE3.
- Preserve all matching evidence and invariant counters on the real-library regression benchmark.

## 0.6.0-alpha.1 — 2026-12-12

- Add opt-in micro sampling for short-support excerpts.
- Preserve earlier alignment grouping, fingerprint caching, timestamp recovery and deterministic matching optimizations.
