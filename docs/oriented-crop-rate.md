# Short compound crop, orientation and playback-rate matches

The opt-in dense crop/rate path may recover a nearly full-length pair with
all three edits at once:

```sh
uncopy find-excerpts --sampling dense --crop-search --rate-search --json-report matches.json clips/
```

This fallback runs **after** ordinary, crop, rate and identity mixed-cadence
matching. It considers previously unmatched pairs only. No new model is added
to a pair for which any earlier stage already returned evidence.

- Both clips must be 4–32 seconds, with a duration ratio of 1.3–1.8. The
  fallback assumes approximately coincident starts and ends when making a
  proposal. It is not a general transformed-excerpt search inside long files.
- At most 32 eligible sources and 32 full-frame targets are considered, with
  a scan-wide cap of 64 ordered new pairs. For each, consider the 16 existing
  midpoint crop rectangles and seven nonidentity orthogonal transforms. Pick
  one approximately coincident timestamp pair in each sixth of the timeline.
  Require four close anchor comparisons and keep at most two models per pair.
  Truncated models and eligible pairs beyond the pair cap increment
  `suppressed_rate_groups`. Source/target inventory caps are not represented
  by that counter; zero does **not** imply exhaustive search.
- Read existing sampled grids, not source media, to construct proposals. No
  additional FFmpeg decoder is started. Six anchors do not establish a match:
  the original mixed-rate voter and monotone alignment verifier must recover
  a full run with a fitted time map. The original clean geometry, coverage,
  RGB, motion and timestamp-residual gates are unchanged.
- Unselected geometry, occlusion, arbitrary rate, low motion or shifted
  starts can still cause misses. The crop excludes pixels, and neither a
  close thumbnail nor a visually confirmed interval says what audio or
  other streams would be lost if a file were removed.

## Reproduce the generated controls

```sh
python tools/compound_orientation_rate_controls.py --uncopy target/release/uncopy --output compound-run
```

Optionally add `--baseline /path/to/0.6.5/uncopy` for direct comparison of
misses, existing identity evidence, decoder work and per-pair mixed-stage
timings. Use a fresh output directory. FFmpeg and ffprobe are required.

The 24/36-fps lossless pairs test the crop on either input with a horizontal
reflection, vertical reflection, or clockwise quarter-turn. They use the same
source frame sequence with independently assigned native clocks, and no
unedited source intermediary in the scan. Replacement and unrelated files
are separate negative controls. These are generated fixtures, not a
real-library accuracy estimate.
