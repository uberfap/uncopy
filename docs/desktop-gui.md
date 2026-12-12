# Native Rust desktop GUI

Status: first evidence-browser implementation on a feature branch.
The frontend uses egui/eframe (OpenGL renderer), serde and a native file
dialog. No webview, JavaScript, Node or remote backend. Native windowing,
graphics drivers and platform dialogs are still system dependencies.

The GUI is in a separate Cargo workspace under `gui/`: CLI builds and
their dependency lockfile are unaffected. From the repository root:

    cargo run --release --manifest-path gui/Cargo.toml -- path/to/evidence.json

Or omit the path and open a report using the native picker or drag/drop.
The browser reads visual evidence schema 1, ignores the large
aligned-position arrays when parsing, loads on a worker thread, reconstructs
the same strict >0.25s overlap review groups as the CLI, and retains every
candidate in the projected review model. Group memberships are recomputed
instead of trusting report-supplied indices. Older ranked reports are
supported. Only metadata and original interval ranges are displayed;
the app does not open or modify source media or send reports remotely.
No review group, score, or coverage is proof of duplication.

The first version shows direct pairs, searchable paths, groups, ranked
alternatives, coverage timelines, transformations, timing, RGB errors,
ambiguity and incomplete-input/suppression warnings. It does not yet
decode or play video, run scans, persist review decisions, or delete files.

Next: local frame previews and synchronized playback using a bounded
FFmpeg decode worker, then direct Rust core integration for scanning and
cooperative cancellation, then review annotations and packaging.
A Windows desktop smoke test is required before claiming usability;
macOS and Linux display-server/driver compatibility need separate checks.
GUI dependencies are kept separate until the desktop packaging strategy
and compatibility contract are settled.
