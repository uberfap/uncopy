# Alpha.8: persistent spatial source inventory

Ordinary evidence baseline: immutable alpha.7 release commit
`f56868dcd6ee779b116243a3f240ce3fddfb6ad3`.

## First experimental checkpoint

The source inventory maps a full content digest, decoder/schedule identity,
sketch profile and query length to a complete ordered list of compact
page keys. The explicit source window is still limited to 8,192 samples.
Records use a separate magic and namespace, an exact bounded length,
checksum and immutable no-clobber publication. Paths are not persisted.
Identical content at another location can reuse a record, provided the
caller supplies the same decoder, schedule and query length.

On a hit, strictly hash the current file, validate each compact page in
sequence and check source metadata again before returning the list.
Scheduled raster files need not be present. A missing record can be built
from the existing scheduled cache; missing referenced pages, corrupted
records and conflicting concurrent records fail closed. No record is
published until all pages are available and the source identity is checked.
Records and sketches are private cache data; checksums are not authentication.

The inventory deliberately keeps full hashing. Its initial strict identity
is reused by the scheduled cache on a miss, so preparation hashes the
source once when all scheduled entries exist and twice when decoding new
entries. A warm inventory hit hashes once during preparation, plus the
example's independent final source revalidation. There is no metadata-only mode,
global file enumeration, eviction, automatic corruption repair, disk budget
or persistent postings index. Query-dependent page boundaries still require
separate inventories for different query lengths. The full raster window is
retained on a miss; hit validation loads one compact page at a time.

The library example reports inventory hits, scheduled decodes, sketch hits
and preparation hash bytes. Generated regression checks require unchanged
ordered candidates and native reports when scheduled raster entries are
absent on warm restart. No performance or recall claim is made before
measured CI results are available.

## Next checkpoints

- Measure preparation and actual RSS with larger independently seeded
  libraries. Separate hashing, page validation, index build and retrieval.
- Investigate query-independent page layouts and reusable posting shards.
- Add safely owned cache accounting and explicit reclamation policy.
- Broaden transformed and negative controls before changing retrieval
  admission or strict verification rules.

## Query-independent retrieval pages and posting shards (experimental)

`SpatialInventory::prepare_fixed` uses the existing 32-sample inventory
layout (or one short page). Adjacent 256-sample pages overlap by 31, so
all supported 5–32-sample queries can reuse the same pages. With
`library::shortlist_fixed`, each nonfinal page owns 225 eligible starts;
the last page owns all remaining starts. No start is voted into the
shortlist twice. The original query-specific API remains available.

An optional `PostingCache` persists independently checksummed shards in
page order, bound to the exact sketch keys, page lengths and posting profile.
It preserves saturated buckets, posting order and integer rarity weights.
A cache hit avoids building postings, but still loads sketch pages, votes,
ranks candidates and independently verifies native windows. The same shard
layout can be reused across query lengths and worker counts. Shard grouping
and overlapping samples affect frequencies, so fixed-layout rankings are not
claimed identical to the older query-dependent layout. Cold/warm equality
within the fixed layout is mandatory. Cache corruption fails closed.
The cache is private, trusted, unbounded and has no automatic eviction.

### Scaling benchmark

`spatial_posting_bench FILES` generates independent 32×32 grayscale rasters
for 24 samples per file with two exact inserted query sequences. Run at
32, 128, 512 and 1,024 files. Compare complete uncached and cached shortlist
reports at query lengths 5, 12 and 20, including omission counters and
known retained offsets. The first cached pass builds shards and later
lengths must reuse every shard. CSV records actual elapsed index and vote
times, total search time, cache file bytes and preparation time. The CI
wrapper additionally measures peak RSS and wall time in a separate process
for each library size. These inexpensive retrieval-only fixtures are not
encoded or natural footage; known offsets are not independent native
verification results. No speedup is assumed before measurement.

### Read-only cache accounting

`storage::inspect` counts logical bytes and record counts in the four
versioned spatial namespaces. It checks canonical hex filenames, regular
file types and matching magic/key headers. Unknown names, directories,
links and malformed headers are counted separately; linked or redirected
namespace directories are refused. This is header-level accounting, not
full payload validation, allocated disk blocks, authentication, a quota or
proof that a file may safely be deleted. Cache roots must still be private
and trusted; concurrent mutation can invalidate a snapshot. No deletion,
renaming, eviction or repair is performed. The scale benchmark uses these
counts instead of assuming that every file in a cache directory is owned.

## Measured checkpoints (Linux CI, 2026-12-13)

All six exact-head workflows on `436a696` succeeded, including ordinary
visual evidence parity against immutable alpha.7. The
[generated inventory artifact](https://github.com/uberfap/uncopy/actions/runs/49138791357/artifacts/16686691790)
contains two lossless 3-file fixtures (176 scheduled samples total each).
Cold and warm runs retain identical native evidence. Warm starts deliberately
remove the fixture-owned scheduled raster cache before restarting.

| Seed | Cold preparation | Warm preparation | Cold total | Warm total |
| --- | ---: | ---: | ---: | ---: |
| 42 | 618.473 ms | 1.033 ms | 1.575560 s | 0.962039 s |
| 173 | 617.036 ms | 1.033 ms | 1.532930 s | 0.947598 s |

Each cold preparation hashed twice the source bytes and decoded 176 frames;
each warm preparation hashed once and decoded zero scheduled frames. Final
source validation and native verification remain in the total. These are
small generated fixtures, not a natural-library throughput claim.

The subsequent [fixed-layout spatial workflow on 8f04b12](https://github.com/uberfap/uncopy/actions/runs/49139312129)
passed, including boundary ownership, cached/uncached shortlist equality,
corrupt posting rejection, worker-count parity and warm target/index reuse
after changing the query from 20 to 12 samples. Its
[artifact](https://github.com/uberfap/uncopy/actions/runs/49139312129/artifacts/16686956345)
records these timings for the 20-sample queries:

| Seed | Cold index | Warm index | Cold total | Warm total |
| --- | ---: | ---: | ---: | ---: |
| 42 | 3.253 ms | 1.889 ms | 1.270345 s | 0.746914 s |
| 173 | 3.221 ms | 1.863 ms | 1.203618 s | 0.718536 s |

Cold index includes construction and publication; warm index includes
loading and validation. This is not a comparison with an uncached build.
Warm posting storage adds about 283 kB in these fixtures. Different runner
measurements cannot isolate the cause of the absolute wall-time difference
between the two checkpoints. Larger retrieval-only benchmark results and
latest-head validation are still required. Storage accounting now reads
headers outside measured search intervals and may affect later OS file-cache
warmth. Retrieval loads at most one shard plus one lookahead page; index
reuse does not eliminate compact page reads.

## Capacity admission and measured scaling

The [1,024-file benchmark checkpoint](https://github.com/uberfap/uncopy/actions/runs/49139821010/artifacts/16686757550) passed on `c8cb29d`, along with all six CI workflows. The following 20-sample query runs compare uncached builds to warm posting loads:

| Files | Uncached search | Warm search | Sketch bytes | Posting bytes | Peak process KiB |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 32 | 6.455 ms | 5.902 ms | 407878 | 566874 | 5456 |
| 128 | 27.489 ms | 24.467 ms | 1632038 | 2268284 | 5548 |
| 512 | 126.899 ms | 116.940 ms | 6529132 | 9073960 | 5460 |
| 1024 | 310.402 ms | 288.501 ms | 13062304 | 18152006 | 5856 |

All cached and uncached reports matched, retaining both planted offsets at each size and query length. The 1024-file first cached pass (5-sample query) took 681.447 ms versus 315.278 ms uncached. The speed/space tradeoff does not justify unconditional persistence. These are small synthetic sketch pages, not full media-library memory or throughput measurements.

`PostingCache::bounded(root, max_bytes)` admits new shards only when their exact serialized length plus all direct regular file lengths in the posting namespace fits the caller's cap. On a capacity miss it builds the same index in memory, reports a skipped publication and continues matching. Hits remain readable above the cap. No eviction, source writes or cache repair occur. All new writers coordinate with a persistent zero-length advisory lock file, rechecking after acquiring it. This is a cooperative logical-byte limit for posting files only, not a filesystem-wide quota: older/uncooperative writers, external mutations and distinct cap configurations are excluded. Capacity scans are linear in namespace entries per missing shard, a deliberate conservative tradeoff. Unrecognized regular files count toward the cap; nonregular entries cause an error rather than traversal.

### Incremental retrieval layout

The optional `shortlist_incremental` groups fixed pages by stable file-ID bucket (`id / shard_pages`) before applying the ordinary shard-size limit. Insertion, removal or replacement can change only the partition inside the affected bucket; unchanged shards preserve their content-addressed index keys. The caller must supply persistent IDs in ascending order, retain them across renames and never compact IDs after removal. This is not a persistent path-to-ID database; the existing sequential example does not opt in. Shard-local rarity weights depend on grouping, so equality is checked against uncached retrieval in the same layout, not across layouts. Native acceptance remains independent. No automatic pruning of obsolete shards.

### Combined-transform miss diagnostics

The alpha.8 baseline still has exactly the five tolerated combined-transform
misses at MPEG-4 quality 6: (seed, size) = (42,64), (42,128), (91,128),
(173,96), (173,128). No unrelated raster was accepted. The experimental
`spatial_matrix --encoded-diagnostics` reports both extraction profiles
at three target codec quality levels (3/6/12, query fixed at 3). It records
features, mutual correspondences, count within the existing 2.5-pixel
geometric residual of known truth, fitted model inliers and independent
pixel checks, including a diagnostic check at the *known* transformation.
The oracle is available only in the generated fixture and never feeds
matching. Unrelated controls are included. Results are observational; the
original cascade acceptance gates are unchanged.

### Encoded transformed library controls

`tools/spatial_transformed_library.py` generates 5-second queries and
8-second targets with known planted starts, two independently seeded
libraries, lossless identity, rotated/downscaled MPEG-4, centered crop plus
rotation, and heavily compressed combinations. Two hard negatives share
three anchor frames or a common static border. Each target is searched
separately so candidates from a large decoy library cannot obscure the
stage at which it fails. CSV distinguishes expected-start retrieval,
verification of the planted native offset, total accepted windows, and
elapsed time. It gates exact lossless identity, rejects accepted controls
and wrong positive offsets, and observes difficult positive recall without
relaxing any strict verification gate. Generated grayscale textures are
not representative natural footage.

### Optional compact-only preparation

`SpatialInventory::prepare_fixed_sketch_only` decodes the same full
scheduled grid on a cold inventory miss but does not read or publish
scheduled raster entries. It retains sketches and inventory records, sharing
the exact inventory identity with ordinary preparation. It checks full
source identity before and after decoding. Warm inventories behave the
same in both modes. Existing cache files are untouched; this is a write
policy, not eviction or a total disk quota. A missing inventory cannot
reuse an already cached raster batch in this mode. Cold preparation still
buffers the requested raster window in memory. The experimental search
example exposes `UNCOPY_SPATIAL_SKETCH_ONLY=1` and
`UNCOPY_SPATIAL_POSTING_MAX_BYTES` for controlled measurements. Generated
fixture CI compares exact native evidence across ordinary, zero-capacity,
and compact-only preparation and reports storage and timing separately.

## Alpha.8 release acceptance

The six workflows at `2795237b6d1ae4baf453979366f2dccc6eb1ab28`
passed. The [spatial artifact](https://github.com/uberfap/uncopy/actions/runs/49145560828/artifacts/16689483157)
records the final measurements below.

| Seed | Regular cold bytes | Compact cold bytes | Regular cold wall | Compact cold wall |
| --- | ---: | ---: | ---: | ---: |
| 42 | 1280682 | 559054 | 1.127916 s | 1.126590 s |
| 173 | 1281266 | 559638 | 1.112678 s | 1.107314 s |

Both warm modes decode zero scheduled frames and have identical native
evidence; compact-only never writes scheduled raster records. Regular warm
runs deliberately remove their generated raster cache before restart. A
zero-byte posting cap also preserves native evidence. No global cache quota
or eviction is claimed.

| Encoded library case | Expected start retained | Native verified |
| --- | ---: | ---: |
| Identity | 2/2 | 2/2 |
| Rotate and resize | 2/2 | 2/2 |
| Crop and rotate | 2/2 | 0/2 |
| Heavy combined | 0/2 | 0/2 |

All four hard negative files produced candidates; none was accepted. All
accepted positive offsets were exactly 2 seconds. The five known quality-6
combined raster misses have 4/4/4/4/4 maximum truth-consistent matches
across the two profiles, below the six-inlier minimum; oracle pixel
correlation ranges from 0.97638 to 0.98707 and all five oracle checks pass.
The oracle is fixture-only. The next research milestone should improve
proposal generation and shortlist recall separately, not relax strict
pixel/motion verification. The existing production pipeline remains unchanged.
