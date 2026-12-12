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

### Review playback

Click Play or press Space outside an input or button to play both sources
together. The preview is silent, at 1280×720 and 12 samples per second.
Pausing or stepping loads both source frames as lossless PNGs, capped at
3840 pixels on the longest edge. If either fails, both previews stay at 720p.
The right video follows the report's time offset and rate, including reverse
alignment. Both pictures wait for the slower decoder. Seek or step to pause,
use the speed menu for slow motion, and enable Loop to repeat the overlap.
The timestamps are requested positions. FFmpeg seeks to available source frames.

Dismiss the incomplete-report banner with ×. The inspector retains the counts.
Dismissal is remembered for that report within this WebView profile.

Scroll over either preview to zoom around the pointer, then drag to pan both
frames. The − and + buttons zoom around the center. Click the percentage or
double-click either preview to reset. Zoom ranges from 100% to 800% of the
decoded preview and resets when you switch alignments.
