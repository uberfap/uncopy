# Alpha.7: spatial library integration

Alpha.6 release commit: `76d0887d1bdd643ba255618be88793da906448a5`.
Keep the existing CLI evidence, caches and reviewer behavior unchanged while
building separately testable spatial storage and library retrieval.

## First checkpoint: scheduled raster cache

The independent store caches complete 4 Hz windows, not native presentation
timestamps or accepted matches. The key covers the source BLAKE3 content hash,
FFmpeg version output, versioned decode profile, exact requested start, count,
long-edge resolution and batch size. Cache identity is deliberately conservative:
different windows or batch sizes never alias, even if they decode identically.
The v1 decoder signature uses FFmpeg's version text, not a hash of the binary
or its dynamically linked libraries. Use a fresh cache when changing builds
that report the same version information.

Records are bounded by the 8,192-frame limit and requested resolution, with
exact frame counts, dimensions, key and payload checksum. Files are created
through a same-directory temporary file, synced and published without replacing
existing paths. A concurrent winner must contain identical rasters. Full source
hashing is required on every access; a cold decode rehashes before publishing.
Length/mtime guards detect ordinary concurrent modification, but do not protect
against an adversary changing and restoring media during the scan. Use a private
trusted cache directory: checksums are not authentication.

The example accepts `--cache-dir DIR` and reports hit status for each window
plus bytes read for source hashes. Repeat the exact command to measure cold
and warm elapsed time. The cache option is incompatible with
`--compare-batches`, which must measure real independent decodes. A corrupt
entry or storage failure stops the opt-in example instead of silently
replacing or trusting it; rerun without caching or use a fresh directory.
Files contain downsampled images, so treat them as private media. No
automatic eviction, compressed storage, descriptor persistence, partial
window reuse, fast metadata inventory, or native timestamp caching yet.
At 128x128 the maximum square window payload is about 128 MiB; disk growth
is not globally bounded. No performance claim until measured.

## Subsequent checkpoints

1. Measure generated cold/warm raster and proposal parity, storage size and
   source hashing cost. Add reusable fixed-grid cache chunks only if
   batch-seam parity and EOF handling are explicit.
2. Persist versioned compact retrieval features with independently checked
   raster/descriptor contracts; measure index size and retrieval recall.
3. Build bounded sharded multi-file candidate retrieval with file-diverse
   admission, per-file and global limits, and deterministic worker parity.
   Preserve multiple occurrences and distinguish omitted work from no match.
4. Verify shortlisted offsets independently with native timestamp decoding.
   Test multiple independent transformed positives, unrelated and shared
   background controls, repeated patterns, short clips and wrong offsets.
5. Define an independent report with coordinate conventions, ambiguity,
   coverage and failure diagnostics. Integrate an opt-in CLI only once
   generated library controls and ordinary evidence parity are green.

No automatic deletion, whole-file equivalence or calibrated confidence
claims. Never treat a limited candidate search as proof of absence.
