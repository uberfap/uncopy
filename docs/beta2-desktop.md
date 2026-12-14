# Beta.2 desktop preparation

Beta.1 has been published on GitHub. This draft development branch now
includes the exact production release commit and targets main. Beta.1 registry
publication and clean Linux/Windows installation are verified. Public
installation examples remain on beta.1. Do not
publish beta.2 before its desktop readiness gates are met.

## Unified pair workspace

The local picker accepts schema-1 pair JSON up to 64 MiB. The desktop
keeps stable original record indices, separate visual and PCM timelines,
priority and competing groups, and explicit unknown or incomplete coverage.
Duplicate JSON keys are rejected, including inside imported and saved
annotations. The consumer checks stream roles and reconstructs equality
from the declared sample hashes, rates, channel counts and reported layouts.
A valid report still cannot establish that its producer measured real media.

Unified visual candidates open the existing synchronized viewer after
explicit source location and a fresh full digest check at opening.
Playback uses original match direction, crop and transform, including
swapped requested sides, with the existing side-by-side, wipe, overlay,
blink, difference, linked zoom and high-resolution still controls. The
viewer is torn down when changing candidate or sources. Source checks establish identity only at the time of each check.

The Linux CLI contract workflow also checks the actual generated pair JSON
with the desktop TypeScript consumer. This tests schema interoperability
rather than relying only on hand-built mock objects. Directional coverage
references must account for each full original record, not merely point
to a valid index.

Unified pair decisions and notes now save automatically in a separate
pair-reviews-v1 namespace, bound to the BLAKE3 hash of the exact JSON
bytes rather than the report path. Original noncontiguous record indices
are validated on restore. Moving an unchanged report preserves reviews;
regenerating or reformatting it requires a new review. Revision checks
prevent concurrent overwrite, failed saves block closing, and no-clobber
export preserves notes before an explicit discard. Manual annotations do
not change engine evidence. Portable exports publish atomically without
replacing existing files and respect the review import size limit.

The spatial inspector presents verified native timestamp assignments and
similarity parameters in the original decoded raster coordinate system.
After both files have been explicitly located, **Load verified samples**
checks each source before and after decoding. The Rust worker decodes the
reported grayscale rasters again. It requires the exact PTS and time bases
for both batches and a passing pixel and motion check on the assigned frames.
A different FFmpeg build may prevent replay. One batch can load at a time.

Originals, aligned pairs, overlays and differences use the left-to-right
model and the actual raster dimensions. The canvas transform compensates
for the half-pixel origin difference between pixel centres and image edges.
The outline shows the projected query extent clipped to the target, not a
per-pixel match mask. Playback steps through the recorded sample times.
There is no full-resolution extrapolation or continuous coverage claim.

The directional retention view lists observed,
ambiguous and unconfirmed evidence and stream findings for the hypothetical
source not retained. It is not a deletion decision or exact loss estimate.

## Media library

The library workspace indexes the validated legacy visual report, includes
unmatched and incomplete inputs, unions overlapping reported intervals,
and groups connected relationships without inferring transitive matches.
Search, filters, sorting, bounded pages and direct review navigation are
available. Importing the report opens no listed media and never infers
disk savings from duration.

**Choose media** selects one or more local files in the native picker.
Automatic linking requires an exact path match (allowing the Windows
extended-length disk prefix). No directory traversal, filename guessing or
access to unmatched report paths occurs. For a moved file, select its card
and use **Locate this recording**. Explicit manual links are user choices.
Legacy reports have no media digests, so check that the recording is the
one you intended. Links are session-only. **Unlink all** releases them.
Playback checks the selected files again before loading the first frame pair.

Grid and list modes request visible images only. The queue prioritizes
the selected recording and cancels work when tiles leave view. The Rust
backend also limits running gallery requests to two. FFmpeg selects from
the first twelve frames after scaling to fit 512 × 288. Missing, changed
or unreadable files show a placeholder. Selection captures file metadata.
The first read establishes a BLAKE3 identity and subsequent reads verify
it. This costs a full source read on cache hits and two on fresh decodes.

The app cache directory contains a private `gallery-v1` folder. Entries
use a content digest and rendering profile, plus a checksum. The store
stops accepting new entries at 512 files of up to 512 KiB each plus
checksums. Corrupt entries are ignored. It never evicts or overwrites
existing files. Thumbnails can reveal private imagery and persist after
unlinking. To clear them, close Uncopy and remove only its `gallery-v1`
cache directory. No source media is stored or modified there.

## Portable reviews

Portable pair review export/import is supported for byte-identical reports,
with explicit confirmation before replacing current annotations. Different
report hashes remain incompatible; cross-report migration is not automatic.
The ordinary comparison consumer also preserves negative temporal rates
for reversed footage and inverts signed mappings when sides are swapped.

## Compressed library reports

Use **Save compressed copy** in the media library to write a new
`.json.gz` file. This archives the original visual JSON, including every
timestamp and competing record. It does not include reviews or media.
Any private information in the original JSON remains in the archive.

**Open report** reads the original JSON or a single gzip member directly
without extracting files. Review and verification keys use the uncompressed
bytes, so either representation restores the same session. Export checks
the open report digest and verifies the completed archive before publishing
without replacement. Compressed imports and exports are limited to 512 MiB
of expanded JSON. The separate unified pair picker still accepts plain
JSON up to 64 MiB. The review projection skips the timestamp arrays but
still retains candidate records in memory.

## Optional overlap presentation

In a direct legacy-library pair, **Group overlapping alignments** offers a
reversible navigation view alongside the original candidate order. Groups
require the same original review group, source direction, exact affine
rate and offset, orientation, spatial mode, crop regions and ambiguity
state. Each member must overlap every other member by more than 0.25 s
and at least half the shorter interval on both timelines and within the
effective mapped left interval. Disjoint repeats and non-transitive chains
are not collapsed. Group membership is not match confidence or evidence
consolidation. The selected original index is retained when toggling;
each member has its own existing decision and verification. Group pages
contain up to 100 groups; clusters contain at most 64 records, with a
bounded search of four recent clusters per exact signature. The view may
therefore leave compatible records separate. It neither edits the report
nor changes review identity, scope warnings or coverage.

## Large-library browser smoke test

The test-only archive bridge calls the actual Rust report loader,
compression and revision-bound session functions. The Chromium harness
uses the production Svelte application with simulated picker results and
a test IPC bridge. It generates 297 synthetic paths, 59 direct pairs,
37,174 records and 3,054,081 timestamp pairs; it reads no media. It
exercises grouping navigation, an individual verdict, archive cancellation,
successful compression, no-clobber failure and reopening the archive with
the same review restored.

From the desktop directory after installing the locked frontend dependencies:

```sh
cargo build --locked --manifest-path src-tauri/Cargo.toml --example library_archive_bridge
npm install --no-save --package-lock=false playwright@1.51.1
npx playwright install chromium
node tools/library-archive-smoke.mjs
```

The harness prints separate Rust load, session, serialization and compression
timings, process/Node parsing and browser bridge timings, gallery paint latency
and approximate Chromium JavaScript heap/Node peak RSS. The fixture is
synthetic, the browser bridge is not native Tauri IPC, and the gallery paint
does not measure decoded video playback. Native dialog interaction, whole-app
peak memory and real-library performance still need independent validation.

## Large-library checkpoint (#49)

The [Windows browser regression on 7d6b283](https://github.com/uberfap/uncopy/actions/runs/49177076176)
passed with 297 synthetic files, 59 pairs, 37,174 records and 3,054,081
timestamp pairs. The 64,881,064-byte report compressed to 928,011 bytes;
the fixture repeats timestamps and is deliberately highly compressible.
Do not extrapolate its compression ratio to real reports.

Measured raw and gzip gallery opening were 15.94 s and 15.19 s. The debug
Rust loader took 6.06 s and 6.13 s respectively; serialization took 0.88 s
and 0.87 s. The projected response was about 17.50 MB. Verified compression
took 5.27 s. Browser JS heap after the two opens was approximately 169 MB
and 235 MB; the Node test bridge's peak RSS was 744,548 KiB. These are
observations of the test bridge and debug binary, not native app memory or
optimized loader performance.

The next batch enforces the same expanded size limit for plain and gzip
reports, including trailing whitespace. The active compression operation
blocks opening another report or closing the app. Candidate positions and
overlap-group membership are indexed by original record ID, and review
summaries use an immutable-report record-to-pair index and sparse decisions
rather than traversing every alignment on each edit. No record is removed,
reordered by the index, or assigned a different verdict. The extended
browser regression records raw and grouped page navigation latency
separately and holds the simulated picker open to assert busy-state
protection. Full native app measurements remain outstanding.

## Scan manager foundation (#50)

The CLI's opt-in `--progress-json` flag emits bounded, stage-scoped
`uncopy-progress-v1 ` JSON records on stderr, alongside its normal text.
Schema 1 includes stage, completed/total work units, active workers and
queries, elapsed seconds, optional stage ETA, and duration-weighted video
work, throughput and complete/partial/failed input counts when available.
A stage-finished record is not a successful job or proof of coverage.
The ordinary CLI defaults and visual report schema are unchanged.

The internal `--desktop-worker` option requires `--progress-json` and
`--json-report`. It emits `uncopy-worker-v1 VERSION` as its startup
handshake and waits for one authorization byte on stdin before performing
scan or report operations. EOF fails closed. The desktop backend invokes
the matching trusted CLI with native argument vectors, explicit absolute
inputs, strict cache validation by default, typed options and a create-only
report path. It neither follows paths inside imported reports nor evaluates
a shell command.

The initial Windows supervisor creates a private Job Object with
kill-on-close, places the gated worker in that job before acknowledging
startup, and rejects mismatched protocol/version handshakes. Cancellation
terminates the job and waits for process-tree quiescence. It separately
drains stdout and stderr with bounded line buffers and keeps only the last
64 diagnostic lines plus the newest validated structured progress snapshot.
There is no assumption that a zero exit status proves complete evidence.
The CI fixture builds the same-version CLI, exercises the worker handshake
and tests Windows descendant termination. Other platforms fail closed in
this initial runner implementation.

This is a backend foundation, not a released scan UI. Native source
selection and sidecar resolution, persistent job history, report
validation and direct opening, lifecycle integration and Svelte controls
remain to be implemented. The worker must not be enabled without those
layers and the exact-candidate tests. Do not select or execute an arbitrary
binary from a media report. Diagnostics may contain private source paths;
do not publish them.

### Durable job history

The backend now has an app-owned `scan_jobs::JobStore`, not yet exposed
as a WebView command. It takes an exclusive OS file lease on its history
root for the lifetime of the owner; a second instance cannot recover or
modify an active history. The caller must keep the lease until every
supervised worker has stopped. A job is staged in a private temporary
directory, then admitted under a generated ID after its bounded JSON
record is synced. Interrupted staging directories are not admitted or
automatically deleted. Each subsequent state update uses a temporary
file and atomic replacement within the job directory. This is process
interruption recovery, not a guarantee against storage-device failure
or malicious edits to the local app-data directory.

Only a new, same-version queued job can start, and the Running state is
persisted before the caller spawns the worker. Cancellation intent is
distinct from confirmed termination. On a new lease, unfinished jobs are
marked Interrupted, never silently restarted. The store permits one active
scan, caps history at 1024 jobs and individual records at 512 KiB, and
preserves malformed records rather than silently deleting or repairing them.
A damaged admitted record currently blocks history opening; a later UI
must present that error explicitly. Input paths and bounded diagnostic
tails remain private local data.

After supervisor cleanup, the store admits only a successfully parsed
same-version visual report from the job-owned location, using the existing
library loader and exact original-byte SHA-256/BLAKE3 identity. Nonzero
worker exits with valid reports, incomplete inputs, or suppressed lookups
and rate groups are classified Incomplete, not Completed. Canceled,
interrupted, supervisor-failed, missing or invalid reports are not admitted
for direct review. Completed means the requested visual scan profile
finished without those known limitations; it does not prove exhaustive
content or track equivalence. Reopening verifies the recorded digests
again and returns the original review-session identity. This does not yet
migrate annotations between different report bytes.

Unit tests exercise exclusive ownership, queued/running cancellation intent,
restart recovery, no-clobber report admission, incomplete scope and nonzero
exit classification, changed evidence, failure and corruption. The same
library modules are now shared by the desktop and archive test bridge.
Native pickers, job/controller integration, trusted sidecar resolution,
history presentation and end-to-end UI tests remain separate work.

### Managed scan workspace (Windows)

The new controller retains the exclusive job-store lease for the whole
supervised worker lifetime and durably finalizes results after cleanup.
Cancellation is recorded before signaling the worker; a failed history
write is surfaced and blocks additional jobs until recovery. The native
window refuses to close while the worker is active or finalizing.

**Scan library** opens a workspace with typed options, a native folder or
multi-file picker, stage-local progress/ETA and decoding throughput,
cancellation, a paged job history and bounded diagnostic details. Native
input selection and Start are one explicit action; the renderer never
passes arbitrary filesystem paths or command text to the worker. Use
**Open results** only for admitted reports; original byte identity is
revalidated and the usual review session is restored. Incomplete results
retain a separate warning even when the report has no affected input or
suppression counters. Newly generated reports do not automatically
migrate unrelated legacy WebView or nearby annotations.

For a source-tree Windows developer build, first build the CLI at the
same revision and profile as the desktop. Copy that trusted executable
beside the actual desktop executable (usually
`desktop/src-tauri/target/debug/uncopy.exe` for dev builds):

```powershell
cargo build --locked -p uncopy
New-Item -ItemType Directory -Force desktop/src-tauri/target/debug | Out-Null
Copy-Item target/debug/uncopy.exe desktop/src-tauri/target/debug/uncopy.exe
```

The backend does not search PATH for Uncopy, invoke a binary selected by
the renderer, or infer a worker location from a report. As with other
installed executables, the app directory must be trusted. The worker's
startup protocol checks its exact version before scan authorization.
FFmpeg/ffprobe remain external engine requirements. Automated sidecar
packaging and native GUI interaction verification are still pending. No
Windows integration or UI pass is claimed until exact-candidate CI.

The Windows browser regression also exercises the scan workspace with a
simulated scan lifecycle and native picker boundary: unavailable worker,
picker cancellation, stage progress, cancellation intent, a canceled job
with no admitted report, and reopening an incomplete result with its
existing review and scope warning. The report/session reopening uses the
real Rust archive bridge. This complements, not replaces, the real CLI
controller fixture and native Windows interaction testing.

### Windows installer candidate (#53)

From the repository root, `cd desktop; npm ci; npm run package:windows`
builds the locked, same-revision CLI for the native Windows MSVC target,
verifies its version, stages its exact SHA-256-checked binary and builds
the NSIS installer using an explicit Tauri bundle configuration. Ordinary
development and Rust unit tests do not require a staged sidecar. CI installs
the actual candidate, checks the sibling worker hash and version, exercises
the contained CLI/controller fixture against the installed worker, and
uninstalls. Candidate installers are CI artifacts, not public releases.
This first workflow is unsigned and still requires validation. FFmpeg and
ffprobe remain external requirements. Windows installer testing on CI does
not substitute for physical-machine WebView, decoder and picker testing.

### Conservative cross-scan review migration (#54)

Schema-1 visual JSON now optionally contains `source_blake3` on complete
video records that went through strict cache validation. This is the
historical BLAKE3 content identity used for cached/decoded fingerprints;
strict cache validation hashes source bytes and checks file metadata,
and cache misses rehash after decode. It is not a digital signature or a
guarantee against adversarial modification of the filesystem during a scan.
Fast-cache, bypassed/no-cache and partial inputs do not supply this identity.
The optional `alignment_evidence_blake3` binds ordered decoded timestamp
pairs and overlay evidence on eligible ordinary alignments. These fields
do not modify matching decisions or thresholds. Existing report formats
remain readable, and exact original-byte session identity remains unchanged.

Use **Migrate reviews…** while reviewing a destination report. Select the
earlier report using the native picker; only its exact-byte saved local
session is considered. Both reports need historical source identity. The
planner requires the same directional paths, source digests, durations,
exact geometry, temporal map, sample cadence, matching/ambiguity metrics,
motion evidence and timestamp/overlay digest. Pair rank is report-local and
is excluded from correspondence. Only unique signatures on both sides
qualify, including reordered records. Changed/missing/partial inputs,
duplicate signatures, changed evidence and conflicts are skipped. Existing
destination annotations are never overwritten; its selection stays intact.
Whole-pair unrelated labels, renamed sources, approximate alignment matches
and legacy reports lacking historical hashes are deliberately deferred.
A preview lists proposed additions, skip reasons and deferred labels before
the user explicitly applies them using ordinary revision-bound review save.
Portable annotation import remains a separate explicit operation and warns
that historical source identity is not verified by that format.

The fields are intended for reports generated by Uncopy and trusted by
the user, not as authentication of arbitrary edited JSON. Legacy evidence
cannot be made migration-safe by hashing today's source files. No forced
full-library scan or automatic path access is introduced.

The migration browser regression uses two small reports with distinct
original byte identities and actual local review session persistence.
It checks that legacy evidence refuses migration, canceling a preview
does not write a revision, applying a preview transfers only the unique
eligible annotation, and both conflicting destination reviews and the
source session remain untouched. The native picker is simulated; the
strict-cache generated-media regression separately verifies actual
source and alignment identity export.

### Hands-on preview feedback (#55)

The native Windows preview exposed narrow scan content, undersized text
and gallery cards, an inert review-queue toggle in library mode, duplicate
non-dismissible scope banners and unnecessary source selection after
a scan. The first polish batch retains the existing color tokens, raises
the desktop base text from 14 to 16 CSS pixels, increases control and
gallery sizes, uses a responsive wide scan grid and independent library
and review queue toggles, and provides one report-scoped warning that can
be dismissed and restored without changing scope diagnostics.

Opening a digest-admitted local job through **Scan history → Open results**
now registers its available local canonical media paths within the original
native-selected file/folder scope. It does not recursively search elsewhere,
use arbitrary imported report paths, or hash every file during report open.
When historical hashes are present, gallery preview/playback verifies the
source bytes before using them; older scan jobs remain explicitly unverified.
Missing, moved, nonlocal or out-of-scope media still need manual selection.
A report opened through the ordinary JSON picker still does not grant
automatic filesystem access. No rescan is needed for existing admitted
jobs with unchanged paths. The old film/play-style app icon is replaced
by two offset outlined source frames; the native PNG/ICO assets are
reproducible with `node desktop/tools/generate-icon.mjs`.

The browser regression checks queue toggling, warning dismiss/restore,
and automatic registration of mock scan media in the report-opening
response; a Rust test separately checks selection scope and historical
digest mismatch. Physical Windows appearance and interaction still need
verification on the new exact candidate.

### Final release preparation

The exact `cc709e6` candidate passed all six PR workflows, including
the verified Windows installer. The user reports that the functional
polish changes work, but the Windows taskbar still shows the previous
icon. Explicit bundle icons, build-script change tracking and applying
the default native window icon at startup are now included. Windows
shell/pinned-shortcut caching remains a possibility; native appearance
must be rechecked rather than assumed corrected.

The release workflow now requires the same-revision Windows installer
workflow in addition to the existing release gates. Before publication,
it downloads that run's installer artifact and checks commit, version,
architecture and manifest schema. The unsigned installer and its build
manifest are attached only when creating the verified new release.
Beta.2 remains unreleased until exact-head CI and release readiness
review; beta.1 remains the public registry installation target.

### Library-first navigation and evidence labels (#55)

The ordinary library workflow no longer exposes pair-report opening as
a primary toolbar action. Pair evidence and verification are still
available under More. Windows extended-length prefixes are formatted
only for display, preserving report keys, native source paths and review
identities. Recording details show a concise original folder and a
linked-state indicator instead of duplicating identical full paths.
Replacement locations remain visible when different; full readable paths
are available in tooltips.

Scan history retains its durable Incomplete state, but differentiates a
successful worker with suppression limits (Finished · limited evidence)
from affected inputs or nonzero worker exit (Finished with issues).
Legacy or unknown reasons remain Incomplete evidence. History rows and
job details show the actual available counters and worker exit code.
A suppressed lookup is not a missed-match count. This is a presentation
change only: no matching thresholds, report admission or saved job
classification are changed.

### Final pre-merge verification

All six PR workflows passed on `3b2a032`. The Windows desktop run
49191049565 passed archive, migration, scan lifecycle and layout checks;
the installer run 49191049619 passed installation, contained-worker
checks and uninstall. User exercised the prior physical preview. Native
performance, the final taskbar icon and comprehensive physical
minimum-size/focus checks remain unconfirmed (#49, #55). The merge
preserves the tested tree. Production release checks and actual public
asset verification remain separate gates.
