# Project website

The [portfolio repository](https://github.com/uberfap/uberfap.github.io/tree/main/uncopy)
publishes the live site from `uncopy/` on its main branch. Make website changes
there. The shared header and theme use the portfolio's root `assets/` directory.
Keep Pages disabled on the application repository so the portfolio owns
the /uncopy/ route.

This repository keeps the technical documentation, README assets and
the original site snapshot used by capture and test workflows. Updating
that snapshot does not publish changes. Copy refreshed screenshots and
their matching image references into the portfolio when needed.

Site URL: https://uberfap.github.io/uncopy/

## Repository About metadata

Description:

> Find the footage, not just the file. A local, read-only media deduplication toolkit in Rust for exact duplicates, shared video excerpts and acoustic intervals, with a CLI, library and desktop reviewer.

Website: https://uberfap.github.io/uncopy/

Suggested topics:

`rust` `deduplication` `duplicate-finder` `video` `video-matching`
`video-deduplication` `media-management` `content-discovery`
`perceptual-hashing` `audio-fingerprinting` `ffmpeg` `cli`
`tauri` `svelte` `desktop-app` `open-source`

Use the About settings to save these values. The source links open the application repository on GitHub.

## Maintenance

Update the visible release version and installation commands after both
crates are published, not when a prospective development version changes.
The badges query Shields.io and may lag registry updates. The illustrations
are original conceptual diagrams, not desktop screenshots or scan results.

From the portfolio repository root, run `python3 -m http.server 8000`
and open http://localhost:8000/uncopy/. The website works without JavaScript; copy controls and direct installer
discovery require it. The installer button queries GitHub's public Releases
API (without credentials), chooses the newest published release with the
canonical uploaded x64 installer asset, and includes prereleases. If the
API is unavailable or no installer exists, it retains the Releases link.
Keep the canonical installer filename stable across releases; do not use
GitHub's latest-stable redirect for beta releases. No analytics, backend or user accounts
are required. The package badges load from Shields.io.

The application repository’s website check covers the original snapshot only. It verifies local references, fragment anchors and copy
targets, and checks JavaScript syntax on GitHub Actions. Visual browser
review is still recommended after layout changes.
