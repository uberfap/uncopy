# Beta.3 decoding experiments

Measurements from 14 December 2026 for [#51](https://github.com/uberfap/uncopy/issues/51),
[#59](https://github.com/uberfap/uncopy/issues/59), [#60](https://github.com/uberfap/uncopy/issues/60)
and [#61](https://github.com/uberfap/uncopy/issues/61). These are small generated Linux
controls. Keep the one-thread file-backed reference. For this host, trying
additional software decoder threads was more promising than discarding frames.

## Ordinary scan

The scan first selects a library-wide cadence. Cached scans group identical
content and process long groups first. FFmpeg decodes the first non-cover
video stream, applies display metadata and selects the first frame in each
PTS bucket. The reference converts the selected pixels to RGB before area
scaling to 64×64. Rust pairs the raw frames with showinfo slots, tests
stable borders and computes 16×16 RGB thumbnails. Dense matching also
uses a 4 Hz view of the same decode. Secondary crop search needs the
original grids. The separate spatial raster batch decoder uses a synthetic
fps schedule and is unsuitable as a drop-in source of sampled PTS.

A first run of 144d0515ba825253804fe154fe76dcfcc7b81910 spent 2.944
cumulative worker seconds inside decoder attempts and 0.011 constructing
fingerprints, with 2.352 s of load/decode wall time. This includes FFmpeg
startup, demux, codec work, conversion, scaling, output and waiting.
Streaming overlaps some fingerprint work with that interval. Neither
worker durations nor separate null-output experiments can be subtracted
to obtain precise codec or transfer times.

### Reproduce the controlled comparison

Build the CLI in separate checkouts at the commits below with
`cargo build --release --locked -p uncopy`. Run the harness from
dd4eef49a427a1a402f9bfbca1c322fef0c7756c or later.

```sh
python3 tools/decoder_benchmark.py --uncopy ./candidate/uncopy --reference ./beta2/uncopy --generated --output-dir ./bench --profiles software software-stream software-threads4 software-stream-threads4 --jobs 2 --warm --repeat 3
```

| Build | Commit | Local release executable SHA-256 |
| --- | --- | --- |
| beta.2 tag | a9eb44ffea56d425a51139267f33a40a81c8052c | 9b5bf05d3c048617ee5aa066a12873dc34f75ba4a94a173abb450d82d3699f84 |
| beta.3 core and CLI | c163c31b4ed553a67030811a5e2048b050d24d4b | 23c83b0b47a4c5a5c748dabbe9a68c67712b246741219153f002629b9f57e8d1 |

Linux x86-64, AMD EPYC 9V74, nine available logical CPUs, Rust 1.100.1,
FFmpeg and ffprobe 7.1.6. Two workers, dense, strict cache validation.
The four silent controls include 30 s 720p H.264 at 30 fps, a 5.25 s
resized quarter-turn starting at 11.375 s, a padded VFR MPEG-4 excerpt
from the beginning and unrelated static bars. Fresh independent caches
per build, profile and trial. Warm passes reused only the preceding cold
cache. Executable and input hashing outside the measured interval warms
the OS cache. CPU clock, thermal effects and host contention were not controlled.
A preliminary matrix overlapped test jobs. The table uses a separate repeat
after those jobs finished.

Each row has its own one-thread beta.2 comparison run first in each pair.
Times and sampled fps are medians. Ratios divide sums across the three
paired runs. Cold wall includes startup and report output.

| Candidate | Beta.2 cold wall (s) | Cold wall (s), range | Load/decode (s) | Samples/s | Cold wall ratio | Load/decode ratio | Warm wall (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 thread | 3.493 | 3.277 (3.167–3.307) | 2.803 | 149 | 1.06× | 1.09× | 0.290 |
| 1 thread, streaming | 3.360 | 3.077 (3.056–3.810) | 2.559 | 163 | 1.04× | 1.07× | 0.249 |
| 4 threads | 3.630 | 1.757 (1.734–1.766) | 1.251 | 334 | 1.98× | 2.31× | 0.232 |
| 4 threads, streaming | 3.222 | 1.624 (1.550–2.104) | 1.183 | 353 | 1.87× | 2.14× | 0.282 |

All 48 rows passed the evidence checks. Each cold scan observed 418
sampled frames and retained 490 fingerprints including the border view.
Streaming reduced raw temporary output from 5,136,384 to 884,736 bytes
(82.8%). Only the padded control required replay. The temporary area
here is memory-backed. A speed benefit from streaming alone remains
uncertain. Logical spool size excludes physical I/O, cache writes and RSS.

Both planted offsets appeared, with zero records involving static bars.
Of 209 alignment records, **207 were off target** under the generated
250 ms median residual test or joined disjoint source intervals.
The test pattern repeats. These counts describe the fixture and cannot
estimate the false-positive rate of a media library. An exploratory
scale-first run changed the count to 202 and failed parity.

Warm runs decoded zero frames. In a separate three-pair test at
585187828411fe88e1455918592eef064b2860fd strict warm wall time fell from
a beta.2 median of 0.458 s to 0.259 s. Four full hashes were retained,
with zero per-file probes and inventory writes. Tool version checks remain.

## Can the decoder be bypassed?

The generated-only lab in 2d674f90401da711f724fe4f8397f670db66a704 builds
36 s, 24 fps H.264 sources with changing seeded color blocks, zero origin
and closed GOPs. It compares unique four-packet SHA-256 sequences in
decode order and votes on presentation offsets. A new soundtrack and
container retained the video anchors. A copied six-second segment also
localized at 8 s. Across all four controls the index missed the rotated,
resized re-encode at 11.375 s. The exhaustive CLI found all three offsets.
Neither approach proposed a source match to the unrelated or static control.

```sh
python3 tools/decoder_research.py --uncopy ./candidate/uncopy --output-dir ./bench
```

For known windows only, the planner merges overlapping GOP dependencies
and seeks to contiguous spans. It keeps source PTS and removes gaps before
comparison. All 12 comparisons matched both PTS and raw grid hashes at
42, 84 and 168 requested samples. Timings below are seconds from one
exploratory pass. The last three columns include source packet indexing,
process startup and the requested source decodes. They exclude query
retrieval, matching and report construction. Supplied windows are an
oracle for measuring seek costs, including windows packet retrieval missed.

| Size | GOP (frames) | Decode to null | Full RGB grids | 1 window | 2 windows | 4 windows |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 640×360 | 24 | 0.478 | 0.531 | 0.281 | 0.484 | 0.725 |
| 640×360 | 192 | 0.515 | 0.534 | 0.345 | 0.521 | 0.709 |
| 1280×720 | 24 | 1.283 | 1.523 | 0.405 | 0.719 | 1.444 |
| 1280×720 | 192 | 1.232 | 1.234 | 0.620 | 0.904 | 1.591 |

Discarding non-reference frames changed PTS despite returning 288 samples.
Skipping loop filtering and scaling before conversion changed RGB at
unchanged PTS. Four-thread decoding and slice threading preserved these
fixtures. None of those results proves equivalence on another codec.
Packet equality cannot establish orientation, decoder state, timeline,
track equivalence or retention safety.

## Native and keyframe prototypes

Optional research script 3124173769914c28e529f8b8732a3b92a53097d0 uses
PyAV 19.1.0 in a separate Python environment. No extra production dependency.

```sh
python3 tools/decoder_native.py --output-dir ./bench --repeat 3
```

Native PTS and RGB hashes matched all 288 samples in six 720p runs.
With one-second GOPs the median in-process extraction took 1.935 s
against 1.175 s for CLI grid output. With eight-second GOPs it took
1.908 s against 1.232 s. These implementations differ in libavcodec
version (63.24.100 vs 61.19.101), Python overhead, copying and hashing.
This prototype gives no reason to replace the subprocess. Evaluating
Rust bindings such as ffmpeg-next or rsmpeg would also require an ABI,
redistribution, crash isolation and Windows packaging plan.

A second experiment decoded keyframes to 8×8 grayscale, tried eight
orientations against the dense short query and sought the proposed
source interval. One-second GOPs found both 5.25 s re-encodes in each
trial. Eight-second GOPs found the one starting at 11.375 s with a single
vote and missed the one starting at 17.375 s every time. No unrelated
query generated a proposal. All nine returned source windows matched
exhaustive source grids. This tests proposal and source decoding only.

A gap longer than the excerpt can hide every shared frame from a
keyframe-only channel. Even a shorter gap cannot guarantee informative
or aligned evidence. Preserve exhaustive scans. Future work should test
independent audio and visual retrieval, VFR, open GOPs, display matrices,
short silent clips and discontinuous origins before allowing any shortcut.
On GPU hardware, compare decoder utilization, resource failures and
transfer time separately. Selection before scale still needs dependency
decoding. This host had no exposed GPU, so the Windows hardware gate remains open.

## Technical references

- [FFmpeg selection source](https://ffmpeg.org/doxygen/trunk/f__select_8c_source.html), [seeking](https://ffmpeg.org/ffmpeg.html), [discard controls](https://ffmpeg.org/ffmpeg-codecs.html) and [packet hashes](https://ffmpeg.org/ffprobe.html)
- [NVDEC programming guide](https://docs.nvidia.com/video-technologies/video-codec-sdk/13.0/nvdec-video-decoder-api-prog-guide/index.html) and [FFmpeg licensing](https://ffmpeg.org/legal.html)
- [PyAV reformatting](https://pyav.org/docs/stable/api/video.html), [ffmpeg-next](https://docs.rs/ffmpeg-next/) and [rsmpeg](https://docs.rs/rsmpeg/)
- [Video Similarity Dataset and Challenge](https://arxiv.org/abs/2306.09489) and [Video Similarity and Alignment Learning on Partial Video Copy Detection](https://arxiv.org/abs/2108.01817) motivate measuring localization separately from candidate detection.

## Optional resource telemetry (#64)

Run the same evidence-gated comparison with `--resources` to collect
bounded per-pass process-tree and NVIDIA device-wide observations:

```sh
python tools/decoder_benchmark.py --uncopy ./candidate/uncopy --generated --output-dir ./bench --profiles software cuda cuda-thumbnail cuda-thumbnail-selected --jobs 2 4 --warm --resources
```

Install psutil in the benchmark Python environment if host counters are
wanted. NVIDIA counters require nvidia-smi on PATH; no new dependency is
required for ordinary runs. The monitor samples host counters at roughly
100 ms and invokes nvidia-smi at roughly one-second intervals, plus query
latency. Short passes can finish before a sample. Missing/denied/unsupported
counters are not zero. Host CPU and OS I/O totals are lower bounds over
observed process lifetimes; RSS is a sampled sum (shared pages may be
counted twice). A process that exits between polls can be missed. GPU
compute and video decode utilization are separate, device-wide observations,
not proof of the requested backend or attribution to Uncopy. Sampling adds
overhead and shutdown is bounded; compare instrumented passes only against
similarly instrumented passes. No paths, process IDs, device UUIDs or
names are stored in the resources block. The ordinary report and benchmark
provenance still contain local media information and should stay private.

To measure monitoring overhead on the same generated input bytes, with fresh
caches and alternating order:

```sh
python tools/decoder_resource_controls.py --uncopy ./candidate/uncopy --output resource-controls.json --repeat 2
```

The control requires identical evidence between monitored and unmonitored
passes and reports both child wall time and complete pass time (including
collector shutdown and report loading). It does not impose a universal
overhead threshold; short clips and unavailable hardware can give noisy
ratios. Collector shutdown time is also available in each monitored row.

## Evidence-gated calibration (#66)

Rather than treating a single worker/thread count as optimal for every
codec and machine, use repeated measurements of the same input set.
This advisory tool does not write settings or launch a scan.

```sh
python tools/decoder_benchmark.py --uncopy ./candidate/uncopy --generated --output-dir ./bench --profiles software software-threads2 software-threads4 software-stream software-stream-threads2 software-stream-threads4 --jobs 2 4 --repeat 3 --counterbalance --warm
python tools/decoder_calibration.py ./bench/decoder-REPLACE-WITH-RUN/summary.json --cpu-budget 8 --baseline-jobs 4
```

Replace the placeholder with the summary path printed by the harness. A
representative small private subset may be used instead of generated files
using the existing benchmark syntax. Keep those reports local. The tool
requires at least three repeats and an ordinary software baseline with
the specified worker count. It rejects incomplete, failed or drifting
passes, requires the same executable identity, checks warm-pass evidence
when requested and reference parity when supplied, and uses an explicit
input decoder-thread budget (not a total CPU resource cap).

Beta.4 also requires identical sorted fingerprint payload digests across
the software control and every compared pass, one completed entry per
distinct input hash. This checks a multiset, not path-to-digest association.
Older summaries lacking payloads cannot authorize a recommendation.
The tool checks reported worker counts, diagnostics and invariant counters.
Generated controls must locate both planted excerpts and return no matches
against the static bars. Off-target alignments on the repetitive test pattern
remain separately reported.

A candidate is recommended only when its slowest cold pass beats the
fastest baseline pass by at least 10% (configurable). Otherwise retain the
baseline. Results are advisory, fixture-specific and not statistical
confidence intervals. Hardware and changed color conversion profiles can
be measured but are excluded from recommendations; requesting a GPU
backend or seeing device-wide utilization does not prove execution on
that backend. Calibration is a precursor to adaptive scheduling, not an
implementation of dynamic heterogeneous worker queues.

Optional `--counterbalance` reverses the profile/worker combination order
on even repetitions after the first software evidence reference has been
established. It reduces a systematic ordering bias, but does not eliminate
thermal effects or control OS cache state. Paired reference builds still
run before their candidates. Order is recorded in benchmark provenance.

### Worker/thread sweep, one command (#66)

Use the previously verified eight-source Windows cohort from the stable
mixed decoder validation (the earlier `mixed/decoder-*/summary.json`), or
provide a new small, representative set of explicitly selected files.
On Windows PowerShell, from the checkout:

```powershell
py -3 tools/decoder_worker_sweep.py --uncopy (Get-Command uncopy.exe).Source --previous-summary 'C:\path\to\mixed\decoder-run\summary.json' --output-dir .\decoder-sweeps --cpu-budget 12 --baseline-jobs 3 --jobs 2 3 4 6 --repeat 3
```

Replace `--previous-summary ...` with `--generated` for synthetic controls,
or place `-- 'C:\path\one.mp4' 'C:\path\two.mp4' ...` at the end instead.
The prior-summary path reuses and rehashes the complete known eight-file
cohort, not only GPU-eligible inputs. Run while other scans are stopped;
reports and original paths remain local. `--resources` adds optional resource
monitoring; keep it consistent across comparisons.

The command measures ordinary software, two-input-thread and four-input-thread
profiles by default, both cold and warm, using a fresh fingerprint cache for
every trial. Alternatives are pruned *before execution* if their requested
input threads exceed `--cpu-budget` (e.g. 4 workers × 4 input threads is skipped
at budget 12). The explicit baseline runs first; subsequent repetitions
alternate the matrix order. Optional `--profiles` can include software streaming
and eight-input-thread profiles. This budget does not cap filters, hashing,
output or operating-system threads; fresh caches do not mean cold OS caches.

The runner pins the SHA-256 of the scanner, all input bytes and PATH-resolved
FFmpeg/ffprobe executables and checks them outside the timed interval at each
pass boundary. It insists on exact software and warm payload multiset parity,
report evidence, diagnostics and invariant counters, and complete repetitions.
It writes a local `recommendation.json` next to the retained benchmark run.
A failed/interrupted/mismatched sweep does not yield a new configuration;
`retain_baseline` means there is no robust measured gain, while `invalid_sweep`
or `invalid_baseline` means the evidence gate could not authorize a recommendation.
Timing is still subject to thermal/load variation and dynamic libraries are not
independently fingerprinted. No scanner defaults or machine settings are changed.

## Reconstructible raw-grid checkpoints (#76)

This independent, experimental Rust scan profile is not the earlier
hash-only Python lab. The explicit CLI flag `--checkpoint-seconds 5..120`
requires a strict persistent cache and the software decoder (one input
thread by default, optionally 1..8), no crop search, no streaming, no changed
color conversion and no partial recovery. Checkpoint admission is exposed
by the library scan CLI, not the desktop or pair CLI.
The v2 experiment accepts zero-origin H.264 MP4/MOV timelines with
matching nominal and average rates at 24, 25, 30, 50, 60, 24000/1001,
30000/1001 or 60000/1001 fps, an integer frame period in stream ticks,
consistent frame count and exact duration_ts, no exposed stream side data,
and a duration no longer than six hours. Fractional tails are permitted.
Unsupported sources fail visibly. Header metadata and finite overlap
checks cannot prove arbitrary seek equivalence; the profile has a
separate cache namespace, and must remain opt-in.

```sh
uncopy find-excerpts --cache-dir ./cache --sampling dense --checkpoint-seconds 60 ./known-supported.mp4
```

Each completed window stores raw RGB grids and the actual reported
timestamps, with exact integer-PTS checks during decoding. Adjacent
windows decode an additional second of overlap and require byte-for-byte
and timestamp equality there. Only complete records are atomically
published, checksummed and keyed to the source hash, decoder/tool version,
cadence, window plan and interval. The source is rehashed before
publication and again after replay. Missing or corrupt records are
recomputed; inconsistent overlaps fail without publishing a complete
fingerprint. The complete sequence uses the ordinary full-video border
normalization. A successful fingerprint publication removes its known
raw records; interruption before that leaves reusable windows. Directory
metadata is not fsynced, and checksums are not authentication against a
maliciously modified cache. Concurrent runs can lose temporary resume
opportunities if a sibling publishes a complete fingerprint.

At 8 Hz, uncompressed 64×64 RGB grids cost about 354 MB per hour before
one-second overlaps and headers. An incomplete six-hour file may retain
over 2 GB of records, and whole-source rehashing per window adds I/O.
Report checkpoint counters distinguish decoded and reused windows and
logical bytes written. Progress during this prototype is per decoder
attempt; full-file completion remains authoritative. No speed or exact
evidence claim until generated and representative parity controls pass.

### Rational timeline controls (#78)

On local FFmpeg 7.1.5, 16/16 manual generated comparisons matched all
sampled timestamps, integer PTS, overlaps and raw RGB grid hashes for
the eight listed rates at 4 and 8 Hz. Clips were approximately 7.2 s,
with fractional durations and B-frames, and three-second research
windows with one-second overlap. This was an independent FFmpeg
control, not an execution of the committed Rust profile.

The v2 format binds the exact frame count, frame ticks and timebase to
each record header and isolates completed fingerprints and raw records
from the v1 experimental profile. The predicted first frame in bucket k
is ceil(k * timebase / (cadence * frame_ticks)) * frame_ticks, in stream
ticks. Expected final sample count is derived from the last actual
frame's bucket rather than the rounded container duration. A missing,
extra or displaced integer timestamp causes refusal, not interpolation.
Header agreement and overlap remain necessary but not sufficient proof
of arbitrary seek equivalence. Generated tests now compare fingerprint
payloads at five non-reference rates, both cadences, and fractional tails.

### Bounded lossless checkpoint packing (#80)

New writers choose between uncompressed v2 records and losslessly packed
v3 records. Readers accept both with the same v2 source/profile namespace.
Each packed RGB grid uses raw, horizontal or within-record temporal
prediction, with fixed-size 32-byte residual blocks using 0, 1, 2, 4 or
8 bits per zigzag value. The complete packed representation must be
smaller than the raw alternative. No dependency or change to the
fingerprint format, sampling, source validation or overlap contract.
The decoder validates the checksum and bounded record size first;
the expected sample count, never a payload-declared size, determines
maximum expansion. Invalid modes, widths, truncation and trailing bytes
are rejected. There is no dependency between separate records.
The JSON checkpoint counters expose actual `bytes_written` and equivalent
`unpacked_bytes` for newly written windows. They are logical bytes, not
physical disk usage. Older experimental readers do not understand v3
packed records and will recompute them rather than use incorrect data.

### Optional bounded verification batching

`--checkpoint-batch-windows N` (1..8, default 1) controls how many new
windows can be held in memory before rehashing the full source and
publishing verified records. Pending prepared records are capped at
16 MiB per active worker, counting encoded payloads, timestamps and
record framing. Current-window, packing, overlap and fingerprint buffers
are additional. A batch that would exceed the cap is committed first. The default retains per-window publication.
Every window checks source metadata before reading/decoding and after
a new decode; full source content is verified before publishing any
batch and before returning a completed fingerprint. No pending record
is written to disk before that full hash passes. A process kill can
lose the entire unverified batch; with 60-second windows and N=4 this
can mean up to four minutes of logical work plus seek dependencies,
subject to the memory cap. This is a deliberate opt-in tradeoff, not
metadata-only validation. Batch size is excluded from fingerprint keys.
`checkpoint.verification_batches` counts successful batch hash guards,
not all source hashes (initial/final verification is separate).

### Evidence-gated checkpoint measurements

```sh
python tools/checkpoint_benchmark.py --uncopy ./candidate/uncopy --output-dir ./bench --generated --seconds 5 --batch 1 4 --repeat 2
```

This compares fresh ordinary, per-window and batched checkpoint scans,
plus their warm passes, in independent caches. All reports must be
complete; exact evidence and sorted fingerprint payload SHA-256 digests
must agree with the ordinary reference. The generated pair must match.
The summary measures elapsed wall and fingerprint-stage seconds,
actual committed checkpoint bytes versus uncompressed bytes, and source
hash counts; aggregates are emitted only if every pass is valid.
The source and executable are hashed before and after each pass outside
the timed interval. OS caching is not controlled; the generated pair
is not representative of a real library. For private measurements,
omit `--generated` and provide an explicit small supported file list
after `--`. Reports and logs remain local and may contain private paths.

### Resume a checkpoint benchmark suite

After interruption, repeat the same benchmark command with
`--resume /path/to/bench/checkpoint-…` (the run directory printed with
`--progress`). Keep the original run directory and all original inputs.
The tool verifies the same ordered benchmark plan, platform, executable,
FFmpeg tools and source bytes, then copies and revalidates the contiguous
prefix of successful cold/warm profile pairs into a new run directory. It
preserves the original timings for reused pairs and reports their count
as `resumed_passes`. The two passes of an incomplete profile restart
with a new cache. Changed or missing saved artifacts fail closed; to
retry without them, start a new suite without `--resume`.

This resumes the measurement suite, not a scan of a partially decoded
video. Saved timings can span separate sessions, so changes in system load
or thermal state still matter. Resume only from run directories you
created and trust; the manifest is a local recovery record, not a signed
attestation. Keep the same output directory for generated runs. Do not
share `resume.json` or the run directory: they can contain private paths
and fingerprints.

### Selective checkpoint admission for mixed libraries (#82)

The strict experimental software profile remains the default when only
`--checkpoint-seconds` is requested. Add `--checkpoint-auto-min-seconds N`
(1..21600) to opt into ordinary decoding for files shorter than N seconds
or whose successfully probed metadata does not meet the supported exact
CFR admission rules. For example:

```sh
uncopy find-excerpts --cache-dir ./cache --sampling dense --checkpoint-seconds 60 --checkpoint-batch-windows 2 --checkpoint-auto-min-seconds 300 ./Videos
```

The example chooses five minutes as a provisional threshold, not a measured
optimal value. Short files skip the extra metadata probe. A verified completed
checkpoint fingerprint skips the additional admission probe on strict
warm hits. Longer misses and corrupt entries still require admission. Both routes
still require strict source identity. Ordinary files use the existing
ordinary fingerprint namespace (including timeline recovery keys);
checkpoint files retain the separate checkpoint namespace. No promotion
of experimental fingerprints into the ordinary cache. The inventory
remains scoped to the requested scan profile. JSON reports record each
sequential admission in `decoder.checkpoint_sequential` with its path and
reason, including cache hits. Unsupported metadata is not evidence that
a source is damaged. Probe failures, source changes, I/O errors, window
decode failures and overlap mismatches are not silently downgraded.
The Windows desktop exposes an opt-in software profile under
[Decoder settings](../desktop/README.md#recovering-an-interrupted-scan-on-windows).
Hardware checkpoints remain unsupported.

### Checkpoint progress semantics

The core emits logical assembled-window coverage separately from actual
decoder timestamp advance and sample counts. Restored windows advance
coverage without creating decoder attempts or sampled-fps credit. New
windows advance cumulative coverage after overlap validation and assembly;
verification batches may still be pending. This is not a durable saved
fraction or a proof that a complete fingerprint has been published.
The CLI no longer resets the displayed video position or labels each
new window a retry. The machine-readable progress-v1 shape stays unchanged
for strict desktop readers; only its existing resolved-seconds value uses
the more accurate logical coverage. The public Rust ScanProgress enum
gains VideoCoverage; exhaustive downstream matches must handle it.

### Continuous Rust checkpoint transport (#86)

Add `--checkpoint-continuous` to an explicit checkpoint profile to request
one FFmpeg child per contiguous gap. The transport retains its separate
cache signature from independently decoded windows. A cold scan runs a
single session per source. Recovery validates records in timeline order,
looking ahead at most one valid record beyond a gap. It decodes missing
or damaged windows together and checks the actual one-second lookbehind
against the left neighbor. The next saved record must agree byte for byte
with the repaired tail, including timestamps, before the boundary window
can be published. A disagreement fails the scan. Restored windows count
toward coverage once. New sessions and their lookbehind count as work.

Extra seeks can be costly on fragmented caches. [FFmpeg input seeking](https://ffmpeg.org/ffmpeg.html#Main-options)
can decode and discard frames before the requested position. Sample
counts therefore measure selected output, not all codec work. The
additional lookahead retains at most one decoded checkpoint record
(121 s at 8 Hz, about 11.35 MiB of RGB), outside the pending batch cap.

The initial continuous implementation used independent growing temporary
raw and diagnostic file spools. The integrated version replaces them with
bounded RGB and timestamp channels, checked plan-derived lengths and an
idle watchdog. Final assembly uses the verified records described below.
Publication and
strict source hashes are included in the observed session timer, and
`checkpoint.decodes` counts newly reconstructed windows, not subprocesses.
The decoder-process and sampled-work metrics count actual session output.
Pending unverified batches are never durable. A failed child can retain
only already published verified records; the complete fingerprint is not
published. No default, VFR, hardware or desktop promotion is implied.

The product checkpoint benchmark now accepts `--continuous`. It runs
both transports at each requested batch size with fresh caches, checks
explicit profile provenance, limits the continuous cold session count to
at most one per source, and records decoder processes and sampled work.
No performance aggregate is produced if any evidence/payload comparison
fails. A valid generated result remains a fixture measurement, not a
representative library or physical GPU benchmark.

#### Independent transport measurements

The separate research lab #85 (db71e77, Linux run 49335267520) passed
four real FFmpeg kill/restart controls, including checksum repair and
zero-decode warm restoration. Each clip was 24 s, 640x360, 24 fps H.264
with 48- or 192-frame GOP. Exact ordered integer PTS, displayed times
and RGB-grid digests matched uninterrupted reference in all four cases.

| GOP | Hz | Ordinary (s) | Four segments (s) | Continuous (s) | Resume after two windows (s) |
| --- | ---: | ---: | ---: | ---: | ---: |
| 48 | 4 | 0.360 | 0.475 | 0.392 | 0.219 |
| 48 | 8 | 0.331 | 0.477 | 0.355 | 0.224 |
| 192 | 4 | 0.359 | 0.613 | 0.499 | 0.279 |
| 192 | 8 | 0.335 | 0.619 | 0.341 | 0.260 |

One trial per configuration. Continuous and resumed include publication
of raw records and strict source hashing; four independent segments
exclude checkpoint writes and overlap. Interruption itself is paced
and not timed as a throughput result. This is a separate Python lab,
not Rust product wall time or a natural-library speedup. The product
matrix now also covers continuous mode at five fractional/nonreference
frame rates and both sampling cadences; its exact-head CI is required.

### Bounded continuous stdout/stderr pipes (#88)

FFmpeg's raw RGB stdout and showinfo stderr are read **concurrently** by
separate threads. A bounded eight-grid channel (8 × 12,288 bytes = 96 KiB)
and a bounded 64-timestamp channel (512 bytes of timestamp values, excluding
channel bookkeeping) preserve sample order and provide backpressure. Every
accepted frame has a corresponding parsed timestamp whose integer PTS is
checked against the exact CFR timeline. Additional partial/extra grids,
incomplete showinfo lines, unexpected EOF, and displaced timestamps fail
closed. Individual diagnostic lines are bounded to 64 KiB.

The queue limits exclude kernel pipe buffers, diagnostic line buffers,
worker stacks, the current record (up to 120 seconds plus lookbehind),
the bounded pending batch (nominally 16 MiB), and the retained thumbnails.
These are **not** a total-RSS budget. On a failed consumer
operation the direct FFmpeg child is killed and reaped, channel receivers
are dropped, and workers are joined; successful EOF similarly requires
both streams to finish cleanly. The idle guard applies to the next paired
sample and to child exit. As with the preceding experiment, this is **not**
a general guarantee of descendant-process cleanup on every OS.

This branch intentionally preserves the existing continuous fingerprint
signature, verified checkpoint record format, full source hashes, prefix
restore and overlap comparison, and default scan behavior. The transport
is an implementation detail, but byte-for-byte evidence/payload parity and
restart controls remain required before integration. Do not claim a disk,
RAM or end-to-end speed improvement until the exact Rust build and
generated/product comparisons have been verified on Linux and Windows.


### Threaded checkpoint decoding (experimental)

The software checkpoint profiles accept the existing `--decoder-threads 1..8`
setting (generated cross-thread tests cover 2, 4 and 8). Only the input decoder thread count changes; filter
and rawvideo encoder thread counts remain one. The default remains one.
The thread setting is already included in the fingerprint and checkpoint
cache identity, so do not expect to restore records written by another
thread profile. Exact CFR admission, integer timestamp checks, overlap
validation and strict source verification are unchanged.

The rational CFR regression exercises both segmented and continuous
transport with B-frame H.264 fixtures at integral and fractional rates.
It compares complete payloads and matching evidence to the single-thread
ordinary reference. This is a correctness gate, not a throughput estimate.
Hardware modes, scale-first, crop search, fast validation, streaming grids
and partial recovery remain incompatible with checkpoints.


### Verified checkpoint replay (#90)

Both checkpoint transports build FULL thumbnails and observe one global
border detector over owned grids, excluding validated lookbehind. Once
both border axes are impossible, no further border work is needed.
Otherwise retain one 32-byte BLAKE3 digest per window over the entire
decoded record, including overlap and the exact timestamp bits. Only a
surviving region requires rereading the published records in order.
Validate the key, header, size, checksum, packing and times again, then
compare the digest before computing any normalized thumbnail from that
record. A missing, damaged or changed record fails the scan, including
concurrent cleanup by another scanner. Retry with the remaining records.
The cache owner still verifies the full source after replay and cleans up
records only after successful fingerprint publication.

There is no second raw assembly file. Segmented FFmpeg transport may
still spool. The optional JSON field `checkpoint.replay_bytes` counts
logical validated record bytes read for normalization, including headers
and checksums, separately from writes and ordinary restoration reads.
It does not measure physical device traffic. Ordinary streaming retains
its prefix spool because later frames cannot invalidate borders in a
shorter recoverable prefix. No change to eligibility, evidence format,
cache keys or default decoder settings.

### Compact pending verification batches (#99)

Losslessly prepare each complete, validated window before adding it to
the pending batch. The retained prepared payload uses boxed slices, and
its encoded bytes plus timestamp and record framing bytes count toward
the existing 16 MiB budget. Incompressible windows retain raw bytes.
The current raw window, transient compression allocations, previous
overlap and final fingerprint buffers are outside this bound; it is
not a process RSS limit.

Full-source verification is still mandatory before every batch of
published records. No prepared record is written before that guard.
The configured maximum window count remains eight, and records are
still individually checksummed and atomically published using the
existing format. More highly compressible windows may share a single
verification batch. A process killed before verification may lose
more uncommitted footage than with the prior raw-byte cap.

The redundant full hash immediately before final fingerprint replay
is removed. The cache owner still hashes the entire source after
fingerprint assembly and before returning or publishing it; the
initial pre-decode and per-batch hashes remain. These changes do not
make claims about adversarial concurrent modification or an immutable
source snapshot.

Unit controls require three compressible 120-second windows to fit
one verified batch, an incompressible pair to exceed the cap, failed
verification to publish nothing, and exact restored bytes. FFmpeg
controls also check the source hash count relative to ordinary
decoding, and exact matching/payload parity. Performance remains
unmeasured on representative files.

### Beta.4 development measurements and handoff

The reference was the version-only opening commit `62b60a17`, with the
same engine as beta.3. Generated Linux controls used FFmpeg 7.1.6,
a 65.3 s 1280×720 padded H.264 test pattern and a cropped, resized 5.6 s
re-encode at 30000/1001 fps, GOP limits 97 and 12. Dense sampling,
two workers, five-second windows, batch four. Two counterbalanced
`tools/checkpoint_matrix.py` repeats, including the reference executable,
passed all 24 cold/warm checks with identical fingerprint payloads,
59 alignments, diagnostics and invariant counters. At one thread, median
cold continuous wall time moved from 4.886 to 4.634 s. Logical grid writes
fell from 6,426,624 bytes to zero with 2,620,303 bytes of packed replay
reads. Four-thread ordinary and continuous medians were 2.499 and 3.162 s.
Treat timing differences as exploratory. OS caches and competing loads
were uncontrolled.

For repair, retain the 16 verified records in a disposable cache by
blocking final fingerprint publication with directories at the expected
fingerprint filenames. Remove those empty directories, truncate the
10–15 s record and clone that cache for each run. Three paired trials at
one thread preserved the same evidence and payloads, with no decoder
launches when warm.

| Recovery metric | Beta.3 engine | Gap repair |
| --- | ---: | ---: |
| Median wall seconds | 4.472 | 1.186 |
| Selected decoder samples | 451 | 48 |
| Restored windows | 4 | 15 |
| New checkpoint bytes | 2,258,195 | 195,596 |
| Source bytes hashed | 101,180,754 | 67,658,404 |
| Median peak scanner RSS (MiB) | 7.73 | 7.66 |
| Median peak summed process-tree RSS (MiB) | 62.5 | 71.8 |

RSS sampled about every 10 ms may miss peaks and count shared pages
twice. This measures recovery from one interior fault. It gives no
whole-library cold speedup estimate. Keep experimental settings opt-in.
Next validate longer representative media and multiple fragmented gaps
on Windows before promotion. Preserve strict hashes and the ordinary
partial-prefix fallback. Never publish private paths or input hashes.

### Software CPU budget experiment

Use [the CLI budget option](README.md#independent-visual-decode-concurrency)
to select one software profile at startup. The rule deliberately keeps
the same input thread count throughout a scan, so work stealing and
completion order cannot select a different fingerprint namespace.
It is a bounded heuristic, independent of calibration results.

Linux with nine available logical CPUs, FFmpeg 7.1.6 and the generated
decoder benchmark (720p source, 5.25 s rotated excerpt, padded VFR MPEG-4
excerpt and static bars) completed 36 cold/warm passes. Two and four
workers were crossed with one, two and four input threads, three repeats.
At a nine-thread budget, two workers × four threads had a 1.395 s cold
median versus 2.562 s for four × one. The slightly faster four × four
profile exceeded the budget. A separate three-pair CLI check with four
general workers measured 2.927 s at default settings and 1.421 s with
`--decode-cpu-budget auto`. Manual two × four reopened the automatic
profile cache without launching a decoder. Both excerpts were located,
with zero static negative records. All 207 off-target alignments on the
repetitive fixture were preserved too. Equivalence is not a precision
claim. Validate longer, balanced and mixed workloads on representative
hosts before considering a default change.


### Warm checkpoint admission without repeated probes (#59)

For explicit automatic checkpoint admission, the minimum-duration rule
still applies before any cache lookup. For a strict, fully hashed source
above the minimum, try the completed checkpoint fingerprint for the exact
content, tool/profile signature and sampling cadence before probing
eligibility again. A valid checksummed completed entry can be reused
without launching ffprobe for admission. A missing or corrupt entry, or
an ordinary fingerprint, is not proof of admission: the existing metadata
and timeline checks remain mandatory before checkpoint construction.
Unsupported inputs still take the existing sequential path and report
the same reason. Strict hashing, source-stability checks, cache namespace
and raw record validation are unchanged.

The mixed-library regression requires three full source hashes and only
one eligibility probe on the warm scan of an eligible, short and
unsupported source. A mocked subprocess control forces the eligibility
probe to fail after a completed checkpoint cache has been primed: the
warm cache hit succeeds, but corrupting its completed fingerprint
restores the probe requirement and the scan fails closed. No performance
claim before measured validation.


### Selected CUDA planar host transfer (#107)

An isolated experimental CLI profile, `--hwaccel cuda-planar`, explicitly
requests CUDA surfaces and selects timestamps before downloading full-size
YUV frames. NV12 is restored to yuv420p; P010 is restored to yuv420p10le.
The reference RGB-first area resize is unchanged (unless the user separately
requests scale-first). No GPU resize or lossy thumbnail approximation is
introduced. The existing software, CUDA, fallback and thumbnail profiles
retain their cache identities and behavior.

Admission requires H.264/HEVC 8-bit or HEVC 10-bit 4:2:0 and no exposed
stream side data. Unknown surface formats, failed probing and display
matrix metadata are refused rather than silently using software. This
is a narrow header prefilter, not proof of actual CUDA surface compatibility.
Dynamic format changes and unsupported hardware may fail; no fallback is
promised. The experiment has an isolated cache key.

A local CPU-only FFmpeg 7.1.5 control produced 15 sampled 64x64 RGB grids
from a two-second 1280x720 test pattern. Direct NV12 conversion changed
bytes versus planar YUV420P; conversion back to YUV420P restored all bytes
exactly. The analogous 10-bit P010 round trip also preserved all bytes on
this fixture. This establishes only a conversion-order control, not
NVDEC correctness or hardware throughput.

The default generated decoder fixture suite includes MPEG-4, deliberately
outside this profile's admission. Use `--planar-fixtures` with
`--generated` to replace that padded VFR control with H.264 while retaining
the planted offsets and unrelated static negative:

```powershell
python tools/decoder_benchmark.py --uncopy target/release/uncopy.exe --output-dir cuda-planar-bench --generated --planar-fixtures --profiles software cuda cuda-planar cuda-planar-stream --jobs 2 --repeat 2 --warm
```

Check exact fingerprint payloads, timestamps, evidence, diagnostic and
invariant counters and localization. Additional real GPU controls for
HEVC 10-bit, long GOPs, color range and changes of frame format are still
needed. Keep this profile experimental; no hardware speed or parity
claim from CPU-only tests or mocked subprocesses.


### Bounded stream identity screening (research, #68)

The [original whole-stream identity lab](https://github.com/uberfap/uncopy/blob/f0c2a62e83ffe1f79f32b1468b79ba64e2971c52/tools/decoder_stream_identity.py#L144-L211)
compared packet-only and strict signatures on remux, alternate soundtrack,
rotation, timeline shift, truncation and re-encoding. Its [generated CI](https://github.com/uberfap/uncopy/actions/runs/49302370203)
decoded every input: rotation shared packet payloads but changed displayed
RGB grids. Only the alternate soundtrack matched the strict signature.
That lab capped materialized packet JSON at 4096 packets. The separate
`tools/decoder_stream_screen.py` tool uses a
same-demuxer H.264 header shortlist, then reads ffprobe compact packet
records incrementally. Its digest binds ordered compressed payload hashes,
integer PTS/DTS/duration, size, flags and canonical exposed stream/container
metadata. It rejects missing fields, packet side data, non-monotone DTS,
unknown flags, incomplete packet counts and unexpected probe diagnostics.
It keeps no full packet list. Limits: 128 KiB header output, 4096 bytes per
packet line, 1.5 million packets, six-hour header duration, and configurable
per-probe timeout. The packet-output cap is 768 MB; it is a processing limit,
not a retained allocation. The ffprobe child is killed on timeout or
diagnostics. This is not a general descendant-process containment API.

```powershell
python tools/decoder_stream_screen.py --generated --output stream-screen.json
```

The generated controls include an added-audio positive, rotation and
time-shift negatives, a different demuxer and unrelated content. Every
control is exhaustively decoded for independent grid/time comparison.
The 180-second variant exceeds the earlier 4096-packet bound. In the
[merged Linux CI run](https://github.com/uberfap/uncopy/actions/runs/49430854488)
and a local Linux rerun on v0.6.1 source with FFmpeg 7.1.6, both the
12- and 180-second controls admitted four of six headers and proposed
only the source and its alternate soundtrack. The proposed pair had
identical exhaustive grids and timestamps in both suites. This checks
the screen, not reuse or effective library speed.

An optional **read-only research screen** can quantify candidate groups on
a local library without running video decoding:

```powershell
python tools/decoder_stream_screen.py --library PATH --max-files 500 --output stream-opportunities.json
```

This reports aggregate counts, screened duration, probe times and group
sizes, not paths or digests. Source stat changes cause rejection, but stat
stability is not full content verification. The tool does not authorize
cache reuse or prove display equivalence. Already deduplicated byte-identical
files may be counted, so proposed duplicate duration is an upper bound on
additional avoidable decoding, not measured saved work. Header mismatches
do not establish absence of shared content; cross-demuxer and re-encoded
cases are outside scope. No audio or retention claims. No production hooks.


### Progressive discovery with explicit unknown coverage (#110)

A generated-only lab compares exhaustive 8 Hz RGB grids with actual FFmpeg
codec discard policies (`-skip_frame noref` and `nokey`). Lowering the
filter output cadence alone does not establish that codec decoding work
was avoided. The lab preserves actual selected timestamps separately from
bucket positions and checks their grid identities against the dense reference.

The source is 36 seconds at 24 fps with 24-, 192- or 384-frame GOPs.
Four planted five-second excerpts (including rotation and symmetric crop),
a separately seeded unrelated clip and a static negative remain densely
decoded. Compact 8x8 RGB block averages propose bounded offset/rotation
candidates; score thresholds are fixed research heuristics, not product
matching evidence. Each sparse candidate window is reread at full sampling,
with an explicit selected-frame output limit and exact timestamp/grid
comparison against the dense reference. The lab reports proposal recall,
two-vote recall, localized controls, wrong offsets, unobserved gaps,
verification subprocesses, output samples and elapsed stage times.
No-candidate queries stay unknown; no production analysis is skipped.

Independent local FFmpeg 7.1.5 protocol control (320x240 testsrc2,
36 s, 24 fps, GOP 192, B frames): dense and noref each output 288 grids,
but noref shifts 153 timestamps within their respective buckets; only
135 timestamp/grid pairs are exact. Nokey outputs 5 exact grids at
0, 8, 16, 24 and 32 seconds. Thus a 5-second excerpt starting at 18 s
contains no keyframe anchor. A seek starting at 11.375 s with a 42-frame
output limit reproduced all 42 dense reference timestamp/grid pairs.
This is one protocol check, not an execution of the complete research
lab or an estimate of natural-library recall.

```sh
python tools/decoder_progressive.py --output progressive-controls.json
```

The generated gate requires dense plain/rotation localization, no
verified dense unrelated/static negatives, and exact bounded replay.
Sparse misses and crop misses are measured, not suppressed or treated
as gate failures. This intentionally cannot authorize replacement of
exhaustive analysis. Even identical output sample counts do not measure
all underlying codec work; seek dependencies and startup cost remain.

A local Linux rerun on v0.6.1 source with FFmpeg 7.1.6 reproduced
[the merged CI results](https://github.com/uberfap/uncopy/actions/runs/49430652386):

| GOP (frames) | Dense localized | Nonreference discard localized | Nonreference discard exact grids and timestamps | Keyframes localized |
| ---: | ---: | ---: | ---: | ---: |
| 24 | 4/4 | 4/4 | 252/288 | 4/4 |
| 192 | 4/4 | 4/4 | 283/288 | 1/4 |
| 384 | 4/4 | 4/4 | 285/288 | 1/4 |

All attempted bounded seek windows reproduced the reference; no wrong
offset verified. Nonreference discard was slower than dense in all three
local runs despite the same 288 outputs. Faster keyframe runs had less
coverage: the 192- and 384-frame GOPs returned five and three source
samples respectively, missing three of the four planted excerpts each.


### Audio-assisted sparse visual discovery (#110)

The first version of the research-only hybrid lab added the existing CLI acoustic matcher to
the keyframe proposal pass. On a generated 36-second source with
eight-second GOPs, separate zero-origin WAV tracks supply known audio
offsets for short visual excerpts. One positive has no audio; one
unrelated visual clip deliberately shares the original soundtrack.
An acoustic match does not establish a visual match.

Keep every visual proposal and add at most two ranked acoustic offset
peaks per query, each expanded by one 8 Hz bucket in either direction
and four orientations. Deduplicate candidates and reuse dense seek
windows within the generated run. Every proposed match requires exact
replay of the requested dense reference grids and subsequent visual
descriptor verification. This lab's descriptor is not product evidence.
Report missing audio, proposal sources, correct/wrong offsets, replay
windows and samples, and observed stage costs independently. The
generated gate requires the between-keyframes positive and shared-audio
negative to actually receive the planted acoustic offset. The negative
must not verify visually. Missing proposals remain unknown.

```sh
python tools/decoder_hybrid.py --uncopy target/debug/uncopy --output hybrid-controls.json
```

This experiment uses separately generated WAVs, not arbitrary muxed
audio and video: mapping decoded PCM time to playback time remains a
prerequisite for production integration. Timing excludes fixture
generation and shares selective replay; no controlled end-to-end
acceleration claim. Audio scanning itself has costs and can miss,
mislocalize or find repeated content; it is not an authoritative
exclusion gate. No production hooks or default changes.


### Sharing verified source windows across queries (#61, #110)

Run the hybrid command above to generate the schema 2 research report.
It adds a silent stream copy between keyframes, using the first five
displayed seconds so decode preroll and trailing B frames are excluded
from the query. A unique peak of at least four distinct four-packet
anchors can propose one in-range offset on the fixture grid. The lab
checks all four rotations regardless of payload identity. This bounded
packet index is specific to the short generated clips.

Before seeking, take the union of touching or overlapping half-open
intervals across all queries. Check every returned timestamp and RGB
grid against the exhaustive reference. Search the resulting descriptors
again across queries, restricting offsets **before ranking** to those for
which an entire dense query fits in a decoded interval. The second pass
cannot trigger additional seeks. Every candidate still requires visual
verification. The exhaustive reference is an independent test oracle,
never an input to proposal ranking.

Generated Linux run with FFmpeg 7.1.6, 36 seconds, GOP 192, 8 Hz and
seven queries. Localization includes the correct quarter turn.

| Channels | Planted queries localized |
| --- | ---: |
| Keyframes alone | 1/5 |
| Keyframes and audio | 3/5 |
| Packet anchors alone | 1/5 |
| Combined with covered-window search | 5/5 |

The 12 distinct audio/visual ranges requested 516 samples. The silent
packet copy added 40. Merging all 13 ranges produced four seeks and 178
selected samples, plus five keyframes in the separate sparse pass. The
silent crop was found because another query covered its interval. The
shared-soundtrack negative generated 12 incorrect offset/orientation
proposals. Across all queries 48 incorrect proposals yielded zero false
confirmations. The static control remained unmatched.

Counts compare requested outputs, excluding decoder dependencies.
The 110 dense ticks outside the replay ranges remain unknown. A silent
re-encode without overlapping queries can still be missed. The lab times
packet probing, audio retrieval, shared replay and verification separately.
It does not establish a general speedup or product recall guarantee.

### Replaying proposed encoded-stream groups in an isolated cache (#68)

Run the generated Linux parity control from a repository checkout with
Python 3, FFmpeg and ffprobe on PATH.

```sh
cargo test --release --locked -p uncopy-core --lib generated_stream_reuse -- --ignored --nocapture
```

This test builds eight 36-second 720p files. It requires the screen to group
the original with exactly three alternate soundtracks. Rotation, a timestamp
shift, a different container and unrelated content stay separate. The test
uses a new temporary directory, verifies the full source identities and
decodes one representative. It rekeys only those planted visual entries.
The comparison checks all eight complete fingerprint files under their own
source keys, individual alignments, suppression counts and source identities
against a second, exhaustive cache. Warm replay must launch zero decoders.
The test cannot open a user cache and adds no production lookup path.

With FFmpeg 7.1.6 on Linux, three exhaustive-first trials reduced decoder
launches from 8 to 5 and sampled frames from 2,304 to 1,440. All 21
alignments matched. Median elapsed time was 10.490 s exhaustive and
9.407 s with reuse, including 1.144 s median screening. A separate
single-alias control reduced launches from 6 to 5 but took 8.750 s
against 8.153 s exhaustive. These timings include competing work and
fixed ordering. They establish neither a universal speedup nor display
equivalence for arbitrary inputs. Keep reuse test-only. Never extend a
visual match to audio, track retention or deletion safety.


### Short-excerpt replay when posting bands saturate (#62)

```sh
cargo test --locked --release -p uncopy-core --lib matching::saturation -- --nocapture
```

[The merged tests](https://github.com/uberfap/uncopy/pull/122) use existing
16×16 fingerprints, not more media decodes. They reproduce 504 suppressed
lookups and no hits despite zero fully suppressed samples. Short-first
replay recovers the start, rotated interior, reflected tail, and repeated
occurrences, and rejects an independent same-key negative. Two-query batch
evidence agrees with separate unsuppressed pair searches. The multi-target
control borrows fingerprints, charges a conservative posting-visit bound
at both cadences, and distinguishes completed from skipped batches. That
charge does not bound verifier runtime or total process memory.

This replay is not in the production scanner. A production proposal needs
an orientation-aware trigger (whole-sample suppression is insufficient),
deterministic work and memory limits, an explicit unresolved state when
work is skipped, normalized evidence union, and a broader oracle comparison
including the cost of the original search. The existing cap, thresholds,
cache and decoder behavior are unchanged.


### Explicit CUDA planar, software and QSV lanes (#74)

This opt-in experiment reworks the earlier #75 prototype on beta.4.
`DecodePlan::single` preserves the old API and options; a mixed plan
requires an explicit CUDA planar primary, a strict persistent cache, no
crop search, no checkpoints, no partial recovery and no scale-first.
The combined worker ceiling is 32. Software input threads are independent
of the hardware lanes. `--decode-cpu-budget` remains a single-software
profile option; it is not a mixed-plan CPU-resource controller.

```powershell
uncopy find-excerpts --sampling dense --hwaccel cuda-planar --decode-jobs 1 --software-decode-jobs 2 --software-decode-threads 4 --qsv-decode-jobs 1 --stream-grids --cache-dir CACHE PATH
```

Whole byte-identical content groups remain on one lane. The planner uses
duration as a cost proxy, assigned footage divided by worker count, and
stable lane order for ties. Independent pools execute concurrently; do
not steal between profiles based on completion timing. Reassemble results
in the original deterministic matching order. Each lane uses its exact
fingerprint signature, including transport and input thread count, with
shared version probes and the primary inventory key. Ordinary, continuous
and sequential checkpoint cache keys remain unchanged. Report requested
lane ceilings and per-input profile/thread assignment, including failures.
A requested device is not proof of hardware execution.

Mixed mode screens each byte-identical group using the existing bounded
CUDA planar metadata probe. Both hardware lanes share its conservative
H.264/HEVC 4:2:0 and no-stream-side-data admission scope. Unsupported
metadata restricts a group to software before any decoding; when no
software lane exists, that group is reported as an issue. Actual probe
errors are issues, not implicit fallback. Reserve all software-only
duration before assigning flexible groups by capacity. Actual decoder
admission and strict source checks remain authoritative.

The report records actual group probe counts and software-only source
paths with their reason. Definitive metadata decisions are cached separately
from fingerprints, keyed by strict content hash, primary decoder/tool
signature and admission schema. Unchanged warm scans need no admission
subprocesses; missing or corrupt decisions are reprobed and transient
probe errors are never cached. The planning stage remains part of total
wall time. Actual decoding still validates its own surface. This is not hardware
availability detection or proof of exact parity for an arbitrary codec.
The optional `--decode-lane-weights 2,1,1` selects static relative
per-worker CUDA, software and QSV speeds (three integers, each 1..1000).
For example, this models one CUDA worker as twice as fast as one software
worker. It is not a measured rate: calibrate it on representative media.
The weighted planner reserves restricted groups, then minimizes estimated
completion time across individual workers. Without the option, the
original capacity heuristic is unchanged. Weights are reported separately
and do not alter fingerprint keys or worker limits. Changing weights or
adding files may change assignments and cause new profile-specific decodes.
The benchmark accepts `--mixed-lane-weights 2,1,1` to apply the
same explicit weights to its mixed profiles only; run separate matrices
to compare weights. A weighted configuration may legitimately leave a
lane idle, so the harness reports zero assignments rather than forcing
use of a slower device. Every assignment must still use a configured lane,
and exact software/cold-warm parity and zero warm probes remain mandatory.
Mixed reports also include per-lane fresh attempts, successful fresh
sources, cache hits, completed source duration and summed successful
fresh worker time (including validation, fingerprinting and cache I/O).
The benchmark reports source seconds per worker-second and per-lane
median/range across valid cold trials. These are workload-specific
pipeline observations, not isolated hardware decoder rates or guarantees.
Warm hits, failed decodes and idle lanes do not contribute a rate.
No automatic rate selection, thermal feedback or adaptive fallback yet.
Do not silently substitute profiles or promote the mixed default.

Generated no-GPU subprocess controls cover all three lanes, exact
fingerprint identity separation, positive evidence, stable warm mapping,
one content group containing byte-identical aliases, failed-lane isolation
and selective recomputation. Physical-device validation is separate.

```powershell
python tools/decoder_benchmark.py --uncopy target/release/uncopy.exe --output-dir mixed-lanes --generated --planar-fixtures --profiles software software-stream-threads4 cuda-planar-stream cuda-planar-mixed-stream cuda-planar-mixed-qsv-stream --jobs 3 --repeat 2 --warm --counterbalance --resources
```

The two mixed profiles use one CUDA planar worker, one optional QSV
worker, and the remaining total workers on four-thread software; all use
streaming transport. Require the current-build software reference,
complete assignment coverage and all requested lanes exercised, exact
payload multiset, ordinary evidence, diagnostics and invariant counters.
Warm assignments and payloads must agree with the corresponding cold
pass, with zero decoding. These experiments do not establish that
simultaneous hardware use improves throughput on representative footage.
