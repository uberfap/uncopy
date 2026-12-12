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
not yet play continuous video, run scans or delete files.

Next: synchronized playback and spatial correction using bounded FFmpeg
decode workers, then direct Rust core integration for scanning and
cooperative cancellation, then review annotations and packaging.
A Windows desktop smoke test is required before claiming usability;
macOS and Linux display-server/driver compatibility need separate checks.
GUI dependencies are kept separate until the desktop packaging strategy
and compatibility contract are settled.

## Review annotations

Mark individual alignment candidates as confirmed, false positive or uncertain,
with optional notes. The original evidence is never changed. Export decisions
using the toolbar; the JSON includes original match indices and alignment
metadata. It contains local paths and notes, so share only as appropriate.
Exports never overwrite existing files. Unsaved annotations block opening a
new report or closing the window until exported or explicitly cleared.
A decision on one alignment is not an exhaustive label for a pair or group.
Do not treat these annotations alone as a precision/recall truth manifest.

UI modules: app (navigation/session), theme (style), widgets (reusable
components), preview_panel (frame interaction), preview (media worker),
model (evidence), reviews (annotations/export). No new dependencies.

## Whole-pair hard-negative labels

Use **Mark entire pair unrelated** only after determining that no footage
is shared anywhere in that direct pair. This is separate from rejecting a
single interval. Conflicting confirmed alignment annotations are blocked.
Review exports now also contain a schema-1 `pairs` list of explicit negative
labels (empty `intervals`), and diagnostic samples of up to 20 highest-ranked
group representatives per negative pair. The existing offline evaluator can
consume the same export directly:

    python tools/evidence.py evaluate evidence.json uncopy-review.json

Only the explicitly unrelated pairs enter this negative-only evaluation;
individual annotations are not treated as exhaustive positive labels. Results
on selected hard negatives cannot estimate general library precision or recall.
Source reports and matcher behavior remain unchanged.

## Resume a saved review

Open the evidence report and choose **Import decisions…**, then select the
previous review export. Both older individual-only and newer pair-label
exports are supported. The original report location is not used as identity:
version, match count, candidate indices, paths, intervals, transform, rank and
numerical alignment metadata are checked before replacing a clean session.
Negative pair labels must refer to existing pairs and cannot conflict with a
confirmed candidate. Older exports do not contain a whole-report digest;
import is intended for the same report, not migration to a new scan. A failed
import leaves the existing session unchanged. Import does not overwrite any
files. Export again to a new filename to save later edits.
