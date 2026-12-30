# Uncopy desktop preview

![Desktop reviewer](../docs/assets/screenshots/desktop-dark.png)

*Actual Svelte reviewer rendered in a browser test harness, with CLI-generated synthetic evidence and FFmpeg-decoded fixture frames. Not a native-window screenshot.*

## Install on Windows

[**Download the Windows installer (x64)**](https://uberfap.github.io/uncopy/#download)
or browse [all GitHub releases](https://github.com/uberfap/uncopy/releases).
The published installer includes the matching CLI; FFmpeg and ffprobe
must be installed separately on PATH. The installer is unsigned;
its SHA-256 is recorded in the release's package manifest. No build tools
are needed for the installer.

### Windows taskbar icon troubleshooting

If upgrading from a preview shows an older blue icon, close Uncopy,
unpin the old taskbar shortcut, and launch the installed Uncopy from the
Start menu before pinning it again. The old preview and installed executable
can occupy different paths. Unpinning does not change scans or review data.
If the old icon still appears on a newly launched, unpinned app, report
whether the title-bar and taskbar icons differ. Do not delete application data
or change the application identifier to refresh an icon.

Installer CI checks both small and large shell-extracted icons from the
installed executable against the intended ICO. This checks executable
resources, not Explorer's existing shortcut or icon cache.

## Build from source

From this directory, install Node.js 22.12+ and stable Rust with the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS.
On Windows use MSVC build tools and WebView2. Put FFmpeg on PATH for previews.

On Windows, build the matching scan worker into the desktop debug target directory before launching the native development app. From the repository root in PowerShell, with the default Cargo target directory:

```powershell
cargo build --locked -p uncopy --target-dir desktop/src-tauri/target
if ($LASTEXITCODE -ne 0) { throw "Scan worker build failed" }
cd desktop
npm.cmd ci
npm.cmd run tauri dev
```

This places `uncopy.exe` beside `uncopy-desktop.exe` in
`desktop/src-tauri/target/debug`. If you override the native target directory
or target triple, build the worker for that same directory and triple.
Rebuild the worker after changing the engine version. The app deliberately
does not fall back to an arbitrary executable on PATH. An unavailable worker
disables new scans but does not prevent reviewing existing reports.

On other platforms, the reviewer can be launched with `npm ci` and
`npm run tauri dev`; the native scan worker currently requires Windows.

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

On first open, if no native session exists, older WebView decisions or a nearby
legacy `uncopy-review.json` are offered for explicit confirmation instead of silently
restored. A nearby export carrying the exact report digest is restored automatically
after validating the annotations. A different digest is rejected. **Import reviews** also accepts older egui review JSON from any
folder, with confirmation before replacing the current session. **Export
reviews** creates a portable evaluator-compatible JSON file, never overwriting
an existing file. New exports carry both BLAKE3 and SHA-256 of the exact expanded report bytes,
including unannotated records; moving or losslessly compressing the report keeps
the same digests. The SHA-256 identity is also checked by the Python detail-probe
tool for plain JSON evidence. Legacy files without these fields retain explicit
import support; use the current desktop reviewer, not the old egui viewer,
to restore exact-bound exports and note-only annotations.
Export and compressed-copy save dialogs are serialized with
other native picker operations. If local review saving fails, a successful
export permits discarding only that exact unsaved snapshot after explicit
confirmation; Cancel is focused first. If a new scan changes the report bytes, use **Migrate reviews** from the original
report for strictly verified correspondence. Legacy portable files can still
be confirmed explicitly after index and geometry validation, including a version
change. An exact-bound export never silently crosses to a different report.
Whole-pair labels retain exact path identities; recheck them if source contents changed. No labels are
silently transferred to changed alignments. Pair labels remain distinct from
single-alignment verdicts.

Run npm run build to check the frontend and npm run tauri build -- --no-bundle
to compile the native executable.

For fast native-backend checks on systems without Tauri/WebView dependencies,
run the separate acceptance harness from the repository root:

```sh
python desktop/native-tests/check-lock.py
cargo test --locked --manifest-path desktop/native-tests/Cargo.toml
# With FFmpeg and ffprobe on PATH:
cargo test --locked --manifest-path desktop/native-tests/Cargo.toml -- --include-ignored
```

The same harness can run the large-library browser acceptance test with
real Rust archive/load/session persistence, without a WebView build:

```sh
cargo build --release --locked --manifest-path desktop/native-tests/Cargo.toml --example library_archive_bridge
cd desktop
npm ci
npx playwright install chromium
node tools/library-archive-smoke.mjs native-tests/target/release/examples/library_archive_bridge
```

Append `.exe` on Windows. Set `UNCOPY_TEST_CHROMIUM` to an explicitly chosen
Chromium executable or `UNCOPY_TEST_PORT` when the default test port is already
in use. The browser test generates its own report, never scans source media,
and removes only its disposable fixture directory.

The harness imports the actual desktop native source files, including scan
history, report/session validation, decoder, gallery and spatial replay. It
does not build the Tauri command bridge or emulate an installed Windows app.
A cross-target type check of the actual Windows native implementation and
its tests can be run on Linux after installing the Rust Windows GNU target:

```sh
rustup target add x86_64-pc-windows-gnu
cargo check --locked --manifest-path desktop/native-tests/Cargo.toml --target x86_64-pc-windows-gnu --features blake3/pure --tests
```

This uses BLAKE3's portable Rust implementation to avoid needing a cross-C
compiler; it does not produce a Windows app or exercise Windows runtime
process containment. Windows-specific contained-worker tests still require
Windows and the same-version CLI. Keep its version and lockfile aligned with src-tauri when
updating desktop dependencies: start from the desktop Cargo.lock, resolve
the smaller harness manifest, and run check-lock.py before relying on results.

### Scan preferences
Validated sampling, decoder and worker preferences are kept on this device
when leaving and reopening the scan workspace. Reset settings returns to the
reference software decoder and default worker settings. Restoring settings
does not start a scan; paths are still chosen explicitly through a native picker.

The job details preserve the exact requested decoder tuning in a separate
job-owned record. Older jobs can have unavailable tuning; this is not
interpreted as defaults. Use **Use settings for next scan** to copy valid
recorded settings explicitly, then select inputs yourself.

### Review integrity and recovery

Library and pair reviews are bound to exact admitted evidence and original
record indices. Concurrent instance edits use an explicit three-way merge
preview: independent changes are combined, opposing verdicts or pair labels
need a deliberate choice, and a newer revision still rejects a stale save.

If a local saved review is corrupt or incompatible, the original is preserved.
The app opens the evidence in read-only review mode, without showing empty
annotations as previously saved decisions. **Save recovery copy** creates an
exact verified raw backup at a new path; it never replaces the damaged local
review or another backup. Reopen the evidence after resolving the saved review
to edit again.

The library queue distinguishes unanswered and uncertain alignments from
conclusive reviews and unrelated pairs. Its next-review control navigates
original evidence indices only. Per-recording details show disjoint confirmed
estimates, unresolved estimates, rejected-only intervals and intervals outside
reported visual candidates, with exact timestamp range pages. None of these
establishes unique footage, full audiovisual equivalence, or safe removal.

Optional conservative fine-motion withholding and nonexhaustive adaptive
crop search diagnostics are displayed as limited evidence. A reported absence
of matches is not proof of unrelated or unique content.

### Directional retention review
Unconfirmed and ambiguous ranges are paged by exact timestamps, including
the final gap rather than only the first few entries. Bounded native raster
and PCM probe-capped estimates have their own range lists so shortened
boundaries do not replace the original perceptual report. These estimates
are review evidence, not safe-deletion decisions.

### Appearance
The original grayscale palette remains the default. The palette icon in the
review, pair and scan toolbars switches between Original and the portfolio's
Blue Ink colors, independently of light/dark/system appearance. The choice
persists locally; preview surrounds stay neutral black/gray in both palettes
to avoid introducing color bias during footage comparison.

### Keyboard and minimum-window checks

In the media library, Tab to a recording and press Enter or Space to open and
focus its details. Close details to return to the same recording. Opening
a comparison focuses its first action; changing files returns to the
comparison button. The expanded comparison keeps Tab and Shift+Tab within
the viewer until Escape or the fullscreen button closes it. Review import and
migration confirmations focus Cancel first. Cancelling the picker or preview
returns focus to the initiating action; accepting the import returns focus to
the review heading while the existing save flow runs.

The synthetic browser regression mounts the same frontend through
`screenshot.html`, with a mock local IPC bridge, 81 generated file records
and generated still frames. It exercises keyboard focus/visibility,
navigation, comparison controls, review import and migration confirmations,
and review saving in light and dark at 1280×800 and the configured 840×540
minimum:

```sh
npm ci
npm install --no-save --package-lock=false playwright@1.51.1
npx playwright install chromium
node tools/keyboard-layout-smoke.mjs
node tools/scan-recovery-smoke.mjs
node tools/pair-review-safety-smoke.mjs
```

The recovery regressions inject temporary status/history failures, pre-command
status replies, failed review saves, held/cancelled save pickers and relocated
source selections. Known historical digests stay bound to newly chosen native
source IDs, including manually relocated copies, and are checked before preview
or playback. Every comparison decoder uses a native picker-issued handle, not
a report path. Playback first verifies whole-file digests; each subsequent decode
checks that the same selected file remains linked and its metadata remains
unchanged, both before and after the operation. This does not rehash the full
recording per frame; avoid modifying files during a review. Manually linked copies with historical identities are checked before replacing
any existing link; a failed batch keeps all previous recording selections.
An automatically linked source that no longer matches is shown as “Original
differs”; relink the original bytes or rescan instead of comparing different footage.
Reports without a historical digest still require manual verification.

This does not validate native Windows/WebView2 focus and title-bar behavior,
system scaling, or a physical installed-app window. For issue #129, repeat
the keyboard navigation, focus and clipping checks on a current Windows
installer at normal and minimum sizes and in both themes. Record the installer
and Windows versions, display scaling and any reproducible defects; no private
media is needed.

### Experimental decoder settings

In **Scan library → Decoder settings**, the input decoder thread count applies
to each decode worker. Decode workers may independently be set from 1 to 32;
otherwise they follow the general worker count. Four decode workers at four
threads request up to sixteen input
threads, in addition to filtering and output. Start small and keep the
worker count fixed when comparing thread counts. The displayed processor
count comes from the WebView and may differ from available CPU capacity.

Streaming can reduce temporary storage on full-frame videos. It keeps the
same timestamp and border checks. Both settings start at the reference
values (one thread, streaming off) and use separate caches when changed.
They apply only to the current launch and appear in the resulting visual
report. The job history format stays compatible with beta.2. No settings are added to saved jobs.

### Recovering an interrupted scan on Windows

Enable **Decoder settings → Save progress for long videos** before starting.
This experimental option uses software decoding and the strict app cache.
Streaming and partial recovery must be off. Eligible H.264 MP4/MOV videos
of at least five minutes use continuous 60-second windows, with up to two
windows verified per batch. Shorter videos and unsupported timelines use
ordinary scanning. Cache storage and additional source hashing cost time and
disk space. A progress percentage does not guarantee a completed checkpoint.

After cancellation or interruption, start a new scan with the same files,
sampling, thread settings and option enabled. The worker checks the source
and reuses only verified work. The previous job remains in history. A new
completed report contains the checkpoint counters and fallback reasons.
There is no automatic restart or reuse of an unfinished report.

### Review playback

Click Play, or press Space while focus is in the comparison viewer (but
not on a button, input, or other native interactive control) to play both sources
together. The preview starts muted, at 1920×1080 and 24 samples per second.
Pausing or stepping loads both source frames as lossless PNGs, capped at
3840 pixels on the longest edge. If either fails, both previews stay at 1080p.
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

### Comparison viewer

Choose **Load frames** to inspect the first aligned pair without starting playback.
With focus in the comparison viewer, press **F** for fullscreen (or an expanded
window where fullscreen is unavailable) and **Escape** to exit. Left and right
arrows step by one preview sample outside form fields. Switching modes retains the current time, zoom and pan.

| Key | Mode | Control |
| --- | --- | --- |
| 1 | Side by side | Compare A and B in separate panes |
| 2 | Wipe | Drag the divider, or focus it and use arrows, Home and End |
| 3 | Overlay | Adjust the opacity of B over A |
| 4 | Blink | Alternate A and B every 650 ms |
| 5 | Difference | Inspect absolute differences between displayed colors |

For rotated or reflected matches, **Aligned** applies the reported orientation
to A before scaling. Click it to see the original orientation. Crops and
letterboxing can still differ. Difference mode includes scaling and sampling
differences, so check the paused originals before judging quality.

**Cropped & aligned** uses the matching regions from the report's 64×64
grid on both sources before rotating A. Toggle it off to inspect excluded
footage. These regions are estimates and may include or omit content.

Forward playback keeps one FFmpeg process per source and transfers compressed
JPEG previews in blocks of up to six. Reverse playback seeks per reversed
block. Actual cadence depends on decoding speed. Paused frames bypass JPEG.

Open **Timeline** to load two filmstrips on demand. A is above B. Each
column samples the midpoint of one tenth of the shared interval using the
report's time mapping. A left arrow beside B indicates reverse playback.
Hover to inspect both timestamps, then click or drag to seek. Missing
thumbnails are marked with a dash and do not block playback.

### Fine tuning

Pause on a detailed frame and choose **Fine tune → Align B**. Uncopy searches
for a translation of up to 64 pixels per axis on a 1920×1080 plane. Verify
the result on several frames. You can also set B's X/Y translation, scale
and rotation manually. A positive B offset in milliseconds samples B later.
The shared interval and filmstrip times follow that offset. Corrections last
for this comparison only and never change source files or evidence.

**Native steps** uses presentation timestamps from A for the step buttons
and arrow keys, including variable frame rates. B follows the adjusted time
mapping. The lookup is bounded to 300 frames starting up to 750 ms earlier.
**Loupe** samples both views around the cursor at the decoded A resolution.
Difference gain ranges from 1× to 16× and can saturate bright differences.

### Comparing audio

Choose **Audio** to hear A during playback. Use **A** or **B** beside the
waveforms to switch sources. Click the waveform to seek within the current
window. The time labels are relative to the shared interval. Silence or an
unavailable track does not prevent visual review.

Audio uses the first audio stream, downmixed to 24 kHz mono in windows of
up to eight seconds on A. Reverse matches reverse B audio as well. Speed
changes alter pitch. Playback follows the displayed video and can briefly
drop out during seeks or stalls. Use this for comparing content and timing.
Check the originals separately for stereo imaging and fidelity.

With FFmpeg on PATH, run the generated variable-frame-rate and audio test
from the desktop directory with the following command.

```sh
cargo test --locked --manifest-path src-tauri/Cargo.toml generated_variable_frame_rate_and_audio -- --ignored
```

### Source quality

Choose **Quality** to inspect both files over the shared time range. This
runs on demand and uses full source frames before the viewer's crop,
rotation or zoom. A timing adjustment changes the sampled range. Reopening
the panel reuses results for this comparison. **Resample** reads the same
positions again, for example after reconnecting a drive.

The possible source dimensions are an integer scaling hypothesis. Edge
sharpness and 8-pixel block contrast are brightness measurements, not
quality scores. Identical thumbnails include static shots. See the
[quality measurement notes](../docs/README.md#inspect-sampled-video-quality-experimental)
for sampling limits and the generated controls.

### Engine verification sidecars

The CLI's optional `find-excerpts --json-report evidence.json --detail-report detail.json`
exports matching corroboration, separate from the desktop's source-quality diagnostics.
Open the original evidence report, then choose **Load verification** and select its
matching sidecar. The inspector displays gradient, timing, spatial and motion evidence
for the verified alignment only. The exact report BLAKE3 digest is required; older
sidecars without it must be regenerated. Imports are read-only and do not alter reviews,
ranking or playback. Do not treat corroboration categories as deletion decisions or
calibrated probabilities. Load the sidecar again after reopening the application.

Changing only the decode worker limit leaves the fingerprint cache unchanged.
The setting is per-launch; the report records the configured decode limit and
job history keeps its original schema.

## Animated comparison demos

[Interactive wipe (GIF)](../docs/assets/screenshots/desktop-wipe.gif) · [Opacity overlay (GIF)](../docs/assets/screenshots/desktop-overlay.gif)

Recorded from the actual Svelte reviewer using synthetic comparison footage.


### Compare keeping either file

Open a unified `analyze-pair` JSON report in **Open pair report** and use
**What if I keep only one?** near the top. Choose **Keep left** or **Keep
right** to inspect the *other* snapshot. The choices change only the display.
Expand the footage or sound ranges to see the first four unconfirmed or
ambiguous spans of each kind. An unrequested analysis or an unknown duration
does not count as zero unconfirmed time. Original estimated timelines remain
unchanged. When optional native visual or PCM edge probes have shortened an
estimated trailing edge, the reviewer displays the probe results and separate
probe-capped footage or sound estimates, including the chosen keep-one
direction. These are bounded diagnostic checks, not continuous or lossless
coverage or a removal decision.

The track summary distinguishes a shortfall in separate same-role stream
slots from a lack of unique content. Sample-equal audio tracks are counted
one-to-one: two tracks pointing to the same counterpart count once. Unread
tracks stay uncertain. Consult **Track inspection** below for individual
stream indices and findings. The report does not verify playback timing,
metadata, subtitles or quality, and never authorizes deleting a file.
