# Secondary spectral anchors (experimental)

`uncopy find-audio --secondary-anchors --json-report audio.json <paths...>`
also queries the existing landmark index with the second-strongest spectral
peak in place of the strongest. Equalization can swap their ranks: the usual
retrieval may miss the corresponding offset even when interval verification
would accept it. No audio is decoded twice, no additional landmarks are
indexed, and cached fingerprints are reusable by both profiles.

Primary hypotheses are generated first without sharing a budget with the
experimental pass. A secondary query skips previously verified target/offset
pairs and contributes at most one vote per query frame. Eight votes are
required. It uses the same interval verifier and the same user-selected
report filters as ordinary retrieval. The work bound per scan is 65,536 extra
query frames, 262,144 posting visits, 8,192 admitted offsets per query,
at most two additional verifications per pair and 64 in total, and 524,288
total overlap frames submitted to verification. Keys with more than 128
postings are skipped in this pass even if the primary frequent-key option is
enabled. Budgets are deterministic but can be spent before later inputs are
reached; reversal of filename order is not guaranteed equivalent in general.

The JSON adds a top-level `secondary_anchors` object only for the opt-in
profile. In addition to work and budget counters, check
`common_keys_skipped`; common-key suppression can occur without exhausting
a global budget. Primary and extra hypotheses both contribute to the existing
overall verified-hypotheses counter. Multiple nearby offsets can pass, and
different sources with similar spectral sequences may be confused. Evidence
is approximate on the first decoded mono audio timeline, not a byte, native
sample, video, track or deletion verdict.

## Reproducible control

Run `python tools/secondary_anchor_controls.py --uncopy target/release/uncopy`
(use `uncopy.exe` on Windows). This generates a two-band hopping test signal,
cuts 5.25 s at 4.373 s, boosts treble, and tests PCM and AAC cuts in both
filename orders. Negative controls share only one band or use independent
bands. On the local Linux FFmpeg 7.1.6 run, baseline detected neither
positive variant; opt-in detected both in both orders, with starts at 4.352 s
and 4.416 s. None of the four negative scans returned a match. The four
positive scans visited 694–750 postings each and verified two extra offsets;
the per-pair cap skipped 2–3 other proposals. Warm scans reused both inputs
without a decode. This is one generated source, not a natural-media accuracy
estimate or a reason to change defaults.
