<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/banner-light.svg">
  <img src="docs/assets/banner.svg" alt="Uncopy — Find the footage, not just the file. Local media discovery and duplicate analysis." width="100%">
</picture>

<a href="https://uberfap.github.io/uncopy/#download"><img src="docs/assets/download-windows.svg" alt="Download for Windows" width="246" height="46"></a>

<sub>Windows x64 · <a href="https://github.com/uberfap/uncopy/releases">All releases</a> · <a href="https://github.com/uberfap/uncopy">Star on GitHub</a></sub>

[![GitHub stars](https://img.shields.io/github/stars/uberfap/uncopy?style=flat-square&logo=github&label=Stars)](https://github.com/uberfap/uncopy)
[![Latest release](https://img.shields.io/github/v/release/uberfap/uncopy?include_prereleases&sort=semver&style=flat-square&logo=github&label=Release)](https://github.com/uberfap/uncopy/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-0066ee?style=flat-square)](LICENSE)
[![Rust checks](https://img.shields.io/github/actions/workflow/status/uberfap/uncopy/ci.yml?branch=main&style=flat-square&label=Rust%20checks)](https://github.com/uberfap/uncopy/actions/workflows/ci.yml)
[![Desktop checks](https://img.shields.io/github/actions/workflow/status/uberfap/uncopy/desktop-preview.yml?branch=main&style=flat-square&label=Desktop)](https://github.com/uberfap/uncopy/actions/workflows/desktop-preview.yml)

[![uncopy CLI on crates.io](https://img.shields.io/crates/v/uncopy?style=flat-square&logo=rust&label=uncopy)](https://crates.io/crates/uncopy)
[![uncopy-core on crates.io](https://img.shields.io/crates/v/uncopy-core?style=flat-square&logo=rust&label=uncopy-core)](https://crates.io/crates/uncopy-core)
[![CLI downloads](https://img.shields.io/crates/d/uncopy?style=flat-square&label=CLI%20downloads)](https://crates.io/crates/uncopy)
[![Core downloads](https://img.shields.io/crates/d/uncopy-core?style=flat-square&label=Core%20downloads)](https://crates.io/crates/uncopy-core)
[![Rust API](https://img.shields.io/docsrs/uncopy-core?style=flat-square&label=Rust%20API)](https://docs.rs/uncopy-core/latest/uncopy_core/)

**[Website](https://uberfap.github.io/uncopy/) · [Quick start](#quick-start) · [Features](#features) · [Desktop](#desktop-reviewer) · [Rust API](#rust-api) · [Documentation](#documentation)**

</div>

# Uncopy

**Find the footage, not just the file.**

Uncopy is an open-source, local media deduplication and shared-content discovery toolkit written in Rust.
It goes beyond checksums to find matching video intervals, even when files differ in encoding,
resolution, orientation or edit history. Independent experimental passes extend discovery to
transformed video and shared acoustic intervals.

Use the CLI to scan your library, the desktop reviewer to inspect ordinary visual evidence,
or the `uncopy-core` crate to embed the engine in your own Rust application.

## Why Uncopy?

A renamed copy is easy to identify with a hash. A five-second excerpt inside a much longer
video, a re-encoded recording or a rotated clip requires a different kind of evidence.

| Question | Uncopy's approach |
| --- | --- |
| Are the files byte-identical? | Content hashing |
| Do they share recorded footage? | Visual interval matching |
| Where does the shared material occur? | Time spans, alignments and spatial regions |
| How have the recordings changed? | Supported transformation models and verification diagnostics |
| Can I safely keep just one? | Review the evidence and unmatched content; no automated deletion verdict |

> **Read-only by design.** Source media is never deleted, moved or modified by Uncopy.
> A match is a candidate for review. It does not establish full file equivalence. Natural-media accuracy and large-library throughput remain under evaluation.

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

### Windows desktop

**[Download the Windows installer (x64)](https://uberfap.github.io/uncopy/#download)** · [GitHub Releases](https://github.com/uberfap/uncopy/releases)

The desktop download page links directly to the newest published, verified
Windows installer when available (including beta releases). Run
`uncopy-windows-x64-setup.exe` to install the desktop application and its matching CLI.
No Rust or Node.js installation is needed for the packaged app.
The installer is unsigned; verify its SHA-256 against the release's
`package-manifest.json`. Install [FFmpeg](https://ffmpeg.org/download.html)
and put `ffmpeg` and `ffprobe` on PATH for media analysis.
If an installer has not yet been published, the download page links to
GitHub Releases instead.

### Install the CLI with Cargo

Install current stable [Rust](https://rustup.rs/). Install
[FFmpeg](https://ffmpeg.org/download.html) and make sure `ffmpeg` and
`ffprobe` are on PATH for media analysis. Exact file scanning does not require FFmpeg.

```sh
cargo install --locked uncopy --version 0.6.5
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

### Unified evidence in 0.6.0

The verified 0.6.0 registry release includes `analyze-pair`.
Exact comparison works without FFmpeg. For visual intervals,
first-stream acoustic evidence and up to four decoded audio tracks per side, run

```sh
uncopy analyze-pair original.mp4 alternate-cut.mp4 --visual --audio --audio-tracks 4 --json-report pair.json
python tools/validate_pair_report.py pair.json
```

[The unified report](docs/unified-pair-report.md) preserves original indices,
source digests and separate directional timelines. A nonzero exit can still
leave a valid report describing incomplete analysis. Review its scope and
issues before interpreting any gaps. Existing scan formats are unchanged.

### Experimental discovery

The following commands are available in the 0.6.5 registry release shown
above. All experimental matching passes are opt-in.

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

![Desktop reviewer with synthetic comparison footage](docs/assets/screenshots/desktop-dark.png)

*Actual Svelte reviewer rendered in a browser test harness, with CLI-generated synthetic evidence and FFmpeg-decoded fixture frames. Not a native-window screenshot.*

[Light appearance](docs/assets/screenshots/desktop-light.png) · [Wipe comparison](docs/assets/screenshots/desktop-wipe.png)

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
uncopy-core = "=0.6.5"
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
and optional detail verification. See the [API documentation](https://docs.rs/uncopy-core/latest/uncopy_core/),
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

- [Directional detail map for aligned video regions](docs/directional-detail-map.md)
- [Complete usage and technical reference](docs/README.md)
- [Compare what each file alone can account for](docs/retention-review.md)
- [Desktop reviewer](desktop/README.md)
- [Legacy native GUI](docs/desktop-gui.md)
- [Benchmarks and evidence evaluation](tools/README.md)
- [Sampling-phase pair probe and small-library search (experimental)](docs/sampling-phase-probe.md)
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

## Support and contribute

If Uncopy is useful to you, [star the repository](https://github.com/uberfap/uncopy), share reproducible feedback, or contribute a regression fixture. See [CONTRIBUTING.md](CONTRIBUTING.md) and the [research roadmap](docs/visual-roadmap.md).

## License

Uncopy is distributed under the [MIT License](LICENSE).

## Animated comparison demos

[Interactive wipe (GIF)](docs/assets/screenshots/desktop-wipe.gif) · [Opacity overlay (GIF)](docs/assets/screenshots/desktop-overlay.gif)

Recorded from the actual Svelte reviewer using synthetic comparison footage.
