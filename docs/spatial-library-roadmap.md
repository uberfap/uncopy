# Alpha.7: spatial library integration

Alpha.6 release commit: `76d0887d1bdd643ba255618be88793da906448a5`.
Keep the existing CLI evidence, caches and reviewer behavior unchanged while
building separately testable spatial storage and library retrieval.

## Scheduled raster cache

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
The spatial cache shares the ordinary strict source identity check. It includes
length, modification time, creation time where available, and Unix device,
inode and change time. An adversary changing and restoring media during
a scan can evade these checks. Use a private trusted directory. Checksums
detect damage but cannot authenticate files.

The example accepts `--cache-dir DIR` and reports hit status for each window
plus bytes read for source hashes. Repeat the exact command to measure cold
and warm elapsed time. The cache option is incompatible with
`--compare-batches`, which must measure real independent decodes. A corrupt
entry or storage failure stops the opt-in example instead of silently
replacing or trusting it; rerun without caching or use a fresh directory.
Files contain downsampled images. At 128×128 the maximum square window
payload is 128 MiB. No automatic eviction, compression, global disk quota,
fast inventory or native timestamp caching is provided.

## Reusing overlapping windows

`ScheduledSpatialCache::get_range(path, grid, start..end)` reads a nonempty
sample range of a fixed `ScheduledWindow`. Set the origin, usable length
(up to 8,192 samples), resolution and batch size once per grid. Each
intersecting batch uses the same v1 key as its exact standalone decode.
A shorter final batch has a distinct count. Only the two boundary batches
can include unused frames. A whole multi-batch entry from `get` is separate.

One access hashes the file once on a complete hit and twice on any miss,
regardless of batch count. The loader validates all reads and decodes and
rechecks the source before writing missing entries. A short decode anywhere
aborts without publishing the prefix. Writes are atomic per batch. A later
storage failure can leave earlier valid records. An overestimated extent
can make an otherwise readable slice fail if its enclosing batch crosses
EOF. Choose the grid extent explicitly. The API never fills absent samples.

The reference is the corresponding slice of `grid.decode(path)`. In the
[seam test](https://github.com/uberfap/uncopy/actions/runs/49132299444),
at a 125 ms origin, splitting 69 scheduled samples into 16-frame batches
changed indices 16, 32, 48 and 64 on 4 fps MPEG-4. At 2 fps each of those
indices and its successor changed. At 30000/1001 fps no differences were
observed. Reusing the original boundaries preserved all tested samples.

## Compact retrieval pages

`SketchPage` stores 1–256 samples at 4 Hz in `spatial-sketches-v1/*.ucsk`.
Its key hashes a separate extraction profile, scheduled origin and ordered
raster dimensions and bytes. Each sample stores at most 1,536 sorted
distinct 15-bit keys from upright and gradient-oriented descriptor bands,
plus four 8×8 luminance sign maps at centered scales 1, 0.8, 0.625 and 0.5.
Zero maps indicate insufficient texture. The binary format uses explicit
little-endian fields, a versioned magic, a bounded length and a checksum.
Full patch vectors and native PTS are absent. Treat these cues as private.

Compute `SketchPage::identify` on validated rasters to look up a page.
`PageKey` also allows direct loading without reading rasters again. A key
alone cannot establish that the current source, decoder and schedule still
select that page. A durable source-to-page inventory remains future work.
Bump the profile and format version when extraction semantics change.

## Streaming candidate retrieval

`library::shortlist` takes one 5–32-sample query and an iterator of fallible
target pages. Use ascending numeric file IDs. For long targets overlap
successive pages by exactly query length minus one, including across shards.
The reader checks the schedule and overlapping sketch data. It cannot
detect an omitted entire file or missing final page without an inventory.
Errors abort the call. Only full-query starts are eligible.

Each shard holds up to eight 256-sample pages. The index suppresses keys
after 64 postings, retaining one overflow marker. Rarer keys receive more
weight. Three query anchors vote separately using descriptor keys and
coarse map rows under four quarter turns. At least two anchors must vote
in a channel. Ranking takes the larger score after scaling by the relative
key budgets. This approximate heuristic can combine incompatible rotations
or scales. It does not replace the alpha.6 hybrid geometry search.

Keep up to 256 offsets per file and 4,096 globally, with smaller caller
limits supported. First-ranked offsets across files precede second-ranked
ones. Report supported and eligible starts, both omission counts, suppressed
buckets and peak stored postings. Counts of postings do not measure memory.
One to three anchor workers share an immutable index. Changing the shard
partition can change frequency weights and retrieval. The index is rebuilt
for each query. A missing proposal is inconclusive.

## Generated measurements

The [Linux artifact for 73faa37](https://github.com/uberfap/uncopy/actions/runs/49132620510/artifacts/16683928046)
covers two seeded FFV1 families with 20 query and 136 target samples per
case. The brightness-shifted query occurs twice, at 6.75 and 23.25 s.
Every direct, cold and warm run recovered both and rejected the unrelated
native control. Ordered hybrid proposals, full strict native reports and
all scheduled raster bytes agreed. Table ranges span the two seeds.

| Long edge / batch / origin | Cold load ms | Warm load ms | Target grid bytes | Target sketch bytes | Extract ms | Reload ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 / 16 / 0 s | 461.65–470.62 | 0.94–0.95 | 558,012 | 212,932–213,432 | 198–199 | 0.24–0.26 |
| 96 / 64 / 0.25 s | 209.53–210.34 | 1.45–1.50 | 1,253,876 | 303,216–304,030 | 443–446 | 0.33–0.34 |
| 128 / 256 / 1.25 s | 114.18–115.90 | 1.99–2.00 | 2,228,572 | 302,294–302,446 | 728–729 | 0.32–0.35 |

Load includes both sources and excludes decoder identification, retrieval
and verification. Warm whole-pipeline times were 0.93–5.17 s. Each row
changes three parameters together. These single-run fixtures cannot
isolate resolution or batch effects, predict natural-media recall or
establish large-library throughput. The operating system may cache files.

## Remaining work

- Measure process memory and retrieval on larger independent libraries.
  Exercise shared backgrounds, off-center crops, near-static footage and
  variable frame rates under binding file and shard budgets.
- Validate a source-to-page inventory, bounded disk management, persistent
  indexes and reuse across queries with different lengths.
- Verify candidates independently with native PTS, preserving ambiguities,
  skipped work, source changes and decode errors in an opt-in report before
  considering CLI or reviewer integration. No ordinary schema changes,
  deletion decisions or whole-file equivalence claims.
