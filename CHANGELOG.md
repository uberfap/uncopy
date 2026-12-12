# Changelog

## Unreleased

- Reject existing or conflicting evidence output paths before visual scanning.
- Preserve evidence and log export when terminal output is closed; report other output errors without panicking.
- Run desktop compatibility checks when CLI report code changes.

Notable user-facing changes are recorded here. Published tags are immutable.
See [GitHub Releases](https://github.com/uberfap/uncopy/releases) for earlier releases
and [the technical reference](docs/README.md) for algorithm history.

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
