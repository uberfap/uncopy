# Ordinary forward RGB temporal evidence

An informative frame and low RGB distance are not sufficient to establish
that two time sequences depict the same footage. At the replay-only
checkpoint `ebd71d3`, an independent 448-frame clip before an 8,200-frame
target with the same coarse band keys and unrelated ±15 pixel texture
produced 1,914 retained ambiguous records despite zero suppressed lookups.
This is a forward ordinary retrieval/verification failure, independent of
the earlier opt-in replay false-positive control.

Forward RGB matching now requires majority shared signed full-thumbnail
temporal change on actual aligned adjacent sample indices. For channel
changes a and b, activity is A=sum(|a|+|b|) and residual is R=sum(|a-b|);
require A>0 and 2R<=A. Exact orientation and actual aligned PTS are retained.
The integer SIMD AVX2/SSE2 implementations agree with the scalar reference
on extremes and 1,024 random four-frame transitions. Other independent
geometry, rate, overlay and normalized-luminance search profiles continue
to use their own acceptance rules.

Adjacent transitions may lose agreement on genuine slow motion when
sampling phase shifts transitions between neighboring decoded frames.
A separate fallback requires the same majority inequality at **both**
half-second and one-second lags on actual mean aligned PTS, with at least
three and half of the aligned-run positions supported at each lag. Nearest
later samples must be within 25% of the requested lag. After raw checks
pass, each lag must satisfy majority agreement again after removing each
stream's per-channel spatial mean temporal change. The latter is computed
as integer centered changes (multiply by 256 pixels and subtract the
per-channel sum), so uniform illumination cannot create this support.
This fallback applies only to ordinary forward matching, not the existing
adjacent-only saturation replay.

The additive ordinary JSON fields `withheld_fine_motion_runs` and
`multiscale_motion_rescues` report candidate runs before consolidation;
each matching pass reports `rejected_fine_motion_runs` and
`multiscale_motion_rescues`. They are not counts of distinct clips or
false positives. Withheld runs leave visual evidence inconclusive; unified
pair scope says incomplete, and unobserved spans remain unconfirmed.
Older reports lack these fields. Retrieval votes, posting caps, RGB
threshold, caches, geometry and matched record fields are unchanged for
retained evidence.

## Independent generated controls

```sh
python tools/ordinary_motion_guard_controls.py --uncopy target/release/uncopy --reference /path/to/ebd71d3-uncopy
python tools/ordinary_motion_guard_controls.py --uncopy target/release/uncopy --reference /path/to/ebd71d3-uncopy --brightness-negative
python tools/ordinary_motion_guard_controls.py --uncopy target/release/uncopy --reference /path/to/ebd71d3-uncopy --codec-sweep
```

Measured on Linux: 1,914 retained records on the independent unsuppressed
negative become zero, with 21,054 candidate runs withheld and no multiscale
rescues. Jobs 1/2 give the same reports and warm cache has no new decodes.
The genuine low-amplitude 56s excerpt stays detected: 1,994 old records,
one planted, become one planted record. A genuine slowly changing 8s
source cut changes from 745 old records to one correct alignment, while
static captures still have no sufficient temporal evidence. Independent
textures with synchronized periodic uniform brightness drift change from
158 false records to zero, with 1,743 withheld and zero multiscale rescues.

The 44-case independent codec sweep covers fast/slow scenes, H.264 CRF
18/28/38, resize, 25/15fps resample, mirror, rotate, 1/3-native-frame
phase shifts and combined rotate-resize-resample under standard/dense
cadence. All 44 prior positive records remain exactly equal after the
multi-timescale rescue. The adjacent-only prototype missed one genuine
slow standard-cadence phase-shift case; the fixed lags restore its exact
baseline record. This motivates the multi-timescale gate, not a threshold
change to the framewise matcher.

Counterbalanced warm independent-negative scans (three per prototype)
measured scalar adjacent-check median 9.35s wall/CPU and 7.85s verifier
worker sum versus SIMD 2.58s wall, 2.52s CPU and 1.49s verifier sum,
with identical evidence and withheld counts. These compare two adjacent
prototypes on one fixture, not population performance or a generic
speedup claim. The final longer-lag fallback adds bounded per-run work.

The gate can withhold real footage when temporal changes differ enough
across both scales, and can still accept false correspondences under
other visual conditions. Static scenes, sampling holes, specialized
crop/rate/overlay variants, and strong photometric transforms remain
independent evidence problems. None of these diagnostics certifies absence,
unique-content retention, file equality, or safe removal.
