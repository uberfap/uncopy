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
