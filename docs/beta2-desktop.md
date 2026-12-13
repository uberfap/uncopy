# Beta.2 desktop preparation

Beta.1 remains the engine release gate. This branch is stacked on the
beta.1 evidence branch and must not be merged into it. No version bump or
release until the beta.1 release is closed.

The first desktop-only slice is a typed read-only pair view adapter with
stable original evidence indices, directional timeline mapping, priority
and competing groups, and explicit unknown or incomplete coverage.
Original asymmetric transforms remain in their reported direction.

Next slices: integrate bounded import in the Tauri backend, bind source
identities before opening media, build a distinct pair workspace,
synchronize high-quality playback and transforms, then add track and
retention inspection and durable review decisions. Existing legacy
library report sessions must continue to work. A pair view is not proof
of match correctness or permission to delete either source.

The initial adapter is not yet wired to the UI or a complete schema
validator. Rust/Python contract checks remain authoritative for beta.1.

The initial pair workspace now has an explicit local JSON picker (64 MiB
bound), separate visual and PCM timelines, original-index candidate
pagination, and directional stream inventory/decoded audio findings. It
leaves the legacy review session intact. Import does not open source paths.
Explicit source location now checks byte length and BLAKE3 before accepting
a relocated file. Verification is point-in-time; playback and revalidation
at use remain pending. No review or deletion action is exposed for unified reports yet.

Unified visual candidates open the existing synchronized viewer after
explicit source location and a fresh full digest check at opening.
Playback uses original match direction, crop and transform, including
swapped requested sides, with the existing side-by-side, wipe, overlay,
blink, difference, linked zoom and high-resolution still controls. The
viewer is torn down when changing candidate or sources. This is a
point-in-time check, not continuous source integrity or a verified spatial
similarity-model playback pipeline. Backend/UI execution remains a CI gate.

The Linux CLI contract workflow also checks the actual generated pair JSON
with the desktop TypeScript consumer. This tests schema interoperability
rather than relying only on hand-built mock objects. Directional coverage
references must account for each full original record, not merely point
to a valid index.

Unified pair decisions and notes now save automatically in a separate
pair-reviews-v1 namespace, bound to the BLAKE3 hash of the exact JSON
bytes rather than the report path. Original noncontiguous record indices
are validated on restore. Moving an unchanged report preserves reviews;
regenerating or reformatting it requires a new review. Revision checks
prevent concurrent overwrite, failed saves block closing, and no-clobber
export preserves notes before an explicit discard. Manual annotations do
not change engine evidence. Portable import/migration across regenerated
reports remains pending.

The spatial inspector presents verified native timestamp assignments and
similarity parameters in the original decoded raster coordinate system.
It does not fabricate a full-resolution transform or merge sampled matches
into ordinary coverage. The directional retention view lists observed,
ambiguous and unconfirmed evidence and stream findings for the hypothetical
source not retained. It is not a deletion decision or exact loss estimate.

The library workspace indexes the validated legacy visual report, includes
unmatched and incomplete inputs, unions overlapping reported intervals,
and groups connected relationships without inferring transitive matches.
Search, filters, sorting, bounded pages and direct review navigation are
available. It does not open files or infer disk savings from duration.

Portable pair review export/import is supported for byte-identical reports,
with explicit confirmation before replacing current annotations. Different
report hashes remain incompatible; cross-report migration is not automatic.
The ordinary comparison consumer also preserves negative temporal rates
for reversed footage and inverts signed mappings when sides are swapped.
