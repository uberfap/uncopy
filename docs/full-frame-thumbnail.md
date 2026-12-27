# Exact full-frame thumbnail fast path

Every full 64×64 decoded RGB grid is reduced to a 16×16 RGB thumbnail. The
full-frame case has exactly sixteen contributing pixels per destination
pixel, each with the same area weight. It now sums four adjacent RGB pixels
from each of four rows using u16 lanes, then rounds once as
`(sum + 8) / 16`. This is algebraically identical to the existing general
integer-overlap calculation. Crops, border-normalized non-full regions,
source validation, timestamps, cache versions, matching and acceptance
thresholds have not changed. The fast path allocates no heap memory.

## Reproduce

- Exact arithmetic and geometry tests: `cargo test --locked -p uncopy-core spatial::tests`
- Opt-in kernel microbenchmark: `cargo test --release --locked -p uncopy-core benchmark_full_thumbnail -- --ignored --nocapture`
- Generated CLI before/after gate: `python3 tools/thumbnail_parity.py --reference /path/to/old/uncopy --candidate /path/to/new/uncopy` (requires FFmpeg and ffprobe). Build both binaries from matching decoder profiles.

The arithmetic tests cover every possible RGB channel sum (0 through 4080),
generated noise, and off-center non-full crops. On one Linux x86-64 cloud
runner the specialized routine took 25.6–50.5 ms per 8,192 generated grids
versus 108.4–202.5 ms for the variable-region reference (six alternating-order
trials). This is a kernel measurement, **not** a library-scan speedup.

The CLI gate counterbalances two cold/warm runs per binary, hashes the complete
cache files, checks reported visual evidence and invariant counters, and requires
the planted rotated and padded excerpts and no static negative. It also corrupts
a temporary cache checksum, requires a fresh decode, and verifies exact repair.
The generated source is repetitive: off-target alignments are reported rather
than interpreted as proof of natural-media accuracy. Warm runs must decode zero
samples. Total scan time can be dominated by FFmpeg or matching; do not infer
a hardware- or codec-independent gain from this fixture.
