# Changelog

Notable user-facing changes are recorded here. Published tags are immutable.
See [GitHub Releases](https://github.com/uberfap/uncopy/releases) for earlier releases
and [the technical reference](docs/README.md) for algorithm history.

## 0.6.0-alpha.5 — Unreleased

Candidate version on the experimental branch. Not a published release.

### Experimental acoustic matching

- Add opt-in spectral-landmark acoustic interval retrieval, bounded candidate voting and offset verification, with independent acoustic evidence and persistent cache support.
- Measure short, noisy, interrupted and re-encoded audio against generated positive and negative controls. Shared audio alone is not evidence of shared footage or track equality.
- Associate independent audio and video reports using explicit stream origins where available.

### Experimental visual matching

- Add independent photometric, reverse-playback, fixed-angle center rotation and local-region search passes.
- Extend cropped and padded footage discovery, including joint crop/playback-rate experiments.
- Discover translated overlaps and fixed half-size and three-quarter-size insets, with RGB and temporal motion corroboration.
- Bound local target indexes in shards while retaining eligibility for cross-shard comparisons. Prioritize rare descriptors and target diversity, isolate incompatible patch scales, and screen weak candidates before expensive geometric refinement.
- Add integral RGB sums, deterministic hash-based hypothesis accumulation and detailed local retrieval workload/timing diagnostics.
- Keep the new visual passes opt-in and separate from ordinary evidence, timeline reconstruction and desktop review.

### Validation and known limitations

- Generated transformation matrices, multi-shard tests, mixed-library stress fixtures and worker-count parity checks cover the new passes.
- The 18- and 22-file mixed-library controls retained all 12 intended relationships. The 50-file run retained 10 of 12, with two shifted-inset misses also present in the prior experimental baseline. Ordinary evidence was unchanged in these comparisons.
- At the measured intermediate optimization revision, local-stage elapsed time fell by roughly 25–30% across the three small synthetic libraries. Natural-footage accuracy and large-library throughput remain unestablished.
- Repetitive descriptors, bounded admission, unsupported spatial transformations and incomplete content/track coverage remain limitations. Missing matches are inconclusive; matches do not authorize file deletion.
- Final release acceptance requires a green exact candidate revision, package verification, review of evidence/schema compatibility, and documented outstanding experimental limitations. Registry publication is a separate verified step.

- Prefer document-isolated local target shards (16 files per shard where possible); expose `--local-shard-files` for tuning. On the 50-file synthetic library this recovered one previously missed relationship (11/12), at the cost of roughly twice the posting visits. Across four stress libraries the measured result is 32/33 intended relationships and zero of 2,104 designed negative pairs flagged. These are synthetic controls, not a population-wide accuracy estimate.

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
