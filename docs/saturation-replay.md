# Bounded recovery of saturated visual excerpts

```sh
uncopy find-excerpts --sampling dense --saturation-replay --summary --json-report saturation.json ./Videos
```

This opt-in CLI experiment starts with the normal scan. When a complete,
full-frame clip of at most eight seconds and 8–64 fingerprints loses
at least one band for a sample orientation, replay considers up to 16
earlier, complete full-frame targets longer than eight seconds or containing
more than 64 fingerprints, subject to the scan-wide work budget. Targets
through 16,384 fingerprints retain their priority; larger targets can use
unused places in the 16-target window. The original worst-case ceiling
for even the minimum eight-sample query remains in force (93,750 target
fingerprints at both cadences or 187,500 at standard cadence).
Even partial loss can hide every useful posting: a surviving band may not
occur in the true target. Clips losing all four bands in an orientation
get priority over partially suppressed clips within each target-size group.
All previously eligible ordinary-sized pairs keep their original global
processing order and budget priority; larger targets consume only leftover
budget. Each group considers its most recent earlier targets first. After
all short-query phases (including the larger targets), a longer-query phase may
replay a suppressed longer query against earlier long targets using only
remaining query slots, pair windows and scan budget. A longer query is
one over eight seconds or over 64 decoded fingerprints. It must still
have 8–16,384 fingerprints. Longer queries beyond this explicit size
ceiling remain unresolved. The severe-before-partial order applies within
the longer-query phase. Only after every preceding phase has finished, a
final histogram-budget pass may reconsider longer pairs skipped solely for
insufficient posting budget. It does not extend the earlier-target window or
query ceiling. After histogram admission, still unaffordable longer pairs may use an
exact-anchor pass with residual budget, followed by previously budget-skipped
short pairs in any remaining room. This narrower retrieval method indexes
informative decoded 16×16 RGB frames by digest, checks byte equality of
every posting, and votes using all eight ordinary orientations. Digest
equality alone cannot produce a vote. After every such exact attempt, a
last fine-texture ordinal anchor pass may reconsider those pairs if budget
remains: it requires a fine-band hit, an ordinary unsuppressed coarse-band
hit, and the original frame-level RGB distance gate at every vote. This
can recover mild re-encodes with no byte-identical frames. Older,
unaffordable, incomplete, border-normalized and unsupported inputs can
remain unresolved.

Replay indexes one target in nonoverlapping shards of at most 16,384
fingerprints, keeping all postings in a shard. Votes are unioned per
query-sample position and timestamp bin across shards, including repeated
PTS. Disjoint longer-query blocks contain at most 64 original sample
positions; each block forms its own per-bin 64-bit support mask and adds
its popcount only after all target shards have been visited. The aggregate
and each local vote map retain the existing 32,768-bin ceiling. The ordinary
RGB and timestamp verifier uses the complete original query and target views,
preserving matches across both kinds of boundary. Replay additions must also
pass a conservative signed fine-motion gate: over actual aligned adjacent
thumbnail transitions with signed channel changes a and b, require positive
total activity A = sum(|a|+|b|) and 2 sum(|a-b|) <= A. Thus at least half the
total change magnitude is shared in the same direction. This gate is
adjacent-only for replay. The ordinary forward RGB matcher now has the
same adjacent check plus a conservative independent multiscale rescue;
other specialized geometry/rate/photometric/overlay profiles retain their
own verifier. See [ordinary temporal evidence](ordinary-temporal-evidence.md). Genuine
heavily altered or weakly correlated motion can be withheld, as well as
unrelated near-threshold texture. A withheld run is inconclusive, never proof
of absence or retention safety. It uses only cadences
already decoded, and never launches another media decoder or changes the
global cap, cache key, thresholds, or ordinary suppression counters. Sub-second, crop, reverse,
and rate-change recovery are outside this experiment. Pairs with existing
baseline matches are revisited unless more than 256 baseline records
would need comparison. Coalesced new alignments that duplicate ordinary
baseline evidence are dropped without replacing that evidence. Distinct
occurrences can be appended. Baseline records keep their order and measured
evidence; derived ambiguity and review ranks reflect the retained set.

The extra work is limited to 32 total triggered query slots (legacy short
queries first), 12 million charged posting/work positions, and 750,000
query-sample/target-window verification positions per scan, plus per-pair
limits on vote bins, hypotheses and retained matches. The old short-query
charge is unchanged. For a longer query with `q` samples and a target with
`t` samples, `c` sampled cadences, `b = ceil(q / 64)` query blocks, and
`s = ceil(t / 16384)` target shards, the conservative charge is
`c * (8*q*t + q + t + b*(4*t + 32768*s) + 32*q*s)`.
It bounds posting visits plus full-view sample preparation, repeated index
memberships, lookup table initialization/fill and oriented band lookups.
In the final histogram pass each eligible probe first pays `16384 + 5*t + 33*q` work
positions for the fixed histogram, full-cadence descriptors, band memberships
and oriented lookups. Each informative full-cadence query position and
orientation can visit at most the smaller of the informative target count
and the sum of its four target-bucket counts. Their sum over positions and
orientations times `c` replaces only the `8*q*t*c` posting term; the earlier
setup charge still applies. Lower-cadence views contain subsets of the decoded
samples, and target shards partition positions, so this is a conservative
upper bound across both cadences. Unsuccessful probes retain their charge.
The exact-anchor pass reserves `c * (3*t + 25*q)` logical work for
full views, target hashes/index insertions and all possible query
transforms, hashes and lookups. Each exact bucket charges its complete
posting count before traversal; even an abandoned vote map retains that
charge. Raw frame equality implies the same ordinary band keys and zero RGB
error, so every exact-anchor vote is a subset of unsuppressed ordinary votes.
Each distinct query position contributes at most one vote per orientation
and time bin, including repeated PTS. At least six votes still precede the
same complete-view verifier and coalescing (with the replay-only fine-motion
gate); no retrieval shortcut is deletion evidence. The final texture pass
uses eight independent ordinal bands, each of twelve fixed luminance
comparisons between distinct thumbnail pixels. It precharges
`c * (11*t + 89*q)` logical setup positions and the sum of all visited
texture bucket lengths before merging duplicate memberships. Both anchor
methods are bounded by the same target/sample, vote, verification, raw and
retained result limits. Prior exact-anchor hypotheses completely verified
at the same cadence, orientation and offset are not reverified; their
records are preserved. At most 128 hypothesis keys per attempted exact pair
are retained (two cadences, 64 each). The final pass cannot certify near-match
completeness or recover every re-encoded excerpt.
No lower bound on similarity, recall, or elapsed time is implied.
Verification charges use actual timestamp windows, including dense or
irregular clusters. These are work limits, not guaranteed runtime or RSS.
The optional JSON `saturation_replay` object reports attempted, skipped
and truncated work, including queries with partial loss, existing pairs
replayed, redundant alignments dropped and added matches. Separate longer-query
counters include `triggered_long_clips`, `partial_band_long_clips`,
`skipped_long_queries`, `attempted_long_pairs` and `charged_long_setup_work`
(a component of `charged_posting_visits`, not a second budget). The final pass
adds `histogram_probes`, `attempted_histogram_pairs` and
`charged_histogram_probe_work` (already included in `charged_long_setup_work`).
The anchor stages report `attempted_exact_anchor_pairs` (including
`attempted_short_exact_anchor_pairs`), `attempted_texture_anchor_pairs`
(second attempts on those same pairs, not added to distinct attempted-pair
counts) and `truncated_texture_anchor_pairs` separately. The charged setup
fields for exact and texture anchors are components of
`charged_posting_visits`; long anchor setup is also included in
`charged_long_setup_work`, and short anchor setup appears in
`charged_short_anchor_setup_work`. Actual `exact_anchor_posting_visits`
and `texture_anchor_posting_visits` are already included in `posting_visits`.
`reused_anchor_hypotheses` counts identical avoided verifications and
`rejected_fine_motion_runs` counts withheld ordinary-qualified runs.
An attempted anchor pair is no longer counted as completely budget-skipped,
but its broader coarse-band search was not completed; `unresolved` remains
true.
It also reports actual and charged posting visits and conservative peak
posting/view-buffer estimates. These are not total RSS: the fixed 16,384-entry histogram (128 KiB on x86-64), hash tables, vote
maps and existing fingerprints are excluded from the posting/view estimates. The retained result cap is 128 added alignments per scan.
`unresolved` remains true after any ordinary RGB suppression or withheld
forward candidate runs, even if replay recovered a real excerpt. Missing matches never establish absence or retention
safety.

The offline short-first reference tests use the same seeded, repetitive
fingerprints: 504 lookups suppress a 5.25-second excerpt despite zero
fully suppressed samples, and a short-first oracle recovers the interval.
The experimental scanner instead keeps the original query direction, so
sparse or nonuniform timestamps still use the original verifier semantics.

An expanded control plants two occurrences in a 4,200-fingerprint target.
A small luminance change preserves three saturated bands while the fourth
admits only the modified occurrence. Replay should recover the other
occurrence without modifying the original measurement and match the
unsuppressed short-first oracle on all aligned timestamps. A separate
16,448-fingerprint control plants a lossless rotated 2.5-second excerpt
across the 16,384-sample boundary and an independent negative. The old
opt-in replay skips both pairs; the deterministic sharded-replay regression
recovers exactly the oracle interval at 2046.75–2049.25 seconds, with every
aligned timestamp and no negative. In that fingerprint-only regression,
240 ordinary lookups are suppressed in both passes; replay visits 822,400
postings (10,526,720 charged), with peak index/view estimates 1,048,576 and
1,729,140 bytes on x86-64, respectively, and no new decoder process. Run the
expanded generated-media controls with
`python tools/saturation_replay_controls.py --uncopy target/release/uncopy --replay-flag=--saturation-replay --check-default --expanded`.

A separate lossless 8 Hz FFV1 control uses a 2,080-frame source and a
120-frame (15 s) edit: rotated source frames 930–977, 24 independent
unique frames, then original source frames 32–79. An independent same-key
120-frame negative is also scanned. The preceding replay only accepts short
queries, misses both planted intervals in target-first order and reports
1,440 suppressed lookups. The unsuppressed edit-first oracle finds exactly
edit 0–6 s ↔ source 116.25–122.25 s and edit 9–15 s ↔ source 4–10 s.
The longer-query control requires exact equality with that oracle,
unchanged ordinary suppression/decoder payloads, and zero warm decodes.
`--boundary` reduces the query to 65 frames (8.125 s) and the target to
2,049 frames, just above the old query ceiling and both ordinary posting
caps. Run both controls:

```sh
python tools/saturation_long_edit_controls.py --uncopy target/release/uncopy
python tools/saturation_long_edit_controls.py --uncopy target/release/uncopy --boundary
```

Two additional generated controls deliberately exceed the preceding all-pair
budget. The dense 8 Hz control uses a 4,160-frame source and 224-frame edit
(two 10-second excerpts separated by eight unique seconds). The independent
standard 4 Hz control uses a 6,250-frame source and 288-frame edit (two
26-second excerpts separated by 20 unique seconds). Both include a rotated
segment and an independent same-key negative. They verify every aligned
timestamp, reverse-file-order unsuppressed evidence, unchanged ordinary
suppression, and exact cold/warm fingerprint payload parity. Compare the
candidate to a build of checkpoint `f9f3d419`:

```sh
python tools/saturation_histogram_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy
python tools/saturation_histogram_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy --standard
```

On Linux, the preceding checkpoint recovered neither planted interval in
either fixture; histogram replay recovered both, exactly matching the
unsuppressed oracle with no negative. The 8 Hz and 4 Hz work charges were
5,740,608 and 5,166,408 of 12,000,000, respectively. Neither result implies
general recall or runtime improvement; the opted-in scanner does more useful
work. Two experiments reducing target index constructions were rejected
because counterbalanced wall and child CPU timings failed to establish a
consistent benefit across cadences. They are not included here.

Two further controls exceed even the histogram budget. Compare the candidate
to the histogram checkpoint `2419542c`:

```sh
python tools/saturation_exact_anchor_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy
python tools/saturation_exact_anchor_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy --standard
```

The 8 Hz case plants two reordered 22 s intervals in an 8,200-frame target,
one rotated, with a 12 s unique gap. The 4 Hz case uses a 34,000-frame target,
two occurrences of the same rotated 44 s interval (one across the old
16,384-frame shard seam) and another reordered 44 s interval. Both have an
independent same-key negative. The preceding histogram replay finds none of
these five intervals. The exact-anchor pass finds all five, including both
ambiguous repeated occurrences, with identical unsuppressed-oracle evidence,
unchanged ordinary suppression/decoded payloads, and no new warm decode.
The work charges were 4,013,544 and 2,492,048 of 12,000,000 positions on Linux.
The generated controls temporarily use up to about 400 MiB of raw-video disk.
The same driver also has a short query (17,000-frame target, exactly eight
seconds, two reordered cuts), an H.264 CRF 18 edit and independent H.264
negative, and an edit mixing lossless and re-encoded segments:

```sh
python tools/saturation_exact_anchor_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy --short
python tools/saturation_exact_anchor_controls.py --uncopy target/release/uncopy --reference /path/to/exact-only-uncopy --lossy
python tools/saturation_exact_anchor_controls.py --uncopy target/release/uncopy --reference /path/to/exact-only-uncopy --mixed
```

The exact-only build is needed for lossy/mixed comparison; it recovers zero
and one of those two true intervals, respectively. Texture anchors restore the
missing intervals, without replacing the existing exact evidence. The
verification work now charges the extra fine-motion traversal and identical
hypotheses are reused, so earlier unguarded verification counts are not
directly comparable.

A deliberately difficult negative uses independent ±15 pixel texture with
identical coarse cell sums. Previous histogram replay produces 64 false
intervals on these unrelated 8,200/448-frame clips, even though no footage is
shared. This motivated the replay-only fine-motion gate, not a threshold
change to ordinary matching. Reproduce the negative against the preceding
histogram binary with:

```sh
python tools/saturation_exact_anchor_controls.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy --motion-negative
```

The negative fixture asserts that the previously false intervals are withheld
while default evidence and warm fingerprints are unchanged. In the final
guarded Linux build all 64 retained false intervals disappear; 165 proposed
runs are withheld and the report remains truncated/unresolved. The positive
8 Hz exact case has unchanged two verified intervals, three avoided duplicate
hypotheses and 4,997 charged verification positions (previously 7,754 without
reuse or the extra guard charge); the 4 Hz and short controls remain exact.
The H.264 and mixed edits recover both true intervals with no unique-gap
loss or negative, equal ordinary-reference measured evidence, identical
cold/warm fingerprint payloads and no warm decoder.

Additional sensitivity controls reproduce a genuine 56 s low-amplitude excerpt
(64 old records, one true; one true retained by the guard), a genuine eight
second slowly changing excerpt (31 old records, one true; one true retained),
and static identical informative captures (zero old/new evidence, unresolved).
A known off-grid crop/mirror benchmark re-encoded with H.264 CRF18 retains one
direct full-coverage crop record unchanged; no full-frame replay phase runs.
A separate crop geometry can remain undetected by both builds. A unit test
checks the precise majority boundary and an opposite-motion negative.

```sh
python tools/saturation_motion_sensitivity.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy
python tools/saturation_motion_sensitivity.py --uncopy target/release/uncopy --reference /path/to/preceding-uncopy --crop
```

At the earlier replay-only checkpoint ordinary unsuppressed matching was
unchanged and still produced misleading candidates for independent
near-threshold textures. The later ordinary forward motion gate addresses
the observed failure separately, without changing replay's adjacent-only
criterion. Both can still withhold genuine footage with sufficiently
altered motion or produce misleading candidates on other inputs. These controls describe their generated fixtures only;
neither the gate nor exact anchor identity is a deletion-safety certificate.

This remains a bounded opt-in experiment, not evidence that arbitrary
long-vs-long libraries are exhaustively scanned.

## Windows real-video smoke check (0.6.2)

A local Windows run compared a source video with a six-second re-encoded
excerpt cut at 30 seconds. Only the aggregate counters are recorded here.

| Pass | Candidate intervals | Suppressed lookups | Replay pairs tried | Replay matches added |
| --- | ---: | ---: | ---: | ---: |
| Baseline | 5 | 0 | — | — |
| Saturation replay enabled | 5 | 0 | 0 | 0 |

Both passes reported candidates for the only file pair. In both passes the top-ranked candidate mapped the full 0.00–6.00 s
excerpt to 29.88–36.01 s in the source, near the planted 30–36 s cut. There was no saturation, so these
results are a basic Windows smoke check, not evidence that replay recovers
misses on representative media. The next check for [#62](https://github.com/uberfap/uncopy/issues/62)
needs an eligible known pair that loses all four posting bands in at least
one orientation, plus an independent negative control. Keep replay opt-in.

### Larger Windows pilot

All 24 real-media inputs decoded, with no partial or failed decodes. The
opt-in scan reported 1 candidate interval and 50,427 suppressed lookups.
No short clip triggered replay; 0 pairs were attempted, 0 matches were
added, and the report marked the search unresolved. The pilot had no
planted ground truth. These counts establish ordinary suppression on a
real library, not that replay missed or recovered any known match.


### Separate six-second miss without saturation

A second source and its planted 30–36 s cut gave the following results.
The first two rows count candidates for the planted pair, not for the
whole 25-input scan. Suppressed lookups are scan-wide.

| Cut and scan | Inputs | Pair candidates | Best cut overlap | Suppressed lookups |
| --- | ---: | ---: | ---: | ---: |
| H.264/MP4, baseline | 25 | 0 | — | 50,612 |
| H.264/MP4, replay enabled | 25 | 0 | — | 50,612 |
| H.264/MP4, pair only | 2 | 0 | — | 0 |
| FFV1/Matroska, pair only | 2 | 4 | 6.000 s | 0 |

The isolated H.264 miss required no posting suppression. The two cuts
also differed in timestamp handling and pixel-format settings, so this
comparison does not isolate compression. It neither validates nor rules out
saturation replay on an eligible real-media pair.


### Generated sampling-phase control (Linux, 0.6.2)

Using the seeded varying-texture generator in `tools/saturation_replay_controls.py`,
a 40-second source at 32 fps (seed 73) was compared with 192-frame cuts
starting at native frames 960 and 961. Cuts used the same Matroska mux,
yuv420p and passthrough timestamps, with either FFV1 or H.264 CRF 18.
Both frame-960 cuts matched source time 30–36 s exactly. Both frame-961
cuts and the independent seed-91 negative returned no match. There were
zero suppressed lookups in all five isolated scans.

The normal decoder selected the same 24/24 source frames at 4 Hz and
48/48 at 8 Hz for frame 960, but shared none at either cadence for frame
961. The shifted cuts had zero admitted offset candidates at both
cadences, before alignment verification. This demonstrates that a
one-frame shift can cause a six-second miss even losslessly on this
fixture. It does not diagnose the private Windows clip or validate
saturation replay.

### Residual retry after an admitted pair truncates

A fully admitted coarse replay can still truncate at votes, verification, or result limits. In a long, low-amplitude texture background many unrelated offsets can tie ahead of the actual late excerpt. The residual exact/texture anchor fallback now also reconsiders these truncated pairs **after every existing coarse, histogram, budget-skipped exact and texture phase**. It uses only remaining scan-wide work budgets. Each original coarse attempt records at most 64 completed hypotheses per cadence; repeated exact/texture passes skip precisely those already-completed verifier inputs. Prior retained records are never replaced. Newly supported repeat occurrences only update the derived ambiguity flags. Distinct-pair and skipped-budget counts do not count repeated attempts again.

`attempted_truncated_exact_anchor_pairs` and `attempted_truncated_texture_anchor_pairs` are subsets of the total anchor attempt counts; `truncated_residual_anchor_passes` counts repeat anchor passes that themselves truncated. `truncated_pairs` still reports initial incomplete attempts, and unresolved status remains true. A successful retry does not establish exhaustive recovery.

Independent FFmpeg fixtures (2800 frames at 8 Hz, 64-frame genuine cuts at frame 2200; independently generated low-amplitude texture background): old replay found none of the exact 12/13/14 amplitude plants despite prior coarse admission. The residual path finds all three at 275s, RGB error zero and full query coverage. An independent negative remains absent. A true repeated excerpt at offsets 5s and 275s changes from one to two records; the original measured early interval is preserved, both marked ambiguous. A mildly re-encoded H.264 query changes from zero to one correct 275s record, measured RGB error 0.976. Actual per-pair conservative posting charges ≤3.38M against the 12M scan-wide cap, verification ≤62k against 750k; 128–132 completed hypotheses reused. No claim of safe file removal.

Reproduce with `python tools/saturation_truncated_replay_controls.py --uncopy target/release/uncopy --reference /path/to/previous/uncopy` (optional reference). Fixtures are locally generated.
