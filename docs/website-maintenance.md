# Project website

The Uncopy website is a dependency-free static site in `docs/index.html`,
with branding and styles under `docs/assets/`. The technical Markdown
documentation remains in the same directory and is linked on GitHub.

## Enable GitHub Pages

In the repository's Settings → Pages, choose **Deploy from a branch**,
select **main** and **/docs**, then save. The site uses `.nojekyll`; no
custom build, npm installation or external theme is needed.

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

Use the About settings to save these values. The website and README star
links open the real GitHub repository; they do not star it automatically.

## Maintenance

Update the visible release version and installation commands after both
crates are published, not when a prospective development version changes.
The badges query Shields.io and may lag registry updates. The illustrations
are original conceptual diagrams, not desktop screenshots or scan results.

Preview locally with `python3 -m http.server 8000 --directory docs`.
Open http://localhost:8000/. The website works without JavaScript; copy controls and direct installer
discovery require it. The installer button queries GitHub's public Releases
API (without credentials), chooses the newest published release with the
canonical uploaded x64 installer asset, and includes prereleases. If the
API is unavailable or no installer exists, it retains the Releases link.
Keep the canonical installer filename stable across releases; do not use
GitHub's latest-stable redirect for beta releases. No analytics, backend or user accounts
are required. The package badges load from Shields.io.

The website check verifies local references, fragment anchors and copy
targets, and checks JavaScript syntax on GitHub Actions. Visual browser
review is still recommended after layout changes.
