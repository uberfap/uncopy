# Short-clip native sampling-phase probe (experimental)

Run this separately from an ordinary scan when a 2–8 second clip is suspected
to occur in a longer source, but the normal 4/8 Hz timestamps may never
sample the same native frames. No starting offset is required.

```sh
uncopy probe-phase clip.mkv source.mp4
uncopy probe-phase clip.mkv source.mp4 --target-start 60
```

The first input is the short query. One decode reads up to 256 consecutive
native frames; reaching that cap is inconclusive (at most 255 can be
accepted). The second decode reads at most 64 seconds starting at the
requested target seek and selects at most 256 frames, the first available
native frame from each occupied 250 ms bucket. Output includes exact-clock
derived target-minus-query offsets; normalized filter PTS are **not** raw
container timestamps. Both full-file hashes are revalidated, so work is
bounded in decoded frames and matching comparisons, not source hash bytes.

In full-frame identity geometry at 64-pixel long edge, at most 64 sample
pixels per comparison in the first half-second of the query propose offset
hypotheses; these pixels alone are not returned as evidence. Equivalent
offsets within 2.1 ms are grouped, with a hard cap of 32 distinct proposals.
Exceeding the cap is inconclusive, not permission to pick the first match.
Every remaining observed target timestamp maps strictly by time to a unique
held-out query frame (2.1 ms tolerance). The unchanged strict pixel and
motion checker must accept all aligned frames as a sequence, with support
near both ends of this held-out region. The half-second proposal region is
not verified; edits between observed frames can also escape sampled
checks. Each hit lists the observed integer PTS pairs and both time bases. Only sampled visual agreement is reported. Multiple verified
offsets report ambiguity; no hit is not proof of no matching footage.

This is not a library-wide search, a subframe repair to cached fingerprints,
or a replacement for the ordinary matcher. Color, sound, exact frame
equality, continuous coverage, crop/rotation/rate-change support and
deletion safety are not established. The probe adds two decode processes per
pair. Long queries, high frame rates, VFR timing differences, repetitive
anchors, textureless scenes and content outside the target window can remain
unresolved. No default, cache format, threshold, or ordinary report changes.

## Reproduce

```sh
cargo build --locked --release -p uncopy
python tools/sampling_phase_controls.py target/release/uncopy
```

The generated control tests the issue reported in [the earlier smoke
check](saturation-replay.md#generated-sampling-phase-control-linux-062).
It does not diagnose the private Windows clip or assert natural-video recall.
