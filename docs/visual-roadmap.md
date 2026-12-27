# Visual matching coverage and research roadmap

Uncopy's current visual engine operates on sampled RGB thumbnails, with
orthogonal transforms, border normalization, bounded crop/overlay and
constant-rate passes, and timeline reconstruction. This is a useful
foundation, not exhaustive transformation invariance.

| Area | Current scope | Next experiment |
| --- | --- | --- |
| Photometric | RGB, local detail and experimental luminance normalization | Chroma normalization, contrast/gamma changes, grayscale, channel shifts; retain original-pixel corroboration |
| Geometric | Eight orthogonal transforms, stable black borders, bounded fixed crop with padding, experimental fixed center rotation and translated overlaps | Unequal-scale independent crops, off-center angles, perspective, moving crop and stabilization |
| Composite edits | Localized overlay tolerance, joint crop/rate search and fixed half/three-quarter insets | Joint crop/overlay/rate, split screen, continuous inset scales and moving regions |
| Temporal | Constant positive rate 0.5–2x, disjoint edit intervals, experimental reverse playback | Piecewise time maps, variable rate, dropped/duplicated frames and freeze frames |
| Sparse visual evidence | Dense/micro sampling and informative-frame gates | Static slides, very short clips, low-detail sequences; separate evidence type and stricter independent verification |
| Source fidelity | Native detail, local motion and quality review | Content-loss maps, track inventory, subtitle and alternate-audio evidence |
| Discovery at scale | Hierarchical postings, bounded lookups, caches, local target shards and frequency-aware shortlist | Rare-first candidate admission, persistent local features, incremental indexes and natural-library resource measurements |
| Audiovisual | Separate evidence reports | Explicit stream-time origin mapping, cross-modal candidate proposal, independent verification |

## Release boundary

The alpha.5 candidate retains the existing cached 16×16 RGB representation.
Its independent local pass supports translation and fixed 1:2 and 3:4 scale
families, bounded retrieval, per-shard limits and explicit suppression
diagnostics. This is not a continuous-scale or affine feature engine.

Keep alpha.5 focused on validation, release packaging and documented known
limitations. Higher-resolution feature experiments belong to a separate
prospective alpha.6 branch: first establish a bounded descriptor extraction
and cache contract, then compare scale-aware retrieval and geometric consensus
against the alpha.5 fixtures. Preserve independent evidence and ordinary
matching parity. Do not promote experimental defaults without natural-media
validation.

## Proposed order

1. Establish a generated transformation matrix and keep existing regression
   fixtures as hard gates. Record recall, false alerts, alignment errors,
   resource use and suppression counts separately. Natural-media data is
   needed before promoting new defaults.
2. Add photometric-invariant candidate retrieval with original-pixel or
   structural verification. Distinguish shared visual structure from
   color/detail equality.
3. Extend geometric hypotheses to joint crops, padding and overlays; avoid
   all-pairs exhaustive grids. Prototype local descriptors and robust
   geometry estimation on difficult candidates.
4. Prototype signed and piecewise time maps with explicit schema/reviewer
   compatibility checks. Reversed playback is not simply another rotation.
5. Handle low-information footage as a distinct, cautiously labeled evidence
   class, not by dropping the existing temporal-variation gate globally.
6. Connect audio candidate proposals to visual verification using verified
   stream origins; keep modality-specific spans, confidence limitations and
   unique content separate.

A transformation experiment is not a deletion decision. Matching visible
content does not establish equal audio, subtitles, metadata or fidelity.
Semantic similarity (same subject/location/action) is not evidence that
two files share the same recorded footage.

See the [bounded short compound crop/orientation/rate fallback](oriented-crop-rate.md)
for a tested subset of the composite-edit roadmap.

## Integrated generated accuracy gate

`python tools/matching_accuracy_gate.py --uncopy /path/to/candidate --reference /path/to/backlog-baseline`
runs the pair and bounded-library phase probes, oriented crop/rate, secondary audio
anchors, directional track retention and detail maps, subtitle packet review, and
exact thumbnail parity. The [crossed-modality matrix](cross-modal-matrix.md) checks
sixteen directional default reports for parity and tests the opt-in evidence
against known offsets and independent-sound controls. Build the baseline at
`e4eec98ff456924c25bfb98c23a17c6e0a40051a`. Both Linux and Windows jobs are
defined in the manually triggered matching-accuracy workflow; defining a job
is not evidence that it passed. These small generated controls do not establish
natural-library recall, full content preservation or Windows installer behavior.
