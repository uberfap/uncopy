# Uncopy beta readiness

0.6.0-alpha.9 is the final alpha by project-owner direction. The next
prospective version is 0.6.0-beta.1. No alpha.10. Beta is a quality gate,
not a promise to publish immediately after alpha.9. Continue engineering
on branches and PRs without publishing each research checkpoint.

## Scope and acceptance gates

- [ ] Define and document the supported production matching modes, including
  exact duplicates, whole videos, short embedded excerpts, audio tracks
  and supported transformations. Distinguish experimental and unsupported
  cases from confirmed absence of shared content.
- [ ] Establish a reproducible positive/negative fixture matrix with
  known offsets, 5–6 second excerpts, rotations, crop, resizing, codec
  degradation, shared backgrounds, repeated frames and misleading anchors.
  Report retrieval, verification and evidence precision separately.
- [ ] Review independently measured recall and all false acceptances before
  any experimental matcher becomes a production default. Do not lower
  independent pixel, timestamp or motion gates merely to meet recall goals.
- [ ] Maintain parity of existing ordinary CLI evidence against the final
  alpha release unless an intentional, documented correctness fix changes it.
- [ ] Audit evidence and report format compatibility, cache versioning,
  bounded memory and disk behavior, interruption/restart and corrupt or
  missing inputs. Make any migration explicit and test it.
- [ ] Verify file/track loss explanations distinguish measured evidence
  from unknowns. Keep source access read-only and deletion outside automatic
  matching decisions.
- [ ] Exercise the Windows desktop review workflow end to end: restore
  decisions, synchronized playback/zoom, usable previews, report imports
  and large result sets. Audit the native GUI compatibility separately.
- [ ] Record representative large-library measurements and limitations.
  Synthetic fixture RSS or latency is not a natural-library throughput claim.
- [ ] Run Linux and Windows workspace, packaging, native GUI, desktop,
  spatial research and release gates on the exact candidate. macOS is not
  a required gate and must not be described as verified.
- [ ] Complete release documentation, package publication in dependency
  order, fresh registry install and smoke tests before changing public
  install examples.

A beta need not solve every possible edit or rate change. Its documented
supported scope must be usable and its failure modes transparent. Do not
publish solely because a version is initialized or a research PR is green.
