# Uncopy — usage and technical reference

[Back to the project README](../README.md) · [Desktop reviewer](../desktop/README.md) · [Evaluation tools](../tools/README.md)

This guide preserves the detailed CLI usage, engine design, experimental scan modes,
limitations and historical performance notes. Commands run from the repository root
unless otherwise specified. The historical implementation notes describe the changes
at the time of each development increment, not a separate set of current defaults.

## Get started

With a current stable Rust toolchain installed, clone the repo and install the CLI.

```sh
git clone https://github.com/uberfap/uncopy.git
cd uncopy
cargo install --locked --path crates/uncopy-cli
uncopy scan ~/Videos ~/Downloads
```

To try it directly from the checkout, run
`cargo run --locked --bin uncopy -- scan ~/Videos`.

## Choose what to scan

| Command | What it checks |
| --- | --- |
| `uncopy scan ./Videos ./Music` | Common video, audio, and image extensions, recursively and case-insensitively |
| `uncopy scan --all-files ./Archive` | Every regular file, including extensionless files and sidecars |
| `uncopy scan ./clip.mp4 ./backup.bin` | The named files, regardless of extension |

A scan groups candidates by size, then streams matching-size files through BLAKE3.
Files must have identical lengths and content hashes to appear together. A
re-encode or a metadata edit changes the bytes and requires a different kind
of comparison. Use the visual scan below to look for full-length re-encodes.

For example, two matching files produce output like this:

```text
2 matching paths (4096 bytes each)
  "/media/backup/clip.mp4"
  "/media/video/clip.mp4"
```

On Unix, groups with hard links also show the number of distinct files. Several
paths can point to the same file, so multiplying path count by file size can
overstate the space you could recover. Overlapping scan roots count each path
once. Directory walks skip symbolic links encountered inside a root.

Results go to stdout. If a file or directory cannot be read, Uncopy reports the
path on stderr, keeps matches from the rest of the scan, and exits with status 1.
A completed scan exits with status 0, including when it finds duplicates.

## Find resized or re-encoded videos

Run `uncopy similar-videos ./Videos ./Backups` with FFmpeg and ffprobe on PATH.
Uncopy compares files within 2.5% duration and half a second of each other.
It seeks to six positions spread across each candidate and compares 16×16
grayscale thumbnails. At least five samples must match, with visible contrast
and some variation over time. The CLI lists matching pairs and playback times
for review. A pair can have different audio or subtitles. Static slides,
cropped videos, and edited timelines can be missed. Changes between samples
can also go undetected.

## Find shared video intervals and rotated excerpts

```sh
uncopy find-excerpts ./Videos ./Backups
```

With FFmpeg and ffprobe on PATH, this experimental scan decodes each video
once and indexes timestamped RGB thumbnails (16×16, derived from 64×64
samples for border analysis). By default it targets four
samples per second, or eight when the shortest probed file is under four
seconds. It searches for matching intervals without requiring similar
durations and recognizes all eight orthogonal transformations of displayed
pixels: identity, three quarter-turn rotations, horizontal and vertical
reflections, and the two diagonal reflections (rotation combined with
reflection). The transform describes how to align the left file with the
right file, after applying each file's display metadata.

The report gives approximate intervals, separate coverage percentages and
aligned playback positions, and flags overlapping alternative alignments.
A short excerpt can have nearly complete coverage while its source has
very little coverage. A shared intro alone is not a full-length match.
Even a full-length visual candidate is not a deletion recommendation:
audio, subtitles and differences between samples may be significant.

There is no ten-second cutoff. The regression suite includes excerpts of
1, 1.5, 2, 3.5, 5 and 6 seconds as well as longer clips. At least eight
informative aligned samples and temporal variation are still required.
Videos with too few actual decoded frames, static or low-detail scenes,
or sub-second durations may be missed. The opt-in micro policy described below
can accept reduced short support under stricter conditions.

Use `uncopy find-excerpts --sampling dense ./Videos` to target 8 Hz even
when every input is long, or `--sampling standard` to force 4 Hz. Adaptive
sampling chooses the maximum cadence for the whole library. Dense scans
also check 4 Hz alignments using the same decoded thumbnails, preserving
matches in lower-frame-rate videos. Equivalent intervals are coalesced, and
each match reports the cadence of its evidence. A single short clip can
increase fingerprint memory, index size and matching work across the scan.
The dense option does not interpolate or synthesize missing frames.

The scanner also considers persistent near-black borders (letterboxing,
pillarboxing, or both). It measures opposing, approximately symmetric
strips on a 64×64 grid of displayed pixels across the sampled video, then
compares a normalized content thumbnail as an additional hypothesis. The
full-frame fingerprint is retained. The larger analysis samples are spooled
to an automatically removed temporary file, so their working memory does
not grow with video duration. Temporary disk usage is about 48 KiB/s at
4 Hz or 96 KiB/s at 8 Hz for the current video; the library still retains
compact thumbnails and index entries in memory. Results identify the region used on
each side, before applying the orientation, and its fraction of the
displayed frame. Spatial area is separate from temporal coverage. Regions
are approximate and excluded pixels have not been compared; a dark scene
or intentionally black framing is not proof that those pixels are disposable.

For moderate fixed crops, opt into a more expensive search:

```sh
uncopy find-excerpts --crop-search ./Videos
```

This searches a bounded set of asymmetric source rectangles against whole
frames in the library, then refines promising rectangles using aligned
RGB samples and verifies the refined geometry across the matched interval.
The coarse grid considers 0%, 12.5% and 25% insets per edge; refinement
can move edges at 1/64-frame increments. At least half of each dimension
must remain. This is not exhaustive arbitrary cropping: a coarse candidate
must first survive fingerprint retrieval and temporal verification. Two
independently cropped versions and moving crops are not yet searched.
On beta.4 development builds, a separate 4 Hz pass also tries a centered
3/64 inset on all four edges of sources longer than eight seconds. When
8 Hz grids are already available, a second pass tests only the intervening
eighths of a second and doubles the minimum anchor count from six to twelve.
The 4 Hz evidence takes priority. Only unmatched file pairs with a short
whole-frame target (at most eight seconds, 8–32 samples at 4 Hz or 16–64 at
8 Hz) can receive these additional results. The search requires close RGB
anchors, at least 90% target duration and sample coverage, signed motion
agreement and a substantial improvement over the full frame. It rejects a
candidate if even one thumbnail channel has a temporal standard deviation
above eight in the signed RGB difference. This conservative heuristic can
miss low-motion clips or localized edits. It uses existing grids without
another media decode. Existing matches keep their evidence and ranking.

The crop pass also searches a separate border-normalized target index,
so a fixed crop can align with footage embedded within stable black padding.
Both matched rectangles are reported; this is not arbitrary two-sided crop search.
The border-target pass adds at most 32 measured or nearby rectangles to the
coarse crop hypotheses, with orthogonal geometry variants. An already detected
pair of black bars may also receive one extra target view, inset by at most
two grid cells per edge. Each additional line must have no RGB component
above 40 and at most one pixel above 24 per frame on average. This tolerates
sparse codec bleed. The extra view uses its own postings and up to 32 measured
or nearby geometries. Its fingerprint storage is included in the buffer estimate.
Full-frame and strict border indexes stay separate. Not every padded
crop will survive candidate retrieval and verification. The opt-in mode retains the temporary
64×64 grids for the library until crop search finishes and performs many
more comparisons. Use it on smaller collections for now.

Crop hypotheses report spatial regions and mean RGB error, not calibrated
confidence. A full-duration crop match can omit real visual content.
Changing borders, non-black frames and captions in bars
can be missed. Sampling, repetitive content, common-band suppression and
re-encoding can also cause misses or false positives. Times are relative to
the first decoded video frame and are not frame-exact.
Coverage is relative to container duration.

### Localized visual differences (experimental)

```sh
uncopy find-excerpts --overlay-search ./Videos
```

This optional pass retrieves candidates from independent quadrant and global
fingerprint bands. It verifies at least 12 of 16 image tiles per aligned
sample, requires a consistent set of at least 12 tiles throughout the
interval, and requires temporal variation in that retained area. The report
includes a 4×4 map of differing tiles in the right-hand matched rectangle,
the retained area fraction and retained mean RGB error. Full-frame RGB
error is still reported. A localized difference might be a logo, subtitle,
watermark, edit, or genuine changed content; it is not classified or safe
to discard. The extra pass uses the existing decoded thumbnails, including
border-normalized views, without another decode. It does not jointly search
arbitrary crops and overlays. Large, diffuse or moving differences can be
missed, and shared backgrounds or compression may produce false positives.
Small differences below the local threshold may not be marked. The retained
area is measured within the matched rectangle, not the entire source image.


### Constant playback-rate changes (experimental)

```sh
uncopy find-excerpts --rate-search ./Videos
```

This optional pass searches constant time scaling from 0.5× to 2×, in
addition to the original fixed-speed search. Local fingerprint votes
propose time maps; aligned decoded presentation timestamps refine the
rate and offset, and the engine verifies monotonic visual correspondences
throughout each interval. Reports use `right = rate × left + offset`,
so a rate of 2 means the left video plays twice as fast as the right.
The estimate is approximate, not a measured container frame-rate ratio.
The report includes the maximum timestamp residual among matched samples.
Adaptive sampling targets 8 Hz for this mode, and both 4 and 8 Hz passes
reuse the same thumbnails. At least eight actual aligned samples and
observable temporal drift of at least three sample intervals are required;
small speed changes in short
clips, low-frame-rate footage and repetitive scenes can be missed.
The bounded search reports suppressed candidate groups. Constant-rate
search supports orientation and border-normalized views.

With both `--crop-search` and `--rate-search`, strong crop anchors can
also nominate up to four fixed geometries per source, target index and
cadence. Anchors must have at most 8 mean RGB error and spread across
at least 4 or 8 distinct offset bins respectively, with at least six votes
outside the strongest bin for the same target and orientation. Additional
qualifying geometries count towards `suppressed_rate_groups`. The ordinary
rate verifier checks each proposal against the original timestamps.
This joint pass uses coarse or measured rectangles, without subsequent
fine crop refinement. It does not jointly search overlays, reverse playback,
variable speed ramps or cuts. Results remain visual evidence only.

With `--crop-search`, an additional bounded pass can recover a horizontal
mirror with an off-grid crop. It considers 16 half-step geometries for
up to 32 sources per cadence, limited to near-equal-duration clips of at
most 32 seconds. It only adds previously missed pairs, after direct
verification and stricter agreement, motion and residual checks. It is
not an exhaustive search, and the added pass does not search rate changes.

### Compare edited timelines (experimental)

```sh
uncopy compare-timelines original.mp4 alternate-cut.mp4
uncopy compare-timelines --rate-search --overlay-search ./Videos
uncopy compare-timelines --library-summary ./Videos
```

This command reconstructs a pairwise edit map from directly verified
intervals. It partitions each container timeline into disjoint ranges
with matching, unmatched or ambiguous evidence, counts overlapping
intervals only once, and links every range to its original alignment
candidate. Separate intervals may have different orientations or constant
playback rates. If two unambiguous, disjoint intervals occur in opposite
orders, the pair is marked reordered. Ambiguous correspondences are
retained rather than choosing an arbitrary occurrence.

Adaptive sampling targets 8 Hz here, including when both files are long,
so short inserted or removed scenes can be distinguished where sampled
evidence permits. The same decoded thumbnails support all requested
matching passes; there is no extra decode for timeline reconstruction.
The optional crop, overlay and rate flags retain their existing limits,
and do not imply a joint search of every transformation combination.

Coverage measures the union of approximate detected interval extents,
not frame-exact equality. Ambiguous coverage is included in matched
coverage; unambiguous full-frame evidence is reported separately from
spatially restricted matches. Unmatched means no match detected, not
proven unique: static footage, brief edits, missed candidates and decoder
limitations can all leave gaps. No deletion recommendation or direction
of editing is inferred. A two-file scan returns a gap map even when no
match is found. Library scans report only directly evidenced pairs, never
a transitive group of files sharing different material.

Use `--library-summary` to additionally map each file against the union
of all directly matched peers, useful for compilations assembled from
multiple sources. The summary includes isolated decoded files and never
double-counts overlapping intervals. Multiple candidate peers remain
ambiguous; this is not source attribution or proof of provenance.

The Rust API exposes `scan_timelines`, `scan_timelines_with_options` and
`build_timelines(&ExcerptReport)` and `build_library_timelines(&ExcerptReport)`
(no additional media I/O). Span match
indices reference the original evidence vector; the CLI displays them
as one-based IDs.

### Persistent fingerprints (experimental)

```sh
uncopy find-excerpts --cache-dir ./uncopy-cache ./Videos
uncopy compare-timelines --cache-dir ./uncopy-cache --library-summary ./Videos
```

The optional cache stores decoded 16×16 RGB thumbnails, their actual
timestamps and any stable black-border region in a versioned,
content-addressed directory. The key includes the full BLAKE3 hash of
the source, target sampling cadence, fingerprint format version and
FFmpeg/ffprobe version output. Renames and byte-identical copies can
reuse entries, while edits, cadence changes and decoder-version changes
cause misses. Entries are validated with a checksum and structural
checks; a corrupt entry is rebuilt. Writes use same-directory temporary
files and atomic replacement. Cache warnings do not prevent a normal
scan when decoding is possible.

Strict validation (the default) hashes every source byte. Since beta.3,
when this hash and the metadata match the decoder-specific inventory,
a warm fingerprint hit skips both the duration probe and the inventory
rewrite. The scan still records the verified source hash. A fingerprint
miss requires a fresh duration probe before decoding. Both strict and
fast scans populate a separate, checksummed,
versioned per-path inventory with the source hash and duration. A fast
scan can reuse that record without opening the source or invoking
ffprobe for that file:

```sh
uncopy find-excerpts --cache-dir ./uncopy-cache --fast-cache ./Videos
uncopy compare-timelines --cache-dir ./uncopy-cache --fast-cache ./Videos
```

Fast validation trusts the canonical path, size, modification time and
creation time where available, plus device/inode and change time on Unix.
It is a heuristic: filesystems may have coarse or unreliable metadata,
and content changes preserving the observed metadata can evade detection.
Omit `--fast-cache` to verify every byte. A missing inventory record,
rename, decoder version change or metadata change triggers strict
inspection. A missing fingerprint after an inventory hit also requires
fresh hashing and probing before decoding; if the fresh identity or
duration disagrees, the file is reported as an issue and should be
rescanned strictly. Only successfully decoded or validated cached files
populate inventory records. Removed files are not included in subsequent
discovery, but their old records remain until cache maintenance. New entries are rehashed after decoding to reject
ordinary concurrent file changes. Do not edit source files during
a scan. The cache is not a security boundary: use a trusted local
directory, since thumbnails reveal image content. No original media is
written. Matching postings are rebuilt in RAM each scan. Arbitrary
crop search bypasses this cache because it requires 64×64 raw grids;
other matching modes reuse the stored thumbnails. The cache retains
old and unreferenced entries until manually removed; there is no
automatic pruning, quota or persistent posting database yet. Use a dedicated cache directory outside the
media library, especially when using the all-files exact scanner.

The CLI reports hits, misses, decode attempts, writes, bypasses and
nonfatal cache warnings. The Rust API exposes `scan_excerpts_cached`
and `scan_timelines_cached`, accepting a cache directory explicitly.
The `*_cached_with_validation` variants accept `CacheValidation::Strict`
or `CacheValidation::Fast`. Cache statistics include inventory hits,
source hash attempts, bytes hashed, duration probes and inventory writes.
The decoder version commands still run once per cached scan.

### Beta.3 development decoder options

See [measurements and rejected shortcuts](decoder-experiments.md) for the controlled results. For the opt-in short-excerpt fallback, see
[bounded saturation replay](saturation-replay.md).

`find-excerpts`, `compare-timelines` and `analyze-pair --visual` accept
`--decoder-threads 1..8`, `--decode-jobs 1..32` and `--stream-grids`.
Each decode worker has its own
input decoder. Filters and raw output keep one thread each. The defaults
are one input thread and file-backed output. Each non-default thread count
and the experimental transport have separate cache keys. To roll back, omit
the flags. No existing fingerprints need conversion. Rust users with
exhaustive `DecodeOptions` literals should add `decoder_threads: 1`,
`stream_grids: false`, `decode_jobs: None` and `checkpoint_seconds: None`,
`checkpoint_batch_windows: None`, `checkpoint_auto_min_seconds: None`, `checkpoint_continuous: false` or use `..DecodeOptions::default()`.

Streaming reads 64×64 RGB grids while another reader collects timestamps.
With no possible stable border after at most eight frames, it keeps only
16×16 fingerprints. Otherwise the raw prefix and subsequent frames go to
temporary storage so border detection can use exactly the recovered sample
range. Crop search always uses its replay file. No filters or time buckets
change. The decoder still reconstructs inter-frame dependencies.

Visual JSON v1 adds `decoder.stream_grids` (requested) and
`metrics.grid_spool_bytes` (logical bytes written by completed attempts,
including retries, excluding cache files). A warm hit writes zero. This
counter does not measure physical disk I/O. Fingerprint worker time may
overlap decoder time even on one worker. Compare stage and total wall time.


## Inspect sampled video quality (experimental)

Run `uncopy quality input.mp4 --start 2 --end 10` to inspect seconds 2–10.
The library entry point is `uncopy_core::inspect_quality(path, start, end)`.
Supply a range inside the source. FFmpeg must be on PATH.

Three native grayscale frames are sampled at the midpoint of each third.
Each position also starts a burst of up to 16 adjacent frames, bounded by
one second and the end of that third. The native samples require at least
48 pixels per axis and at most 8,847,360 pixels per frame.

- **Sharpness** measures local changes in luma gradients. Noise, sharpening
  and compression can all raise it. Compare similar content at the same scale.
- **Block edges** measures excess luma contrast at 8-pixel boundaries. Graphics
  can produce this pattern too. Other artifacts such as ringing are not measured.
- **Possible source grid** is a hypothesis from periodic edge patterns on
  both axes in all three frames. Re-encoding can erase the signal. No detection
  does not establish native resolution.
- **Repeats** count identical 160×90 grayscale thumbnails within each burst.
  Still scenes count, and subtle changes may disappear at this size.

These diagnostics never choose a keeper. Run the synthetic controls with
`cargo test --locked -p uncopy-core --test quality -- --ignored --nocapture`.

### Compare detail in matching regions

`uncopy_core::compare_detail` takes two `DetailSource` values and a
`DetailCorrection`. Supply each interval in playback order, reversing the
endpoints for a backwards match. Regions use the report's 64×64 grid.
The correction moves B in the 1920×1080 display plane.

For each of three paired samples, Uncopy compares narrow and broad
brightness gradients in corresponding patches at a common scale. It skips
flat areas and rejects patches where edge directions disagree. A patch
needs a ratio difference above 22% to favor either side. A frame needs
at least six accepted patches, at least as many accepted as rejected,
and a two-thirds majority with at most 10% opposing to favor one source.
At least two frames must agree with no opposite vote. Similar means
comparable edge definition in the sampled areas. Inconclusive means
there is too little agreement or usable structure to decide.

Sharpening and compression can change apparent detail. The comparison
cannot prove provenance, identify lost content outside the overlap,
or decide that either file is safe to remove.

## Compare audio across containers

```sh
uncopy compare-audio original.wav backup.flac
```

With FFmpeg on PATH, this command decodes the first audio track of each file
to 48 kHz mono 16-bit PCM and compares the sample hashes. Use it to compare
a lossless conversion or a remux. Downmixing discards channel differences.
A match applies only to the normalized audio. Video, additional tracks and
metadata can differ. Lossy re-encoding can change the samples. Both comparison
outcomes exit successfully. Missing tracks and decoding errors exit with status 1.

## Use the Rust crate

From another crate in this checkout, add a path dependency on
`crates/uncopy-core` (adjust the relative path for your manifest).

```rust
use uncopy_core::scan_exact;

let report = scan_exact(["./Videos", "./Downloads"]);
for group in report.groups {
    println!("{} matching paths, {} bytes each", group.paths.len(), group.size_bytes);
}
for issue in report.issues {
    eprintln!("{}: {}", issue.path.display(), issue.error);
}
```

For all extensions, call `uncopy_core::scan(roots, FileSelection::All)` with
`uncopy_core::FileSelection` in scope.

## Development and license

See [CONTRIBUTING.md](../CONTRIBUTING.md) for workspace checks and the contribution
workflow. Uncopy is licensed under the [MIT License](../LICENSE).

The CLI and Rust crate share one version. See the [versioning policy](../CONTRIBUTING.md#versioning)
for compatibility rules and release tags.

### Parallel scanning and progress

```sh
uncopy find-excerpts --jobs 8 --sampling dense --cache-dir ./uncopy-cache ./Videos
uncopy compare-timelines --jobs 4 --fast-cache --cache-dir ./uncopy-cache ./Videos
```

Source inspection (hashing and probing) and fingerprint loading/decoding
use bounded independent-file workers. The CLI defaults to up to four
logical CPUs; `--jobs 1` is the sequential reference and values from 1
through 32 are accepted. Each FFmpeg decoder, filter and raw-video encoder
uses one thread by default where supported, to limit oversubscription.
The experimental `--decoder-threads 1..8` option changes only the input codec
thread count, with a separate cache identity for non-reference values. Total
potential decoder threads are decode workers times decoder threads; hardware decoders
may ignore this request. Filters and raw output remain single-threaded.
Byte-identical
files are kept in the same worker group for cache reuse. The original parallel-decoding increment retained sequential retrieval;
the later parallel-matching increment described below supersedes it. SSDs may benefit from more workers; HDDs or network drives may
benefit from fewer. More workers increase concurrent decoder and temporary
spool resource usage.

Live progress appears on stderr, with stage names, current paths,
completed items, elapsed time, estimated stage ETA and periodic heartbeats
during long work. Estimates use completed-item throughput, not remaining
video duration; uneven files can make them inaccurate. Matching counts
include spatial variants. `--no-progress` disables the live output, but
final statistics still include per-stage wall time, file and interval counts,
and estimated resident fingerprint buffers. This is not actual process
RSS or peak memory; it excludes postings, candidate maps and FFmpeg.
The library exposes `scan_excerpts_with_execution` with `ScanExecution`
and a synchronous thread-safe progress observer. Existing library entry
points remain sequential by default. No persistent index or cache pruning
is introduced by this increment.

### Decoder performance experiments

The fingerprint stage reports duration-weighted footage progress using
the actual sampled presentation timestamps emitted by FFmpeg. Completed
cache hits and failures count as resolved work, but not decoded footage
throughput. The ETA uses recent aggregate decoded video seconds per wall
second; it is a stage-only estimate and assumes unresolved footage needs
decoding, so future cache hits, uneven codecs and stream/container duration
differences can change it. Sampled fps measures retained samples, not all
frames decoded by FFmpeg. A quiet worker is not automatically killed.

The default software RGB-first profile remains cache-compatible with
alpha.3; its showinfo output is streamed and checksums are disabled
because only timestamps are used. Two opt-in experimental controls:

```sh
uncopy find-excerpts --jobs 8 --scale-first --cache-dir ./uncopy-cache ./Videos
uncopy find-excerpts --jobs 4 --hwaccel d3d11va --cache-dir ./uncopy-cache ./Videos
```

Scale-first allows FFmpeg to combine resizing and RGB conversion rather
than forcing conversion at full resolution. It may change thumbnail
pixels and matching recall, so the reference remains the default.
Hardware modes request FFmpeg acceleration (auto, d3d11va, qsv, cuda,
vaapi); support depends on the local build, codec, drivers and device.
FFmpeg may fall back to software or reject a requested mode. Successful
execution does not prove GPU decoding. Hardware and scale-first profiles
have separate cache keys; use a consistent local device/driver setup
and a separate experimental cache when comparing results. Hardware
execution is not validated on CI GPU hardware.

The CLI-only experimental `--hwaccel cuda-thumbnail-selected` moves the
same timestamp selection before GPU scaling and download, rather than
scaling every decoded frame. It keeps its own cache namespace. CUDA must
still decode inter-frame dependencies; the experiment only targets downstream
filter and transfer work. Hardware frame negotiation, orientation, evidence
parity and throughput require testing on the target FFmpeg/CUDA build.
Unsupported graphs are errors, not an automatic fallback. The prior
`cuda-thumbnail` profile and all reference defaults are unchanged.

For beta.3, compare an exact candidate executable against a retained published
executable on a small, explicitly selected media subset:

```sh
python tools/decoder_benchmark.py --uncopy ./candidate/uncopy --reference ./beta2/uncopy --output-dir ./bench --profiles software software-threads2 software-threads4 cuda cuda-thumbnail cuda-thumbnail-selected --jobs 2 4 --warm -- ./a.mp4 ./b.mp4
```

For a self-contained smoke test on Windows with Python, FFmpeg (including
libx264), ffprobe and a beta.3 development build, run this from the checkout.

```powershell
python tools/decoder_benchmark.py --uncopy .\target\release\uncopy.exe --generated --output-dir .\bench --profiles software software-stream software-threads4 software-stream-threads4 cuda cuda-thumbnail cuda-thumbnail-selected qsv d3d11va --jobs 2 --warm --repeat 3
```

The four silent inputs exercise 720p H.264, a turned and resized 5.25 s
excerpt, VFR MPEG-4 with borders and static bars. The moving pattern repeats.
`localization` counts planted offsets within 250 ms median residual over at
least three seconds, wrong-offset or disjoint records, and matches against
the static control. It does not evaluate natural-video accuracy. Unsupported
devices and evidence differences fail the comparison without losing earlier
rows. A backend request alone does not establish hardware utilization.

Each build/profile/worker/trial combination owns a fresh fingerprint cache.
`--repeat` accepts 1–20 trials. Aggregates include the median and range,
with ratios of total elapsed times only for complete passing paired groups.
The published reference runs first in each pair. A reference is optional.
Streaming candidates use the file-backed transport as their reference.

Warm passes require zero decodes. The summary records executable and input
hashes, FFmpeg version, stage wall times, cumulative overlapping decoder and
fingerprint worker times when available, and exact evidence differences.
Only matching evidence receives reference speed ratios. Threaded candidates
are compared against the reference binary's one-thread base decoder;
selected CUDA thumbnails use the old CUDA thumbnail profile as reference.
OS file-cache warmth,
GPU identity and driver utilization are not controlled by this harness; record
those separately. Reports, logs and input hashes are local/private artifacts.

### Inspecting unexpected duration labels

The desktop uses total minutes and centiseconds (e.g. 29:59.50); the raw
visual report stores seconds. To compare a report with fresh local metadata
without rerunning a library scan:

```sh
python tools/audit_durations.py report.json --limit 10
python tools/audit_durations.py report.json --rank 1 --media ./chosen.mp4
```

Select the corresponding file manually using the first command's ranking.
The audit never opens report paths automatically, supports gzip archives,
does not change reports or media, and prints container/stream metadata plus
the duration difference. The pairing is not a content-identity check.
Keep output containing private paths local or redact it before sharing.

### Parallel matching

The ordinary full-frame and black-border matching passes use the same
bounded `--jobs` workers as source inspection and decoding. Each pass
builds a read-only in-memory posting index, and each query sees only its
original sorted-prefix postings. This preserves the existing overflow
sentinel and suppression behavior, even for frequent fingerprints.
Candidate retrieval and interval verification run independently per clip
variant; results are restored to the original order before coalescing.
The experimental crop, overlay and rate search passes remain sequential.

RGB sum of absolute differences is exact: x86-64 uses runtime-selected
AVX2 or SSE2, with a portable scalar fallback on other architectures.
No change to the fingerprint format, thresholds or sample cadence is
required. Verification skips nonoverlapping timestamp windows and reuses
precomputed frame contrast flags. Matching progress includes per-clip
retrieval samples and offset verification counts; a file-count ETA is
not shown because candidate cost varies widely. Final statistics include
index/query wall time, informative query samples, retrieval RGB comparisons,
verified offsets and suppression counts. Additional worker-local candidate
maps may increase peak memory; reduce --jobs if necessary. No new
dependencies or persistent posting index are introduced.

### Selective retrieval and review reports

The ordinary matcher uses 4x4 RGB cell sums to reject impossible
candidates before the 768-byte RGB distance. The sum of absolute
differences of channel sums is a mathematical lower bound on the
full distance, not a heuristic threshold. The original band keys,
posting caps, distance threshold, cadence and alignment acceptance
remain unchanged. The smaller descriptor is also used to derive
transformed keys without rotating all pixels unless needed. The
matching stats distinguish posting candidates, exact lower-bound
rejections, and actual retrieval RGB comparisons. The descriptor
adds 96 bytes per sampled thumbnail to each active matching view;
cache reads reserve exact sample capacity instead of doubling vectors.

Every retained alignment now includes signed coarse-cell temporal
change evidence: mean change in RGB channel units and a normalized
relative residual (0 = identical changes, 1 = maximally inconsistent,
unavailable when there is no activity). This is diagnostic only;
similar scenes, camera motion, sampling jitter and edits can affect
it. It is not a calibrated probability or a rejection rule.

```sh
uncopy find-excerpts --jobs 8 --sampling dense --cache-dir ./uncopy-cache --fast-cache --summary --json-report ./evidence.json ./Videos
```

`--summary` groups direct file pairs and reports union coverage without
counting overlapping alternatives twice; all candidates remain in the
report. `--json-report FILE` exports versioned UTF-8 JSON, including
every retained alignment and sampled timestamp pair, motion and spatial
evidence, source durations, scan issues and matching metrics. It refuses
existing files; use a new filename. Paths may be lossy for non-Unicode
native names and are for review, not automatic deletion. An interrupted
or failed export may leave a partial file. Terminal interval punctuation
uses ASCII to avoid common Windows code-page mojibake; file paths may
still contain Unicode. No persistent index or evidence acceptance
change is introduced.

### Experimental micro-excerpt detection

`--sampling micro` retains both ordinary dense passes and enables an extra
short-support policy in the 8 Hz ordinary visual matcher. This can discover
sub-second clips with four to seven distinct aligned samples, rather than
the ordinary eight-sample minimum. Only pairs with a source duration at
most two seconds are eligible for the reduced three-vote threshold. A short
run must cover at least 90% of a source of at most two seconds, have no
adjacent timestamp gap greater than 1.5 sample steps on either side, pass
the ordinary contrast/change and density requirements, and have every
aligned RGB mean error at most 10/255. Adjacent spatial-cell motion must
have mean change at least 4/255 and relative disagreement at most 0.25.
Extra low-vote offsets cannot emit ordinary eight-or-more-sample runs.

This is opt-in and reuses dense fingerprints. It does not relax ordinary
dense/standard scans, enable low-support overlay/rate search, guarantee
half-second detection, recover suppressed postings, or certify duplicates.
The thresholds are conservative engineering heuristics, not calibrated
accuracy guarantees. Review all short evidence before acting.

```sh
uncopy find-excerpts --sampling micro --summary --json-report micro.json ./Videos
```

### Incomplete inputs and alignment review

The decoder now reports the specific failure (missing or invalid timestamp,
non-increasing timestamp, RGB-grid count mismatch, or FFmpeg exit failure).
By default an invalid decode still fails. Use `--recover-partial` to retain
the monotonic prefix when the number of timestamp slots exactly equals the
number of complete raw RGB grids, with no trailing bytes and at least eight
valid samples. Recovery stops at the first invalid timestamp; it does not
guess the mapping when the counts differ, repair the source, or recover
later segments. Recovered data is explicitly incomplete, is never saved
as a complete fingerprint cache entry, and the scan still exits nonzero.
Full valid cache entries remain compatible and reusable. The JSON report
lists incomplete inputs under `partial_videos`.

Each retained interval includes signed spatial-cell motion disagreement at
adjacent samples and at approximate 0.5 s and 1 s separations (mean of the
two aligned timelines, within 25% of target lag). Missing longer-lag
observations are not negative evidence. Review rank uses supported seconds
multiplied by the mean available motion agreement, downweighted by
change/(change + 2). A score is a heuristic review priority, not a
probability of duplication. Equal scores share rank within a direct pair.
A flag indicates overlap greater than 0.25 s on either side with a strictly
higher-scored alternative; no alignments are deleted or reclassified by
ranking. Coverage still includes all retained evidence, including ambiguous
alternatives. No deletion safety is implied.

Review groups organize competing hypotheses within each direct file pair.
Two candidates are connected when their intervals overlap by strictly more
than 0.25 s on either timeline; transitive connections form a group. A
group may contain multiple genuine occurrences, disconnected coverage on
one side, or uncertain alternatives. The representative is the lowest
pair rank, breaking ties by original match index; ties are counted and
all members are retained. The summary shows a representative and union
coverage for each group. Terminal representative numbers are one-based;
JSON schema 1 adds `review_groups` with zero-based `representative_match_index`
and `member_match_indices` into the unchanged `matches` array, plus
`top_rank_count`, `left_union_seconds`, and `right_union_seconds`. Groups
are ordered by direct pair, then representative rank/index. Union coverage
is not an envelope or proof of a unique correspondence. Grouping takes
O(n log n) time and O(n) auxiliary space per pair; it never alters matching
or authorizes deletion.

### Filter graph timestamp recovery

FFmpeg may recreate its video filter graph when input dimensions or pixel
format change. The reference `setpts=PTS-STARTPTS` filter then loses its
original start timestamp. If the sampled showinfo counter restarts, Uncopy
automatically retries without this filter and normalizes the FFmpeg
playback timestamps once in Rust. It does not concatenate invented time
offsets. The retry uses the first sample in each changed native time
bucket and may have a different sampling phase for nonzero initial PTS.
The original reference path and valid cached fingerprints are unchanged.
Successful retries use a separate content-addressed fingerprint key, with
the same binary format and source inventory. The report's
`timeline_recovered` list includes successful retry cache hits.

Non-increasing or invalid timestamps that remain after retry still fail
validation, or retain an explicitly incomplete prefix with
`--recover-partial`. Forward gaps are preserved, not filled with synthetic
frames; ordinary verification breaks runs across unsupported gaps.
This is based on FFmpeg's playback timeline (including its usual demuxer
timestamp handling), not a guarantee of detecting every malformed source
timestamp. It is not a general repair or corruption-concealment mode.
A fresh affected file may require two decodes; old valid entries do not.

### Prefix-scoped retrieval and native logs

Ordinary matching uses the chronological capped posting lists and sorted
four-way union from alpha.8. The original historical overflow sentinel,
descriptor threshold and RGB verification remain unchanged. The alpha.9
hierarchical experiment and the flat band-ownership experiment preserved
all 37,224 matching records in the real-library benchmark, but took
215.78 s and 194.57 s respectively, versus 174.70 s for alpha.8.
The faster reference algorithm is restored without reverting the
decoder, cache, progress and native logging improvements.

Alpha.11 precomputes per-clip source-path eligibility and a dense
14-bit table of historical bucket prefixes. This removes repeated
filesystem path comparisons, hash lookups and prefix searches from the
retrieval loop without changing the posting union or suppression rules.
On one 297-file, 39.13-hour library with 20 workers and a warm cache,
matching fell from 166.81 s in alpha.10 to 36.31 s (4.59x faster);
total scan time fell from 169.40 s to 38.51 s. All 37,224 matching
records, their ordering, and per-cadence retrieval counters were
identical. This is a workload-specific measurement, not a universal
speed guarantee. The transient prefix table uses about 256 KiB per
active clip on 64-bit targets, outside persistent buffer estimates.

The posting_candidates counter again counts unique eligible postings
before individual descriptor rejection. Legacy tree telemetry remains
in schema 1 with zero values for prefix retrieval. Index and view buffer
estimates exclude map overhead, temporary build allocations, worker
votes, fingerprints and total process memory. Experimental crop, overlay
and rate retrieval retain their original indexes.

Matching also reports summed per-clip elapsed retrieval, verification and
coalescing times across workers, and the longest measured clip workload.
These are elapsed worker durations, not CPU times or disjoint wall-clock
stages: simultaneous workers contribute overlapping durations. Use them
to distinguish work distribution and long tails from wall-clock speed.

The decode display resets per-file positions at each FFmpeg attempt and
tracks cumulative positive timestamp advances and sampled frames across
retries separately from duration-weighted work resolution. Failed and
partial decodes count as resolved work, not complete footage. ETA is
omitted when there is no measured advance; it is still approximate
because future retries, gaps, cache hits and postprocessing costs vary.

```sh
uncopy find-excerpts --jobs 8 --sampling dense --cache-dir ./uncopy-cache --fast-cache --recover-partial --summary --log-file ./scan.log --json-report ./evidence.json ./Videos
```

`--log-file` for `find-excerpts` and `compare-timelines` mirrors progress,
text results and diagnostics to a new UTF-8 file. No shell stderr merge is
necessary. It refuses to overwrite an existing file; `--no-progress`
also suppresses the mirrored live progress lines. Logs may contain
private source paths. An interrupted or failed write can leave a partial
log, and a log write failure is reported with nonzero exit status.

### Evidence regression and accuracy tools

See [tools/README.md](../tools/README.md) for exact JSON evidence comparison,
per-cadence performance telemetry, and interval precision/recall against
independently annotated video pairs. These tools require Python 3 only.

### Native desktop preview

The redesigned desktop reviewer lives in `desktop/` (Tauri/Rust backend and Svelte frontend). See [desktop preview](../desktop/README.md) for build instructions, synchronized playback, local review persistence and comparison tools. The earlier Rust-only `gui/` workspace remains available; see [native GUI documentation](desktop-gui.md). Both are experimental.

### Experimental native detail verification

Add `--detail-report detail-native.json` alongside `--json-report evidence.json`
to a `find-excerpts` scan. The optional stage checks the top-ranked candidate
of each direct pair using up to seven recorded timestamp pairs at 128×128,
signed edge cosine and RGB MAE. Weak baseline agreement below 0.6 triggers
five shared timing corrections; selection uses alternating calibration frames
and separate held-out frames. The original report and cache remain unchanged.
The new sidecar uses zero-based match indices into the evidence report from
the same invocation. No threshold rejects candidates, and no confidence
probability is implied. Overlay hypotheses are unsupported; incomplete or
undefined measurements are reported explicitly and produce a nonzero exit.
FFmpeg seeks are approximate. At most eight detail workers run concurrently;
this extra stage is intentionally opt-in and may be slow on long-GOP footage.

Detail verification reports its own elapsed time (separate from the original
scan wall time), frame requests, decode attempts and cache hits. Successful
identical seek/geometry requests share decoded frames within a run, including
concurrent requests. This transient cache retains at most 2,048 RGB frames
(96 MiB of pixel data); additional keys bypass it, and failed requests can
be retried. As with the fingerprint scan, do not modify sources during a run.
Dynamic worker dispatch reduces idle time near the end. No permanent frame
cache or report schema changes beyond additive sidecar metrics.

Weak baseline edge agreement also triggers a bounded spatial registration
experiment on the original decoded frame pairs (no additional FFmpeg requests).
It searches integer right-image sampling translations of ±4 normalized pixels
at isotropic scales of 96%, 100% and 104%, using the same fixed interior and
stride for every hypothesis. One geometry is chosen by median signed gradient
cosine on alternating calibration frames; the remaining frames are held out.
The sidecar adds optional `spatial_registration` evidence with both identity
and registered scores on the same grid, the chosen geometry and validation
sample scores. Undefined or insufficient registration is null, not rejection.
Geometry maps left coordinates to right sampling coordinates around the frame
center, after the reported orientation and region normalization. Timing and
spatial refinement are evaluated independently, not jointly optimized. Existing
matching and baseline/detail timing measurements are unchanged. This bounded
search does not handle arbitrary rotation, perspective or large crop changes.

The optional detail stage also exports `local_motion`: up to three short
adjacent recorded transitions near alternating baseline anchors, with bounded
cadence gaps (0.4–1.75 sample periods on each side after rate normalization).
It compares signed luminance changes on a fixed interior grid after removing
uniform brightness changes. A 4×4 tile grid reports joint motion, one-sided
motion and quiet regions, alongside whole-grid and median active-tile cosine,
RMS change and symmetric relative residual. RMS below 2/255 is uninformative
rather than agreement. Baseline identity and previously selected fixed
spatial/time corrections are evaluated independently on these transitions;
there is no per-transition optimization. The aggregate medians exclude
undefined values and report informative counts, so always compare support.
Short windows can share calibration frames and approximate seeks can affect
results. This is diagnostic change consistency, not optical flow or calibrated
confidence. Extra adjacent-frame decoding is needed, with the same bounded
run-local cache. Failed or unsupported motion observations are recorded
separately and do not alter original matches or the existing detail completion
flag. No candidate is rejected.

Detail sidecars include an additive `review_hint` object (policy
`experimental-v1`). It distinguishes corroborated, conflicting, weak and
insufficient evidence. Static agreement uses the best available baseline
(at least three samples) or selected timing/spatial validation cosine (at
least two validation samples), with a descriptive threshold of 0.6. Motion
agreement uses corrected median cosine >= 0.5, at least two informative
transitions, and no motion decoding issues. Missing measurements are unknown,
not negative. The best observed static score is not an independent estimate
of generalization; the two channels can use different geometry/time mappings.
These provisional labels are review aids only, not probabilities, verdicts,
or deletion recommendations. The original rank and candidate set remain
unchanged. No additional frame decoding is needed for this hint.

New detail sidecars include `source_report_blake3`, the digest of the exact emitted
main report bytes. The desktop inspector requires this binding before displaying
verification evidence; version and match count alone are not sufficient.

## Experimental acoustic interval retrieval

```sh
uncopy find-audio ./Videos ./Music
```

This separate pass decodes the first audio stream to 8 kHz mono PCM, streams
128 ms Hann windows with 64 ms hop through a radix-2 FFT and retains up to three
dominant local peaks. Two-bin frequency buckets form paired landmark keys at
128 and 256 ms separations. A sorted inverted index votes for constant offsets;
distinct anchor windows, not the number of colliding keys, supply votes.
Keys with more than 128 postings are skipped, at most 250,000 offset hypotheses
are accumulated per query clip, and the eight best supported offsets per pair
are verified. Verification requires two distinct agreeing peaks (one bucket
tolerance), at least 16 matching windows, at least 75% supported windows and
four distinct peak patterns, splitting runs at gaps over three hops.
These are preliminary heuristics, not calibrated measures. Offset alternatives
are retained. The stage is sequential, with at most four million retained
windows (~71 decoded audio hours); it reports budget exhaustion, missing tracks
and failed decoding as issues and returns a nonzero exit if any occur. The CLI
prints suppression counters. No audio cache or combined visual search yet.

Times are relative to the first decoded PCM sample, not the video timeline;
audio delay, timestamp discontinuities, different track layouts and edit
lists can make them unsuitable for visual alignment. Shared music or narration
does not establish shared footage. Pitch shifts, rate changes, reverse audio,
mixed tracks, silence and repetitive sounds may be missed. Do not use the
result for deletion decisions.

The first generated control covers a non-grid-aligned excerpt, AAC encoding
and gain adjustment with unrelated and silent negative controls. Run:
```sh
cargo test --locked -p uncopy-core --test audio_search -- --ignored --nocapture
```

The low-signal experiment reduces the absolute PCM16 RMS gate from 32 to 8;
all spectral peak, retrieval and verification requirements are unchanged.
Digital silence remains excluded. Low-amplitude noise may become informative,
so measure negative controls and held-out natural audio before adoption.

A separate gap-tolerant verification pass permits up to eight missing windows
(512 ms of hop positions) when no jointly informative window contradicts the
alignment inside that longer gap. The original 16 matching-window minimum,
75% support across the entire reported span and spectral diversity gate remain.
Strict runs survive unless fully covered by a valid longer run at the same
constant offset. Missing windows never count as matching support. The original
short-gap policy remains unchanged; this is not evidence that missing audio
itself matches. Candidate retrieval is unchanged.

## Media subprocess reliability

Visual interval decoding and normalized audio hashing allow arbitrarily long
inputs while useful progress advances. The watchdog terminates and reaps a
stalled FFmpeg child after 120 seconds without new raw-frame bytes or advancing
reported audio output time, respectively. Timeout is an input issue, not a
successful partial decode; timed-out visual fingerprints are not cached.
Metadata probes and the single-frame requests used by `similar-videos` have a
30-second wall-clock limit and bounded captured output. The new limits are fixed
for this alpha; unusually slow media or blocked storage can exceed them. Core
media inputs use the local `file` protocol whitelist (not a complete sandbox).
The watchdog manages the direct subprocess, not arbitrary descendant processes
or uninterruptible operating-system I/O.

## Report path identity

Schema 1 identifies files by Unicode path strings. New visual evidence exports
validate every source path before creating the report and set
`paths_may_be_lossy: false`; non-Unicode native paths cause an explicit export
error, not a replacement string. This is not a new scan filter: terminal results
and cached fingerprints are unaffected. Rename unsupported filenames and rescan
(or reuse the fingerprint cache) before exporting. Both reviewers reject duplicate
video identities and reject potentially ambiguous U+FFFD paths in older reports
whose flag is true or absent. A literal U+FFFD in a new lossless report is valid.
This preserves schema 1 compatibility for ordinary Unicode paths but does not
introduce a portable encoding for arbitrary native path bytes.

Additional generated controls establish a baseline for short grid-aligned PCM
excerpts (1.536 and 3.072 seconds), stereo resampling and gain changes, and
ensure corrupt inputs do not erase evidence from successfully decoded files.
Core tests separately exercise minimum verification support and observable
frequent-key suppression. These are deliberately deterministic controls, not
claims of recall or precision on natural recordings or sub-hop AAC excerpts.

Acoustic reports include a performance object: discovery, decode, index and
search wall-clock milliseconds (verification is a subset of search), vector
payload capacity in bytes for retained fingerprints and the sorted index,
peak offset-map entries per query and verified hypothesis count. Capacity
measurements exclude allocator overhead, maps, results and child processes;
they are not peak process RSS. Timings are observational and do not affect
matching. Older reports without these fields remain benchmark-readable.

Optional acoustic caching is available with `find-audio --cache-dir DIR`.
Separate `.ucaf` entries are keyed by the full source BLAKE3 hash, acoustic
fingerprint profile and FFmpeg version output. Every lookup hashes the source;
fresh decoding is guarded by a second source hash. The reader validates size,
window budget, key, record layout and checksum before accepting an entry.
Writes use a temporary file and no-clobber publication. Corrupt entries are
ignored with warnings and decoded again, but are not overwritten automatically.
Remove a corrupt cache entry manually to restore reuse. Cache setup failure
falls back to decoding. Cache metrics distinguish usable fingerprints
(`decoded_files`, including hits) from actual decode attempts. Source files
and visual caches are unchanged.

Acoustic decoding and cache loading can run with `find-audio --workers 4`
(1 to 8, default 1). Results are consumed in discovery order, and the same
four-million retained-window limit applies. A batch divides the remaining
budget between workers; a file that exceeds its speculative share can retry
in order with the remaining budget. Temporary worker vectors and cache I/O
buffers are not included in retained-capacity metrics. A cache entry may be
published even if its fingerprint is later excluded by the global budget.
Concurrent identical inputs may decode more than once, but valid concurrent
cache publication is not a warning and cannot overwrite existing entries.
Search and verification remain single-threaded; output evidence is unchanged
for inputs that fit the budget and do not change during processing.

Opt in to metadata-based acoustic cache reuse with `find-audio --cache-dir DIR
--fast-cache`. The first fast scan primes a separate path-keyed inventory
(`audio-inventory-v1`); existing acoustic fingerprints are reusable without
decoding, after full hashing. Subsequent fast hits check file size, timestamps,
and additional platform metadata, then validate the fingerprint checksum.
A missing, invalid or changed inventory/fingerprint falls back to full hashing;
new fingerprint writes still require the post-decode content hash.
Fast mode is a heuristic and can miss edits that preserve observed metadata.
Strict validation remains the default. The report identifies the validation
mode and counts inventory hits and writes. The acoustic fingerprint format
and existing strict caches are unchanged.

The acoustic CLI now defaults to `--workers 0` (automatic, up to four
available logical CPUs); explicit worker counts 1–8 remain supported.
Existing library wrappers preserve their prior serial/explicit-worker
behavior. Stage progress is written to stderr; `--no-progress` disables it.
Decode progress counts finalized files, with two-second heartbeats while
a batch is running. Search progress counts completed query files. ETA is
a rough file-count estimate, not a media-duration or whole-scan prediction.
Discovery, index sorting, single expensive queries and rare serial budget
retries do not provide continuous granular progress. JSON evidence is unchanged.

The acoustic index now builds a direct posting-range table over the bounded
landmark key space, replacing repeated binary searches. The offset vote map
uses hash-based lookup; admission is still in posting order and verification
uses the same sorted hypotheses. A fixed four-element pattern set replaces
tree allocations in verification. These changes do not adjust retrieval
limits or matching thresholds. The report's `lookup_capacity_bytes` is the
additional range-table vector capacity (less than 2 MiB), separate from
the sorted posting vector. Offset-map allocations are still excluded.

Acoustic verification supports `--verify-workers 1..8` (default 1). Queries
with at least 16 selected hypotheses can verify contiguous chunks concurrently;
ordered joins preserve the original evidence order. Retrieval stays serial.
Verification timing now measures wall time for the query's verification batch,
including result construction and coordination, rather than summing individual
verifier calls. Cache setup time is reported separately within decode time.
Cache worker, inventory-read, fingerprint-read and source-hash microseconds
are summed across workers and can exceed wall time. These measurements help
distinguish decoder signature startup, filesystem access and worker overhead.

Experimental matching switches are independent and disabled by default:

- `--signal-aware`: additionally verifies sparse intervals with at least ten
  agreeing windows, at least twelve windows of span, five distinct patterns,
  50% coverage, and 90% agreement among jointly informative windows.
  The longer-gap bridge still rejects gaps containing informative disagreement.
  Existing strict runs are retained. The change may increase false positives.
- `--recover-frequent-keys`: admits otherwise suppressed keys with at most
  512 global postings, skipping individual file groups exceeding 128.
  Offset/hypothesis caps still apply; added votes can alter candidate ranking.
- [`--secondary-anchors`](acoustic-secondary-anchors.md): propose additional offsets
  from second-ranked peaks after the ordinary search, with a separate bounded
  budget and unchanged interval verification. No extra decode or index.
- `--consolidate`: removes weaker, at least 90%-covered candidates on both
  timelines with offsets within one hop. It never joins intervals or invents
  coverage. Different offsets and separated intervals remain separate.
- `--min-duration SECONDS`: filters output only; does not relax detection
  thresholds or avoid verification work.

The JSON matching object records settings and suppression counters. Cache
fingerprints are unchanged. These experiments need natural-audio evaluation
before becoming defaults.

### Independent audiovisual association (experimental)

The offline `tools/audiovisual_evidence.py` tool associates native visual
and acoustic reports by exact source pair, without changing either report.
Visual-only and audio-only candidates are kept separate. The tool does not
assume that first decoded audio and video have the same timestamp origin;
temporal agreement is checked only when explicit per-file corrections
are supplied. See the [evaluation tools guide](../tools/README.md).

## Visual matching research roadmap

See [coverage and research roadmap](visual-roadmap.md) for current
transformation limitations, the generated coverage matrix and priorities
for photometric, geometric, composite, temporal and multimodal matching.

### Normalized-luminance discovery (experimental)

`uncopy find-excerpts --photometric-search --json-report evidence.json ./Videos`
adds an independent search using per-frame standardized luminance. It retains
the existing spatial and temporal variation requirements and a stricter
normalized error limit. Low-luminance-contrast frames are excluded. It reuses
decoded thumbnails and existing caches; at most 250,000 thumbnail samples
are copied for this experiment. If the dense set exceeds that budget,
the pass falls back to the existing 4 Hz subset when it fits; otherwise it
is explicitly skipped. Reduced cadence and both sample counts are exported.
A reduced pass may miss short matches that the dense pass would detect.
The additive JSON `photometric` object records normalized error separately
from original RGB error. Ordinary matches, coverage, timeline reconstruction
and detail-report indexing are unchanged; current reviewers do not yet
display the independent collection. A match does not establish color,
contrast or detail equality, and the experiment does not jointly search
arbitrary crops or speed changes.

### Reverse playback (experimental)

`uncopy find-excerpts --reverse-search --json-report evidence.json ./Videos`
queries reversed sample order against an index of earlier original clips.
Only the query is copied, one clip at a time; each cadence caps queries
at 250,000 samples, 100,000 distinct votes and 4,096 verified hypotheses.
Suppression and skips are reported separately. Verification uses the usual
RGB, orientation, contrast and temporal-variation tests. The independent
`reverse` report contains original decoded timestamps and a signed time
map (rate -1). It does not enter ordinary timeline reconstruction or
desktop/detail report indexing. This searches fixed-speed reversal, not
reversed variable speed, arbitrary geometry or combined photometric edits.

### Fixed-angle rotation (experimental)

Run `uncopy find-excerpts --rotation-search --json-report evidence.json ./Videos`
to search for fixed rotations about the frame center. The model assumes a
same-size canvas, black fill and unchanged playback speed. It samples full
thumbnails at 4 Hz, including on dense scans, and can reuse the ordinary
fingerprint cache. Two central RGB patches propose time offsets. Three
anchors per offset estimate direction, angle and aspect ratio in both file
orders. The model must improve on quarter turns before RGB sequence and
motion verification.

The independent `rotation.matches` collection labels the transform
`FixedRotation`. Apply `clockwise_degrees` to the left image to align with
the right. Negative angles mean counterclockwise. `estimated_aspect` is a
fitted width/height hypothesis from nine presets between 0.5 and 2.0.
The model searches five-degree steps and refines to integer degrees.
Neither estimate is measured camera metadata. RGB error refers to the
warped thumbnail. Temporal coverage cannot establish that clipped corners
or other spatial detail survived. Desktop review, timeline reconstruction
and detail export currently use ordinary matches.

The pass reports `skipped_budget` above 250,000 decoded full-frame samples
before downsampling. Per query it skips buckets above 1,024 postings,
keeps up to 32,768 offset bins and tries up to 32 fits. Inspect suppression
counts before interpreting a missing match. Off-center rotation, moving
crops, stabilization, different canvas sizes and very short or low-motion
overlaps can all defeat this search.

Repeated scenes can support multiple offsets. Rotation candidates are
ranked together for a file pair regardless of source direction. An overlap
exceeding 0.25 seconds on either file marks both candidates `ambiguous`,
including ties. The `review.higher_scored_overlap` flag distinguishes a
strictly better-scoring alternative. Rank is a review aid, not proof.

### Local regions (experimental)

Run `uncopy find-excerpts --local-search --json-report regions.json ./Videos`
to compare independently cropped videos or find a clip inside another
video. The separate `local.matches` collection compares two rectangles on
the existing 64-unit coordinate grid. A match explains only those regions
during the reported intervals. Even if the intervals cover both timelines,
the surrounding images, tracks and quality may differ. The desktop viewer
and ordinary review groups do not yet include this evidence.

The pass uses cached 16×16 full-frame thumbnails at 4 Hz. High-contrast
patches vote for a common spatial mapping and time offset. At equal scale
the overlap must span at least half of each axis on both frames. The
half-size and experimental three-quarter-size inset models require the
complete inset to fit inside the canvas. The latter uses an isolated
coarser descriptor family and area-resampled verification. Refinement
moves each coordinate by up to three grid units. Cells crossing an inset
boundary are excluded on both sides, with conservative integer source
bounds for the three-quarter scale. Reported coordinates are estimates at
thumbnail resolution, not native-pixel precision.

At least five distinct increasing frame pairs and multiple patch positions
must support a proposal. RGB sequence verification and signed motion checks
then run on the projected regions. A mean RGB error above 10 and up to 13
requires at least eight transitions at each of three time scales, mean
change of at least 6 and relative error at most 0.15 at each scale. Inspect
`motion`, `review` and `ambiguous` when comparing competing locations.

The target index is split deterministically into shards of at most 32,000
actual 4 Hz samples, preferably with at most 16 files per shard. If the
file cap would require more than 64 shards, the pass falls back to the
sample-only partition. Use `--local-shard-files N` with `--local-search`
to tune the preferred cap; zero disables the document cap, not the sample
cap. Smaller caps can improve recall but increase repeated query work.
The report records the requested cap and any relaxation. A file queries all earlier target shards, so sharding
does not exclude cross-shard file pairs. The pass is explicitly skipped
if a single file exceeds the per-shard limit or more than 64 shards are
required. Index memory is bounded per shard; query work and the total
number of possible fits can grow with the number of shards. Sharding does
not guarantee complete retrieval when posting or candidate limits bind.

Each frame supplies up to 66 patches with three keys each. Integral RGB
sums preserve exact integer cell averages. The coarse 3:4 descriptor
family indexes the two patch scales separately, retrieving only the
opposite scale. Buckets over 128 postings are skipped. Within each
query/shard, document and posting frequency weight distinct temporal
support; the strongest 16 supported hypotheses retain priority, followed
by opportunities for other targets.

At most 32,768 distinct geometry/offset combinations accumulate in a
bounded hash map. The final quarter is reserved for rare keys: at most
16 postings, four documents, and no average burst above four patches
per target frame. Common keys may still reinforce an existing hypothesis.
Reservation reduces capacity available to common-only matches; it is not
proof that suppressed hypotheses are false. The final shortlist is sorted
by a total deterministic ordering independently of hash iteration order.
Up to 128 coarse anchor screens select at most 32 expensive refinement
fits without changing the original anchor rejection threshold.

The JSON report distinguishes `supported_fits`, `screened_fits`,
`rejected_anchors`, `verified_fits` (submitted to refinement, not accepted
matches), and `suppressed_fits` (supported but not screened). It also
reports target shards, maximum files per shard, whether the preferred
document partition was relaxed, sampled and repeatedly queried frames, peak index
keys/postings, posting visits and generated bins. Rare/common admissions
sum to generated bins; reserved rejections are a subset of suppressed
votes, counting attempts rather than distinct omitted hypotheses. Bursty
lookups count keys exceeding the average per-frame patch multiplicity.
Separate timing telemetry reports view construction, feature extraction,
retrieval, screening/refinement and index insertion. Timings are not
evidence parity requirements. Repetitive footage can still exhaust limits;
missing matches are inconclusive. The search assumes
constant normal speed, fixed placement and matching orientation. It does
not fit continuous scale, perspective, moving windows or joint rotation
and inset edits.

### Independent visual decode concurrency

`--decode-jobs` sets the visual fingerprint queue ceiling independently of
`--jobs` (inspection and matching). Without either scheduling option the limits are shared. For example, `uncopy find-excerpts --jobs 20 --decode-jobs 4 --hwaccel cuda ./Videos`
requests four concurrent decode groups and up to twenty general workers.
This does not guarantee GPU utilization or throughput, and it does not change
sampling, fingerprint cache keys, matching order, or retry policies. The visual
report records `metrics.decode_jobs`; pair execution records `decode_workers`.

For software scans, try `uncopy find-excerpts --decode-cpu-budget auto ./Videos`.
This experimental option uses available logical parallelism once at startup.
A number from 1 to 256 sets an explicit input-thread ceiling. The planner
uses one decoder thread below four, two at budgets 4–7, and four at 8 or
more. It fits up to four workers within that budget, independently of
inspection and matching jobs. For example, a budget of eight selects two
workers with four input threads each. Filters and other work are additional.
The planner cannot distinguish performance and efficiency cores, measure
competing load or control total CPU and memory use. It never switches
decoder profiles partway through a scan.

Use this option on `find-excerpts` or `compare-timelines` without explicit
`--decoder-threads`, `--decode-jobs` or hardware acceleration. Resolved
thread counts select the same cache namespace as their manual equivalents.
Changing the thread count can trigger a cold scan. For repeated measurements
see [calibration](decoder-experiments.md#evidence-gated-calibration-66).

The separate experimental CLI `--checkpoint-seconds 5..120` profile
requires strict persistent caching and narrowly supported software inputs.
See [reconstructible raw-grid checkpoints](decoder-experiments.md#reconstructible-raw-grid-checkpoints-76)
for eligibility, storage costs, failure behavior and the limitations of seek parity.
