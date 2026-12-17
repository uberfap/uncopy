# Uncopy beta readiness

0.6.0-alpha.9 is the final alpha by project-owner direction. The next
prospective version is 0.6.0-beta.1. No alpha.10. Beta is a quality gate,
not a promise to publish immediately after alpha.9. Continue engineering
on branches and PRs without publishing each research checkpoint.

## Stable release scope freeze — 2026-12-17

The project owner has ended the beta series at v0.6.0-beta.4. No further
betas or research prereleases for 0.6.0. Target the stable release directly
if the exact candidate satisfies the gates. If a downloadable prerelease is
needed for final validation, publish 0.6.0-rc.1 and, only if a defect requires
another candidate, 0.6.0-rc.2. Two published RCs is the maximum. If more
fixes are needed, validate them on development commits without creating
another prerelease. This limit never authorizes bypassing correctness gates.

Freeze production defaults and evidence acceptance. Keep hardware lanes,
weighted scheduling and other research options experimental. Do not promote
an unvalidated decoder, change matching thresholds, or add features during
the freeze. Defer additional research to post-release development.

Integration includes the already CI-validated #122–#126 branches; the
combined stable tree requires its own CI and physical validation. If an
experimental path fails its targeted validation, fix it or remove it from
the release candidate rather than prolonging the beta series.

Before merging the stable candidate:
- Verify exact payload and evidence parity, zero warm decodes and zero
  mixed warm admission probes on the owner's existing eight-video workload.
- Verify standalone CUDA planar parity on the seven compatible sources,
  including the corrected timeline case, or exclude the unvalidated path.
- Record outstanding hands-on Windows review findings and representative
  library behavior (#49, #55); explicitly document remaining limitations.
- Review version and schema compatibility, source safety and release notes.
- Require green Linux/Windows, packaging, desktop and installer checks on
  the combined candidate. macOS remains unverified.

After acceptance, date the changelog and use the existing production
release workflow. Verify the installer and manifest, publish core then CLI,
verify clean registry installation, then update public installation pins.
If an RC is needed, synchronize its version and locks, publish the verified
GitHub prerelease/installer, and use it for the remaining hands-on checks.
An RC registry publication is optional; the stable registry release is not.
Do not declare publication based only on a candidate version or CI status.

## Planned release sequence

The original alpha and beta milestones below are historical. The stable
scope freeze above supersedes the earlier flexible prerelease plan.
RC.1 and RC.2 are optional, not mandatory milestones; no RC.3.

| Version | Milestone | Exit condition |
| --- | --- | --- |
| 0.6.0-alpha.9 | Final research alpha | Exact-head CI, measured spatial gains and documented limitations; no experimental matcher enabled by default |
| 0.6.0-beta.1 | Integrated analysis engine | A coherent supported CLI/core pipeline for relationship, interval, transformation and track-loss evidence; explicit unknowns and opt-in experimental paths |
| 0.6.0-beta.2 | Desktop product maturity | Windows review workflow, synchronized comparison, persistence, usable previews and actionable loss explanations |
| 0.6.0-beta.3 | Reliability and performance | Representative library tests, corruption/recovery tests, measured resource bounds, false-positive review and documented support matrix |
| 0.6.0-rc.1 (if needed) | Downloadable release candidate | Feature freeze; automated release gates met; only defect, security, documentation and packaging fixes |
| 0.6.0-rc.2 (if needed) | Final validation | Revalidate fixes on the exact candidate; no new feature scope |
| 0.6.0 | Stable release | All release gates pass, packages and installation verified; known unsupported cases explicitly documented |

Continue frequent focused commits and PRs between published milestones.
Do not start alpha.10. After the final alpha is published and registry
verification succeeds, initialize beta.1 as the prospective development
version, not an immediate release. Prefer a separate experimental option
over silently promoting a research result. Preserve the final alpha's
ordinary evidence as an immutable regression reference; document and
test intentional correctness changes rather than enforcing mistaken
behavior forever.

## Remaining physical checks for the frozen candidate

Reuse the existing eight-source benchmark and its seven CUDA-compatible
sources. The `tools/stable_decoder_validation.py` helper checks the input
hashes and sizes against the earlier local summary before running both
matrices. It keeps independent fresh caches and collects both summaries.
Review exact payload parity, recovery diagnostics and zero warm probes;
a speedup is desirable but not a correctness gate. A weighted scheduling
sweep, a full-library rescan and a new research benchmark are not required
for the release if the existing representative results and limitations
are recorded.

On Windows, install the exact candidate (verified installer manifest),
open an existing real JSON or gzip report and inspect a representative
pair. Check synchronized playback/zoom, decision persistence across
restart, scan history/source linking and both themes at normal and small
window sizes. Use an existing report or a small scan; no full-library
rescan is necessary. A reproducible crash, lost review decision or
incorrect source access is a blocker. Unmeasured native timing and
remaining usability polish should be recorded without claiming validation.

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

## Beta.1 implementation checkpoints

The prospective integration branch starts with two pure core APIs: `coverage`
partitions temporal observations into disjoint extents, and `pair_analysis`
joins exact, ordinary visual and audio reports for a selected pair. No
matcher, decoder or file write is invoked by either API. They require the
caller to establish consistent source identity across reports. Unknown audio
stream inventory and duration remain unknown, and overlapping evidence is
represented conservatively rather than treated as independent coverage.
The first APIs do not include experimental visual reports, track-loss
conclusions, or a persistent schema. Do not mark the integration gate
complete until those contracts and their end-to-end adapters are validated.

The `tracks` API adds read-only stream enumeration with strict pre/post
source hashing, bounded local ffprobe output and timeout. Stream index,
kind, codec, reported duration (when present) and attached-picture status
remain metadata only. It does not yet bind legacy matching records to
specific streams. A generated multi-audio fixture and source-mutation
check are included in Linux media regression CI. Probe failure must
remain unknown, never an empty inventory asserting absence of tracks.

The next integration checkpoint adds `track_analysis::compare`, which
reports potential counterpart stream indices separately for each direction.
Only equal whole-file digests and lengths establish byte identity; matching
stream types/codecs alone never establish track content equality. A missing
same-kind stream is a metadata finding, not proof of absent content.

`analysis::analyze` owns the independent reports for an explicitly selected
pair. The default is exact-only; callers opt into visual/audio matching,
track enumeration and bounded spatial research. Probe and spatial failures
remain distinct from not-requested stages. Both source contents are hashed
before and after the orchestration; revalidate before using the pair view.
This adds I/O and is not a transient/adversarial edit guarantee. Existing
matchers still use their original profiles and report formats. Spatial
search retains the original native assignments and geometry in a separate
result, with a caller-provided private cache, a 4096-sample target cap and
at most 32 attempts; no automatic continuous-coverage or stream-retention
inference. See the schema and CLI notes below for the implemented integration.

The optional `audio_tracks` stage compares full decoded audio streams by
explicit container stream index, using the existing idle-progress watchdog
and FFmpeg SHA-256 hash muxer with f64 PCM. It compares reported rate and
channel count, distinguishes known matching layout from unknown layout,
and retains all equal counterparts. Admission is capped at 16 audio streams
per side; no deliberate downmix or resampling is requested. FFmpeg sample
representation conversion and implicit format handling still apply. The
hash does not encode timing, gap placement, packets or metadata. A missing
hash match does not establish unrelated audio or prove loss. The legacy
first-stream mono 48 kHz comparison retains its original arguments.
Generated remux fixtures exercise reordered equal streams, an extra
unmatched stream, budget omissions and stale source rejection.

## Release audit

`uncopy analyze-pair LEFT RIGHT` defaults to exact-only. Request visual,
acoustic, inventory, decoded audio or bounded spatial evidence explicitly.
[Unified pair JSON](unified-pair-report.md) documents the CLI, experimental
profiles and current limits. Schema 1 is additive. Published alpha install
examples stay pinned until both beta packages pass registry smoke tests.

- Cache version probes and short media reads use bounded capture. Long
  decodes use progress watchdogs. End-to-end cancellation remains open.
- Strict fingerprints and profile separation remain the defaults for pair
  analysis. Fast library inventory validation trusts metadata. It cannot
  detect every replacement. Neither mode guarantees continuous integrity.
- Generated regression controls cover preflight, closed pipes, stale inputs,
  cold/warm reuse, stream reordering and capped native windows. The alpha.9
  release reference remains fixed. No thresholds have been relaxed.
- For a 32-sample 4 Hz query, the nominal first-to-last span is 7.75 s.
  A 256-frame 60 fps target spans only 4.25 s before seek margins. Inspect
  actual PTS on variable-rate input. A shorter query or a new window may
  be necessary. A capped search cannot establish absence.
- CUDA thumbnail execution, unusual formats, color and rotation parity and
  throughput still need representative hardware measurements. This mode is
  opt-in and does not affect software caches or acceptance thresholds.
- Retain the report size limit in consumers until measured memory use is
  acceptable. Review exact-candidate CI, packaging and generated evidence
  before release. Desktop gallery and review migration remain beta.2 work.
