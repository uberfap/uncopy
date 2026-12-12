# Native Rust desktop GUI

Status: first evidence-browser implementation on a feature branch.
The frontend uses egui/eframe (OpenGL renderer), serde and a native file
dialog. No webview, JavaScript, Node or remote backend. Native windowing,
graphics drivers and platform dialogs are still system dependencies.

The GUI is in a separate Cargo workspace under `gui/`: CLI builds and
their dependency lockfile are unaffected. From the repository root:

    cargo run --release --locked --manifest-path gui/Cargo.toml -- path/to/evidence.json

Or omit the path and open a report using the native picker or drag/drop.
The browser reads visual evidence schema 1, ignores the large
aligned-position arrays when parsing, loads on a worker thread, reconstructs
the same strict >0.25s overlap review groups as the CLI, and retains every
candidate in the projected review model. Group memberships are recomputed
instead of trusting report-supplied indices. Older ranked reports are
supported. Metadata and original interval ranges are displayed. On explicit request,
the GUI opens two local source frames through FFmpeg with a 12-second
process timeout per side, fixed RGB output, no shell and file-only input
protocol. Absolute local regular files are required; Windows UNC paths
are rejected. Previewing is approximate, uses the reported affine time
map, and shows raw displayed frames without spatial correction. No media
is modified or sent remotely. Only one pair request is active at a time.
No review group, score, or coverage is proof of duplication.

The first version shows direct pairs, searchable paths, groups, ranked
alternatives, coverage timelines, transformations, timing, RGB errors,
ambiguity and incomplete-input/suppression warnings. It also has a dark desktop theme and an aligned frame scrubber. It does
not yet play continuous video, run scans, persist decisions or delete files.

Next: synchronized playback and spatial correction using bounded FFmpeg
decode workers, then direct Rust core integration for scanning and
cooperative cancellation, then review annotations and packaging.
A Windows desktop smoke test is required before claiming usability;
macOS and Linux display-server/driver compatibility need separate checks.
GUI dependencies are kept separate until the desktop packaging strategy
and compatibility contract are settled.
