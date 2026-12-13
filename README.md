# Uncopy

**Find duplicated footage, not just duplicated files.**

[![CLI on crates.io](https://img.shields.io/crates/v/uncopy?label=uncopy)](https://crates.io/crates/uncopy)
[![Core on crates.io](https://img.shields.io/crates/v/uncopy-core?label=uncopy-core)](https://crates.io/crates/uncopy-core)
[![Downloads](https://img.shields.io/crates/d/uncopy?label=downloads)](https://crates.io/crates/uncopy)
[![API documentation](https://docs.rs/uncopy-core/badge.svg)](https://docs.rs/uncopy-core/0.6.0-alpha.3/uncopy_core/)
[![Release](https://img.shields.io/github/v/release/uberfap/uncopy?include_prereleases&sort=semver&label=release)](https://github.com/uberfap/uncopy/releases)
[![Rust checks](https://github.com/uberfap/uncopy/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/uberfap/uncopy/actions/workflows/ci.yml)
[![Desktop preview](https://github.com/uberfap/uncopy/actions/workflows/desktop-preview.yml/badge.svg?branch=main)](https://github.com/uberfap/uncopy/actions/workflows/desktop-preview.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-orange?logo=rust)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

[Quick start](#quick-start) · [Features](#features) · [Desktop](#desktop-reviewer) · [Rust API](#rust-api) · [Documentation](#documentation)

Uncopy is a local, read-only media deduplication toolkit written in Rust. It
finds byte-identical files, visually similar videos and shared excerpts across
different cuts, resolutions, orientations and playback speeds. Use the CLI to
scan a library, the desktop reviewer to inspect the evidence, or
`uncopy-core` to embed the engine in your own Rust application.

> **Alpha software.** Matching results are candidates for review, not deletion
> instructions. Uncopy does not automatically delete, move or modify source media.

## Features

| Capability | Description |
| --- | --- |
| Exact duplicates | BLAKE3 content hashing, including renamed files |
| Visual duplicates | Find resized and re-encoded videos |
| Excerpt detection | Match short clips inside longer recordings |
| Orientation | Quarter-turn rotations and horizontal, vertical and diagonal reflections |
| Spatial changes | Black-border normalization; opt-in crop, overlay, fixed-angle rotation and local-region matching |
| Time changes | Opt-in constant-rate and reverse-playback matching; reconstruction of edited timelines |
| Acoustic discovery | Experimental independent acoustic interval retrieval |
| Short clips | Dense sampling and experimental sub-second matching |
| Verification | High-resolution gradients, timing and spatial refinement, local motion consistency |
| Review | Synchronized playback, comparison tools, audio audition and persistent annotations |
| Performance | Parallel decoding and matching, SIMD distance checks and reusable fingerprint caches |
| Export | Versioned JSON evidence, review sidecars and diagnostic logs |

Crop, overlay, rate, micro-excerpt, photometric, reverse, rotation and local-region
detection are bounded experimental modes, not exhaustive searches over every
combination of transformations. Experimental standalone acoustic retrieval
reports evidence independently of the visual engine. Shared audio is not visual
match evidence.

## Quick start

### Install with Cargo

Install current stable [Rust](https://rustup.rs/). Install
[FFmpeg](https://ffmpeg.org/download.html) and make sure `ffmpeg` and
`ffprobe` are on PATH for media analysis. Exact file scanning does not require FFmpeg.

```sh
cargo install --locked uncopy --version 0.6.0-alpha.3
uncopy --help
```

Alternatively, build a release from source by selecting a published Git tag,
or build the development version from `main`:

```sh
git clone https://github.com/uberfap/uncopy.git
cd uncopy
cargo install --locked --path crates/uncopy-cli
```

Source releases are available through [GitHub Releases](https://github.com/uberfap/uncopy/releases).
The CLI and core library are published on [crates.io](https://crates.io/crates/uncopy).
The explicit version selects the most recently verified registry release.
New GitHub source releases may precede their crates.io publication; see the
[release notes](CHANGELOG.md).

### Scan a library

```sh
# Exact duplicate files
uncopy scan ./Videos ./Backups

# Visually similar full-length videos
uncopy similar-videos ./Videos

# Shared video intervals, including rotated and reflected excerpts
uncopy find-excerpts ./Videos

# Reconstruct common and unmatched sections of two edits
uncopy compare-timelines original.mp4 alternate-cut.mp4
```

Use a fingerprint cache for repeated visual scans. Dense sampling improves
coverage of short clips; micro sampling additionally enables stricter
short-support verification.

```sh
uncopy find-excerpts --sampling micro --cache-dir ./uncopy-cache --summary --json-report evidence.json ./Videos
```

Add `--detail-report detail.json` to the same invocation to produce optional
high-resolution verification evidence for the top-ranked alignment of each
direct pair. Reports are create-only: choose new output filenames for new scans.
See the [technical guide](docs/README.md) for all scan modes and limitations.

### Experimental discovery (alpha.5 candidate)

The following commands require the alpha.5 source candidate or a later release
that includes these options. They are not available in the alpha.3 registry
installation shown above.

```sh
uncopy find-excerpts --sampling dense --photometric-search --reverse-search --rotation-search --local-search --local-shard-files 16 --cache-dir ./uncopy-cache --summary --json-report experimental-visual.json ./Videos
uncopy find-audio --signal-aware --consolidate --cache-dir ./audio-cache --json-report experimental-audio.json ./Videos
```

These modes are opt-in. The independent experimental collections are not yet
fully supported by the desktop viewer or ordinary timeline reconstruction.
Inspect their JSON diagnostics for suppressed hypotheses, budget limits and
incomplete evidence. Signal-aware acoustic verification is experimental and may
increase false positives outside generated tests. Neither a positive nor a
missing match establishes whether one file can replace another.

## Desktop reviewer

The redesigned desktop preview uses a Rust/Tauri backend and Svelte frontend.
It opens a CLI evidence report and provides:

- Linked playback, zoom, pan, native frame stepping and filmstrips.
- Side-by-side, wipe, overlay, blink and difference comparison.
- A/B audio audition and waveforms.
- Sampled source-quality and edge-detail diagnostics.
- Matching verification evidence, notes, verdicts and automatic review restoration.

From a repository checkout, with Node.js 22.12+, Rust, FFmpeg and the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) installed:

```sh
cd desktop
npm ci
npm run tauri dev
```

Open `evidence.json`. To inspect additional verification evidence, use
**Load verification** with the corresponding `detail.json` from the same
scan. See the [desktop guide](desktop/README.md) for controls and build instructions.

## Rust API

Add the [core crate](https://crates.io/crates/uncopy-core) from crates.io:

```toml
[dependencies]
uncopy-core = "=0.6.0-alpha.3"
```

```rust
use uncopy_core::scan_exact;

fn main() {
    let report = scan_exact(["./Videos", "./Backups"]);

    for group in report.groups {
        println!("{} matching paths, {} bytes each",
            group.paths.len(), group.size_bytes);
    }

    for issue in report.issues {
        eprintln!("{}: {}", issue.path.display(), issue.error);
    }
}
```

The core also exposes visual interval matching, timeline reconstruction,
cache configuration, progress observers, audio comparison, quality analysis
and optional detail verification. See the [API documentation](https://docs.rs/uncopy-core/0.6.0-alpha.3/uncopy_core/),
or generate it locally:

```sh
cargo doc --locked -p uncopy-core --no-deps --open
```

## Project layout

| Path | Purpose |
| --- | --- |
| [`crates/uncopy-core`](crates/uncopy-core) | Reusable Rust matching and media-analysis library |
| [`crates/uncopy-cli`](crates/uncopy-cli) | CLI, reporting and generated-media regression tests |
| [`desktop/`](desktop) | Redesigned Tauri/Svelte desktop reviewer |
| [`gui/`](gui) | Earlier experimental native Rust GUI |
| [`tools/`](tools) | Evidence comparison and accuracy evaluation |
| [`docs/`](docs) | Detailed usage and technical documentation |

## Documentation

- [Complete usage and technical reference](docs/README.md)
- [Desktop reviewer](desktop/README.md)
- [Legacy native GUI](docs/desktop-gui.md)
- [Benchmarks and evidence evaluation](tools/README.md)
- [Contribution and release workflow](CONTRIBUTING.md)
- [Changelog](CHANGELOG.md)
- [Crate publication](docs/publishing.md)

## Development

Linux and Windows are covered by core CI. The redesigned desktop is built and
tested on Windows; macOS compatibility is not yet a release-validated target.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

With FFmpeg and ffprobe installed, run the generated-media regression suite:

```sh
cargo test --locked -p uncopy --test excerpts -- --ignored --nocapture
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines.
Report reproducible problems or feature requests in
[GitHub Issues](https://github.com/uberfap/uncopy/issues).
Do not include private media paths or sensitive footage in public reports.

## License

Uncopy is distributed under the [MIT License](LICENSE).
