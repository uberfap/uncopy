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

## Whole encoded-stream identity research (#68)

```sh
python tools/decoder_stream_identity.py --output stream-identity.json --repeat 2
```

This generated-only experiment compares ordered packet hashes with a
narrow AVC/MOV signature retaining exact packet PTS, DTS, duration,
flags, codec extradata and exposed video/container metadata. It refuses
unsupported packet/stream side data and different demuxers. Audio changes
are intentionally tested separately from visual equality. Metadata-only
rotation is a counterexample to assuming that identical packets imply
identical displayed grids. Timeline shifts may preserve normalized grids
but still change the strict signature. Each control is fully decoded,
including cases where both signatures match; no production reuse occurs.

The cost model for a two-file positive compares two complete grid decodes
with two probes plus one decode. It does not account for source hashing,
cache publication, matching, or filesystem effects and is not an end-to-end
speedup measurement. Only bounded generated files are accepted. Probe
output is size-checked after collection; it is not a hardened untrusted-media
parser. Hidden demux/decoder state, edit lists, color/display semantics and
unsupported codecs remain blockers to promoting this shortcut. Existing
whole-file identity and independent audio/track handling are unchanged.

### Header-first candidate screening

A cheap video metadata/extradata signature can shortlist potential strict
equivalents before reading every packet. It excludes the observed packet
count (only available after enumeration), not timestamps, display or codec
configuration. A collision is not proof; a complete packet signature is
still required. The generated lab reports the number of shortlisted files
and a whole-fixture cost model including header probes, packet probes for
collisions and all decodes except the validated audio-positive. This is
conservative research, not a production planner. A header can change or
differ across probe modes; a missed shortcut must fall back to a normal decode.

### Preliminary local observations (FFmpeg 7.1.5)

A separate manual local experiment on generated testsrc2 H.264 footage
(FFmpeg/ffprobe 7.1.5, software, 1 input thread, 8 Hz RGB grids) reproduced
the counterexample. Six-second 320×180 source, same video with added AAC,
MKV remux, display rotation metadata and one-second timestamp shift all
had identical ordered packet payload hashes. Only the added-audio MP4
had identical exposed metadata plus exact packet timing. Normalized grids
matched for added audio, MKV and timestamp shift, but not rotation.
Two probes outweighed the saved decode on this tiny fixture.

Additional 12-second 30 fps testsrc2 MP4 pairs used libx264 veryfast,
three encoder threads and GOP 90, one source and the same video with
added AAC. Three sequential paired repetitions. All pairs had identical
exposed video/container metadata (excluding physical accounting fields),
ordered packet timing/hashes and 96 decoded RGB grids/timestamps.
This was a manual preliminary check, not execution of the committed
generated lab or an Uncopy scan.

| Resolution | Source bytes | Source / audio probe median (s) | Source / audio grid decode median (s) | Hypothetical pair ratio |
| --- | ---: | ---: | ---: | ---: |
| 1280×720 | 4,037,361 | 0.1482 / 0.1229 | 0.9592 / 1.0931 | 1.655× |
| 1920×1080 | 8,061,934 | 0.1571 / 0.1640 | 2.2818 / 2.2509 | 1.732× |

Ratio: sum of both decode times divided by the sum of both probe times
plus one source decode across trials. No hardware acceleration, source
hashing, caching, matching or report generation included. OS cache,
host contention and thermal state were uncontrolled. The estimate
applies only to these positive pairs; inspecting unrelated streams
can negate it. No actual product-level speedup or reuse is claimed.
