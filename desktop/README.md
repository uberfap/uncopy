# Uncopy desktop preview

From this directory, install Node.js 22.12+ and stable Rust with the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS.
On Windows use MSVC build tools and WebView2. Put FFmpeg on PATH for previews.

    npm ci
    npm run tauri dev

Open the original schema-1 visual evidence JSON. Choose an alignment, then
load the two local frames and scrub the matching interval. Times follow the
report's affine mapping. Frames retain their original displayed orientation.

Reviews and notes save automatically in the native application data directory
(`reviews-v1/<SHA-256 of exact report bytes>.json`), independent of the report's
folder or the development/packaged WebView origin. Reopening the exact same
report restores decisions, unrelated-pair labels, notes and the last selected
alignment. Source evidence stays unchanged. Native writes use atomic replacement
and revision checks; a conflicting or failed write is shown as unsaved rather
than overwriting another instance's changes. Do not edit the application data
files manually.

On first open, if no native session exists, existing decisions from the older
desktop WebView profile are migrated when accessible. Otherwise a matching
`uncopy-review.json` next to the report is imported after validating every
alignment. **Import reviews** also accepts older egui review JSON from any
folder, with confirmation before replacing the current session. **Export
reviews** creates a portable evaluator-compatible JSON file, never overwriting
an existing file. If a new scan changes the report bytes, import an export
explicitly; indices and alignment metadata must still match. No labels are
silently transferred to changed alignments. Pair labels remain distinct from
single-alignment verdicts.

Run npm run build to check the frontend and npm run tauri build -- --no-bundle
to compile the native executable.
