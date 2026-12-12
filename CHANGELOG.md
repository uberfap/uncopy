# Changelog

Notable user-facing changes are recorded here. Published tags are immutable.
See [GitHub Releases](https://github.com/uberfap/uncopy/releases) for earlier releases
and [the technical reference](docs/README.md) for algorithm history.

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
