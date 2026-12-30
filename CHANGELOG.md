# Changelog

Notable user-facing changes are recorded here. Published tags are immutable.
See [GitHub Releases](https://github.com/uberfap/uncopy/releases) for earlier releases
and [the technical reference](docs/README.md) for algorithm history.

## 0.7.0-rc.1 — Unreleased

Development candidate for the proposed stable 0.7.0 release; no tag, installer
or registry upload is implied by these notes.

### Scan evidence and matching

- Corroborate ordinary forward visual candidates with signed temporal motion,
  including a bounded half-second/one-second fallback for genuine low-motion
  clips. Inconsistent candidates are withheld and reported as incomplete, not
  evidence of absence. Reuse existing fingerprints and exact SIMD comparisons.
- Strengthen experimental fixed-crop verification after rectangle refinement,
  including narrowly reverifying uncertain endpoints at the measured offset.
  Recover additional asymmetric, reflected, rotated, eighth-second and partial
  crops using bounded exact geometry proposals on the already-decoded grids.
- Recover additional distinct late, repeated and re-encoded excerpts in the
  opt-in saturated-band replay, including previously admitted but truncated
  coarse candidates. Preserve retained measurements and use explicit residual
  work limits. Shared or repeated material is never a deletion verdict.
- Keep sparse, static, severe geometry, native phase and budget-limited evidence
  explicit. Add repeatable adversarial FFmpeg and exact algorithm tests.

### Desktop review and recovery

- Harden report and archive admission with bounded, source-identity-aware review
  validation. Support read-only inspection of unavailable or historic evidence,
  recover overlaid review decisions without replacing existing work, and keep
  exact report identity in follow-up detail probes.
- Add validated scan preferences, keyboard-accessible review queues and reviewed
  coverage, paired probe-capped uncertainty, paged inspection, and safe recovery
  for interrupted/unavailable scan and archive workflows.
- Distinguish withheld candidate and sparse-crop evidence from complete visual
  coverage, including in scan history. No extra inference of safe removal or
  lossless media equivalence from partial coverage.
- Add an isolated native test harness and generated archive/browser acceptance
  fixtures. Native Windows release acceptance remains required before publication.

### Compatibility and migration

- Existing CLI options and report schemas remain compatible: new diagnostics
  and review coverage are additive; historical reports lacking them remain
  readable. Retained visual matches may be more conservative where previously
  ambiguous or inconsistent evidence was accepted.
- All media operations remain read-only. Source media, audio, subtitles and
  unmatched intervals are never authorized for deletion by these reports.
- This candidate does not change public registry installation examples; the
  stable release version will only be exposed after acceptance and publication.

## 0.6.6 — 2026-12-29

- Expand the opt-in saturated-band replay to recover additional distinct short
  excerpts without replacing ordinary match evidence. Add a bounded native
  phase probe and explicit small-library phase search for eligible short clips.
- Extend the opt-in crop/rate fallback to some nearly full-length clips with
  an orthogonal orientation change, and add secondary spectral-anchor lookup
  to experimental audio discovery. Existing matching defaults are unchanged.
- Add bounded native PCM trailing-edge probes and separate probe-capped
  acoustic coverage to pair reports; unsupported inputs stay inconclusive.
- Add directional visual detail maps and a keep-either-file review that
  distinguishes observed footage, unknown coverage, reported track slots and
  direct one-to-one decoded audio matches. Evidence is not a deletion verdict.
- Improve desktop keyboard navigation, focus restoration, gallery labels and
  minimum-window comparison layout, with generated browser regression tests.
- Optimize exact full-frame thumbnail aggregation; add local parity, decoder
  calibration/recovery and cross-modal ground-truth controls. No inferred
  natural-library speedup or exhaustive transformed matching claim.
- Keep source media read-only; opt-in analysis never establishes safe removal.

## 0.6.5 — 2026-12-22

- Opt-in crop search recovers more off-grid crops combined with horizontal
  mirroring, with direct verification before adding a match.
- With both `--crop-search` and `--rate-search`, recover some short,
  nearly full-length cropped clips played at a different speed. Dense
  sampling reuses decoded frames at different cadences for fractional
  speeds, such as 1.5×, rather than decoding again.
- Added timestamp regressions for 1.5× and 2× and a control with a
  three-second replacement scene. Default matching, audio matching and
  deletion guidance are unchanged.

## 0.6.4 — 2026-12-21

- Pair analysis distinguishes sampled visual timestamps from estimated
  boundaries. Opt in with `--probe-visual-edges` for a bounded check
  on eligible identity matches. A detected difference can shorten the
  separate probe-capped coverage view without changing legacy evidence.
- Add experimental `probe-pcm-edge` for same-rate mono signed-16-bit PCM.
  It reports the first unequal decoded sample in a bounded window, or
  an inconclusive result for unsupported inputs.
- Add a reproducible 16-video, 120-pair adversarial benchmark and timestamp
  controls for overlapping excerpts, reordered scenes and unique edits.
- Matching defaults, source files, caches and deletion policy are unchanged.

## 0.6.3 — 2026-12-21

- Use the desktop reviewer’s monochrome overlapping squares for the Windows
  app, installer and uninstaller. If a pinned shortcut still shows the
  older icon, unpin it and pin the newly installed application.
- Align the web and documentation artwork with the desktop icon.
- Media matching, scan caches and saved reviews are unchanged.

## 0.6.2 — 2026-12-18

- Add opt-in `find-excerpts --saturation-replay` for short full-frame excerpts
  hidden by saturated posting bands. It reuses decoded thumbnails, runs the
  ordinary verifier, and only adds previously unmatched pairs. Replay is
  bounded and does not make a suppressed result exhaustive. Ordinary matching,
  verification thresholds, cache identity, and suppression counters are unchanged.
- Add `--resume RUN_DIR` to the checkpoint benchmark. Restore only complete and
  verified cold/warm pairs; restart incomplete pairs with fresh caches. Benchmark
  journals stay local and may contain source paths. Production resume is unchanged.
- Correct the requested input-thread total reported by mixed-lane calibration.
  This diagnostic fix does not make hardware eligible for automatic selection.
- Clarify the stable publication runbook and document the scope of the generated
  selective-decoding and saturation controls.

## 0.6.1 — 2026-12-17

- Correct the crates.io CLI and core README installation instructions and
  remove obsolete beta references. Link to the current public API documentation.
- Add a packaging regression gate against stale prerelease instructions.
- Refresh the website's monochrome screenshots and embed comparison GIFs
  with content-versioned asset URLs and reduced-motion still alternatives.
- Documentation and version metadata only. No decoder, matching, report,
  cache or application behavior changes relative to 0.6.0.

## 0.6.0 — 2026-12-17

- First stable 0.6-series release. Existing software decoding, matching
  thresholds and source read-only behavior remain unchanged. Experimental
  searches and acceleration remain opt-in.
- Introduce the monochrome light and dark desktop and website appearance,
  refine scan progress, and document the trusted development scan worker.
- Validate the candidate on the owner's Windows machine: 32 cold/warm runs
  over eight mixed and seven CUDA-compatible source files, exact fingerprint
  payload parity, no failed or partial decodes, and zero decoder processes
  on warm runs. Standalone CUDA timeline recovery remains explicitly reported.
  These inputs contained no match intervals; this is not a recall claim.
  The owner also accepted the Windows installed-app review.
- Add experimental, explicitly configured heterogeneous CUDA planar, software
  and QSV visual decode lanes. Keep independent worker ceilings and fingerprint
  profile identities; reserve unsupported source groups for software.
- Cache definitive mixed-lane codec admission decisions by strictly verified
  content, decoder/tool signature and admission schema. Unchanged warm scans
  avoid admission subprocesses. Missing or corrupt decisions are reprobed;
  transient failures are not cached.
- Recover a validated CUDA planar playback timeline when required, preserving
  separate cache identity and explicit recovery diagnostics. Hardware parity
  is limited to tested inputs; unsupported or failed decoding remains visible.
- Offer optional relative lane throughput weights and per-lane successful
  fresh-source observations for controlled benchmarking. No automatic hardware
  selection, inferred device rate or default change.
- Add bounded short-excerpt saturation replay regression controls. These are
  test-only: no new production search path or relaxed verification threshold.
- Rust callers may use the experimental `DecodePlan` and
  `scan_excerpts_with_plan` APIs. Mixed reports add lane assignments, admission
  diagnostics and observations; the existing report schema remains additive.
  Use defaults for newly added public configuration fields.

## 0.6.0-beta.4 — 2026-12-15

- Save verified minutes for eligible long videos in the Windows desktop
  app. Opt in under Decoder settings, then scan the same inputs again
  after interruption. History stays compatible and defaults are unchanged.
- Skip repeated checkpoint admission probes on strict, verified warm hits.
- Eliminate redundant full-file reads in exact and multitrack pair reports
  while retaining source validation and hard-link accounting.
- Add experimental CLI `--hwaccel cuda-planar` for selected-frame download.
  Generated Windows NVIDIA controls passed exact software payload and
  evidence parity for planar and planar streaming; broader GPU validation
  remains open. Ordinary CUDA did not preserve exact evidence.
- Recover additional short centered crops in opt-in `--crop-search` using
  the existing grid samples. Restrict new evidence to previously unmatched
  pairs and check for localized motion disagreements on repetitive footage.
- Add opt-in software `--decode-cpu-budget auto|N` for visual scans. Keep
  default scheduling unchanged. Require exact payload parity, stable
  diagnostics and matching counters for CPU calibration recommendations.
- Experimental continuous recovery decodes contiguous gaps and verifies
  both joins before reusing later checkpoints.
- Rebuild border-normalized thumbnails from validated checkpoint records,
  eliminating the temporary assembly file. Report logical replay bytes
  separately from checkpoint writes and transport spools.
- Add a mixed-library benchmark gate with exact payload and evidence checks,
  explicit local input exclusions and optional resource telemetry. On eight
  distinct Windows H.264 inputs (835 seconds), all six passes agreed;
  cold wall time was 30.760 s default, 16.862 s budgeted and 16.851 s
  budgeted with recovery. One previously failed malformed-bitstream input
  was excluded; the original failure remains documented. This single trial
  had no matching intervals; generated positive controls are separate.
- Verify the installed Windows executable icon in installer CI; native
  interactive taskbar behavior remains a separate validation task.
- Rust callers using exhaustive matches must account for
  `HardwareAcceleration::CudaPlanar`; exhaustive `FingerprintCacheStats`
  literals gain `segment_replay_bytes`, and `DecodeOptions` gains
  `decode_cpu_budget` (use `..DecodeOptions::default()` where appropriate).
  Experimental defaults remain unchanged.

## 0.6.0-beta.3 — 2026-12-14

- Reuse verified inventory durations on strict warm scans, skipping redundant
  probes and rewrites while retaining full source hashes.
- Schedule longer visual decode groups first to reduce the long-file tail;
  preserve content-based cache grouping and deterministic matching order.
- Batch raw-grid spool reads and expose separate cumulative decoder process
  and fingerprint-construction worker times alongside stage wall time.
- Add an experimental bounded input-decoder thread count with isolated cache
  identity; the one-thread reference remains unchanged.
- Add experimental `--stream-grids` with a separate cache identity and
  report logical temporary grid bytes. Existing scans keep the file transport.
- Add independent visual decode worker concurrency with unchanged defaults,
  cache identity and deterministic matching order; expose the limit in CLI,
  reports, and desktop decoder settings.
- Experimental CLI resumable software decode windows retain complete raw grids
  in strict, isolated checkpoints and replay the whole timeline before matching.
  Narrow rational CFR H.264 eligibility, including fractional durations;
  no default or arbitrary-media parity claim.
- Losslessly pack resumable RGB checkpoints and optionally batch strict source
  verification under a bounded pending-memory limit; default per-window recovery.
- Optional automatic checkpoint admission by minimum duration and supported
  timeline metadata; short/unsupported sources use ordinary fingerprint keys.
- Experimental continuous checkpoint transport avoids repeated decoder startup
  for the missing contiguous suffix, with independent profile keys.
- Offer per-worker threads and streaming under desktop decoder settings.
  Keep both experimental, with the original defaults and job history format.
- Rust callers constructing `DecodeOptions` can use `..DecodeOptions::default()`
  for the new fields, or specify `decoder_threads: 1`, `stream_grids: false`,
  `decode_jobs: None`, `checkpoint_seconds: None`, `checkpoint_batch_windows: None`,
  `checkpoint_auto_min_seconds: None` and `checkpoint_continuous: false`.
- Update exhaustive Rust matches for `HardwareAcceleration::CudaThumbnailSelected`
  and `ScanProgress::VideoCoverage`. Coverage includes restored windows.
  `ScanMetrics` gains `grid_spool_bytes`, `decode_jobs`, `decoder_worker_time`
  and `fingerprint_worker_time`. `FingerprintCacheStats` adds checkpoint
  counters and the `checkpoint_sequential` map.
- Introduce opt-in CUDA thumbnail selection before GPU scaling and transfer;
  hardware support and evidence parity remain experimental.
- Continuous checkpoints use bounded RGB and timestamp channels rather than
  separate transport spools; opt-in input decoder threads are supported by
  both checkpoint transports. Keep strict timeline and source validation.
- Avoid full raw assembly replay when both border axes are excluded, including
  late exclusion on complete checkpoint scans. Retain the reference replay
  for surviving border hypotheses and the conservative partial recovery path.
- Prepare losslessly packed pending checkpoint records before full-source
  verification to improve batching under the retained-byte budget; retain
  per-batch and final post-fingerprint full-source checks.
- Normalize supported QSV hardware surfaces to planar YUV after timestamp
  selection; isolate the revised profile cache. Generated Windows H.264
  controls passed evidence parity, not a general hardware acceleration claim.
- Add checkpoint benchmark presets, input selection, progress, ETA, thread
  budgets and fail-closed cross-build evidence comparison. The focused matrix
  checks ordinary and continuous scans with one and four decoder threads,
  including exact fingerprint, match, diagnostic and invariant-counter parity.
  Linux and Windows generated controls exercise a positive match. Performance
  depends on the source and hardware. Software decoding with one input thread
  remains the default.

## 0.6.0-beta.2 — 2026-12-14

- Add a dedicated pair review workspace with independent evidence timelines,
  explicit local source binding, retention observations and portable reviews.
- Add a responsive media library with direct relationship navigation,
  cancellable thumbnails and content-bound local thumbnail caching.
- Replay verified spatial assignments with registered, overlay and difference
  views; keep sampled evidence distinct from continuous playback.
- Stream lossless gzip visual library reports with unchanged review identity.
- Add optional complete-link alignment grouping without merging evidence or
  review decisions, plus a synthetic archive and navigation regression harness.
- Add a Windows scan workspace with native media selection, typed sampling and
  decoder options, live stage progress, contained cancellation, bounded
  diagnostics, durable job history and interrupted-job recovery.
- Open admitted scan results directly, automatically linking available local
  files within the original selection scope. Historical source hashes are
  checked on use where present; older and manually linked media are unverified.
- Add optional strict-cache historical source and alignment digests and
  explicit, conservative one-to-one review migration between trusted reports.
  Never overwrite destination annotations or infer historical identity by name;
  legacy reports and whole-pair labels are not automatically migrated.
- Improve UI scale, responsive scan layout, review-queue navigation and
  dismissible report warnings without changing underlying evidence.
- Replace the native application icon and distribute a same-revision Windows
  NSIS installer with verified CLI identity and installation/uninstall tests.
  The installer is unsigned; FFmpeg and ffprobe remain external requirements.

## 0.6.0-beta.1 — 2026-12-13

Analyze two files together while keeping visual, audio, track and sampled spatial evidence separate. Existing matching commands remain available.

- Introduce deterministic temporal coverage aggregation with explicit
  unconfirmed and ambiguous ranges, original evidence indices, and
  unknown-duration support. Do not equate observed coverage with retention.
- Add a read-only pair analysis API joining existing exact, ordinary visual
  and audio reports while preserving original records and direction.
- Add bounded, content-bound ffprobe stream inventory with original stream
  indices, codec, optional reported duration and attached-picture metadata.
  Enumeration is not per-track comparison or proof of retention.

- Compare directional track inventories without assuming that same-kind
  streams contain the same material; preserve whole-file identity separately.
- Add an explicit source-bound pair analysis entry point that orchestrates
  existing exact, visual, audio and track stages and optional experimental
  spatial retrieval/refinement with original native timestamp evidence.
  Sparse verification points are not treated as continuous track coverage.

- Add optional per-audio-stream decoded sample comparison, retaining original
  container indices, sample rate, channel count and reported layout. Compare
  complete f64 PCM representations without intentional resampling/downmixing;
  expose decoding failures, missing metadata and budget skips separately.
  Equality does not establish packet, timestamp or metadata preservation.

- Add `analyze-pair` human-readable beta CLI preview, exact-only by default,
  with opt-in dense visual intervals, acoustic intervals, track inventory
  and bounded per-stream audio comparisons. Directional audio findings
  distinguish equal samples, no equality reported and incomplete analysis.

- Add a separate versioned unified JSON export to `analyze-pair --json-report`,
  retaining legacy visual/acoustic evidence documents, source hashes and
  directional coverage/track findings. Preflight output and publish a
  same-directory temporary file without replacing an existing destination.
- Expose explicitly bounded sequence+dense spatial research through
  `--spatial-cache` and `--spatial-target-samples`, retaining integer PTS,
  native assignments, model diagnostics and rejected/skipped outcomes.
  This is sampled evidence only, not continuous coverage or loss advice.

- Forward live stage and matcher progress during pair analysis; expose the
  bounded native target frame budget and default to 256 frames to avoid
  prematurely truncating ordinary 30 fps target windows.

- Enable strict reusable visual and acoustic fingerprint caches for pair
  analysis, adjustable worker counts and explicit ordinary visual hardware
  decoder profiles. Retain the requested decoder and cache metrics in JSON.

- Add a priority-first review partition without discarding competing visual
  evidence or changing coverage. Bound default console output to 20 records;
  use `--all-alignments` for the full listing. Add independent Python
  validation of unified pair report references and accounting.

- Add isolated experimental CUDA thumbnail decoding (`--hwaccel cuda-thumbnail`)
  and a local decoder-profile benchmark harness. GPU resampling parity and
  throughput require real hardware measurements before promotion.

- Bound FFmpeg and FFprobe version checks during visual cache setup.
  Preserve pair exports when stdout and stderr close early.
- Write compact, buffered pair JSON without cloning nested evidence trees.
  Existing reports remain readable. A regenerated report has a new byte
  identity, so keep the original file alongside byte-bound reviews.
- Validate full directional interval coverage, native budgets, stream roles
  and decoded audio findings against the evidence. Flag decoder benchmark
  divergence, partial scans and unexpected decoding on warm runs.

- Add explicit `--hwaccel cuda-fallback` for NVDEC surface exhaustion.
  Restart the affected file in software and keep the result uncached.
  Expose per-file fallback provenance and per-cadence band suppression.
  Check executable and input stability during decoder comparisons.

## 0.6.0-alpha.9 — 2026-12-13

Experimental geometric proposal and transformed-excerpt recall research.
Ordinary CLI matching and accepted evidence formats remain unchanged.

- Add an experimental bounded dense raster registration proposal search,
  with optional native fallback after descriptor-based refinement fails.
  The existing strict native alignment, pixel and motion checks remain.
- Add a separate experimental multi-anchor descriptor geometry estimator
  and fallback, requiring distributed spatial support across observations.
- Add an optional full-sequence compact-sketch shortlist that ranks eligible
  offsets before candidate truncation, independent of posting votes.
- In a three-seed encoded raster benchmark, the baseline and dense proposals
  together recover 70/72 intended geometries (baseline 67/72), with no
  incorrect accepted dense fit. In an expanded generated video suite,
  sequence retrieval plus dense fallback retains 14/14 known excerpt
  starts and strictly verifies 12/14 (baseline 11/14 and 7/14). All six
  negative controls reject. Heavy combined transforms still fail strict
  verification; pooled descriptors add no recovery on these fixtures.
  See [measured limitations](docs/spatial-geometry-roadmap.md).
- This is the final alpha; subsequent development targets the
  [beta milestones](docs/beta-readiness.md) without promoting experimental
  matchers to production defaults prematurely.

## 0.6.0-alpha.8 — 2026-12-13

Experimental persistent spatial source inventory and reusable retrieval research.
Ordinary CLI matching, evidence formats and reviewer behavior remain unchanged.

- Add an experimental content-addressed source-to-sketch inventory for explicit
  schedules. Strictly hash source content on every access; validate compact
  records and reuse them without reading scheduled rasters.
- Reuse fixed-overlap target pages and bounded persisted posting shards across
  query lengths, preserving separate candidate verification and the legacy
  query-specific retrieval API.
- Add optional posting-byte admission limits with in-memory fallback,
  serialized publication, and stable file-ID shard grouping for incremental
  retrieval. IDs remain caller-managed; no automatic deletion or global quota.
- Add read-only cache accounting and optional compact-only preparation that
  does not persist sampled source pixels on new inventory misses.
- Generated retrieval tests cover 32, 128, 512 and 1,024 short synthetic files
  with exact cached/uncached report parity and all planted offsets retained.
  In two lossless encoded fixtures, compact-only preparation reduced cold
  cache bytes by about 56% with identical native evidence; warm restarts
  decoded no scheduled frames. These are not natural-library speed estimates.
- Two-seed encoded excerpt experiments verified identity and rotation plus
  resizing (2/2 each). Crop plus rotation was shortlisted but not verified
  (2/2 retrieved, 0/2 verified); heavily combined transforms were missed.
  No hard negative was accepted. Diagnostics show the five known combined
  raster misses lack sufficient correct descriptor correspondences despite
  passing the pixel check at the known geometry. Strict thresholds are unchanged.
  See [research measurements and limitations](docs/spatial-inventory-roadmap.md).

## 0.6.0-alpha.7 — 2026-12-13

Experimental spatial library storage, sharded candidate retrieval and
native verification. The production CLI, reviewer, ordinary matching and
existing fingerprint formats remain unchanged.

- Add an opt-in, independently versioned scheduled spatial raster cache.
  Bind complete windows to source content, decoder version, sample origin,
  count, resolution and batch schedule; validate bounded records and checksums.
  Reject partial, changed-source and corrupt entries without replacing files.
  Expose cold/warm status and source hashing cost in the discovery example.
  Reuse overlapping ranges on a fixed grid with explicit seek boundaries.
- Measure cold and warm cache stages on generated FFV1 fixtures and gate
  exact raster, hybrid proposal and strict native report parity. Compare
  ordinary CLI evidence against the immutable alpha.6 release.
- Persist checksummed compact descriptor and centered luminance sketches.
  Add experimental sharded retrieval with per-file and global budgets,
  frequency suppression, repeat handling and worker determinism tests.
  Shortlisted offsets require independent native verification. See the
  [measurements and limitations](docs/spatial-library-roadmap.md).
- Verify shortlisted library offsets on the native timestamp timeline.
  Preserve exact filter PTS, similarity parameters and assignment counts.
  Distinguish rejected offsets, incomplete alignment, failed attempts and
  skipped work. Accept shorter dense windows only when the entire query
  can still be verified. Preserve the existing strict thresholds.
- Add a repository example for searching several explicitly selected video
  windows. Revalidate source content before emitting results. The example
  uses private local caches and produces diagnostic text.
- On two generated FFV1 libraries of 32 files each, the two-offset file cap
  retained five of seven occurrences. A four-offset cap and whole-query
  ordering recovered all seven in twelve verification attempts per library.
  Five other starts were rejected and 100 were skipped. These fixtures
  do not measure natural-library recall. The five known combined-transform
  misses in the older MPEG-4 cascade remain outside the required recoveries.

## 0.6.0-alpha.6 — 2026-12-13

Experimental higher-resolution spatial correspondence and native timestamp
refinement. The new research APIs and repository examples are independent of
the existing production CLI discovery and reviewer.

### Spatial matching

- Add bounded 64/96/128-pixel grayscale rasters, multiscale normalized
  patch descriptors and rotation-aware feature extraction.
- Estimate continuous similarity geometry (uniform scale, rotation and
  translation) from mutual descriptor correspondences with ambiguity
  rejection, distributed support and outlier refinement. Independently
  verify textured pixel overlap and motion across aligned frames.
- Add exhaustive and ranked paged excerpt search, optional multi-baseline
  motion corroboration, and a hybrid descriptor/coarse-temporal retrieval
  profile. Coarse retrieval tests centered crop scales and quarter turns;
  approximate proposals are not accepted evidence.
- Preserve normalized native FFmpeg presentation timestamps with rational
  time bases; refine local normal-rate offsets with exact-raster voting
  or a bounded similarity-based timestamp sweep.
- Estimate local geometry automatically, polish multiple anchor proposals
  after strict failures, and optionally try lower raster resolutions.
  Report rejected models, ambiguity, timing residuals and tile-level
  contradictions without relaxing strict verification.
- Connect bounded unknown-offset candidate retrieval to independent native
  verification. Repository research examples expose selection audits,
  decode timings, and optional 256-frame scheduled batches with reference
  raster and proposal parity diagnostics.

### Measured validation

- Generated raster cascade: 72/72 intended transformations; encoded
  constant-frame cascade: 67/72, with no accepted unrelated control among
  nine per matrix. Generated temporal fixtures exercise frozen sequences,
  wrong offsets, repeated occurrences, initial PTS gaps, crop/rotation
  retrieval and batch seams.
- On one natural-video pair, exact native refinement recovered all 80
  sampled raster pairs in four windows with a consistent normalized
  timestamp offset and no contradictory transitions. This is not
  full-resolution byte equality.
- Seven transformed variants of one natural excerpt passed local
  automatic verification across the tested resolutions. Two presumed
  wrong-time controls rejected at all three adaptive resolutions.
- End-to-end hybrid retrieval recovered both the crop and combined
  crop/quarter-turn/resize occurrences across 5,000 scheduled target
  samples. Correct global proposal ranks were fourth and first,
  respectively; each passed 19/19 motion checks, rejected the other
  15 shortlisted hypotheses, and had no decode errors. The combined
  result retained five strict-passing temporal assignments under its
  winning model, so exact temporal alignment remains ambiguous.
- A same-run scheduled batch comparison decoded 5,020 identical rasters
  with 64- and 256-frame batches, with identical proposals and the
  same recovered crop occurrence. Decode time was 61.341 versus 53.728 s
  (12.4% less). This single comparison does not establish a general
  throughput or parity guarantee; the 64-frame default remains.

### Scope and release safeguards

- New spatial research is opt-in and separate from ordinary CLI evidence,
  caches, timeline reconstruction and desktop review. No persistent spatial
  index, library-wide integration, arbitrary affine/reflection support,
  variable-speed native refinement or automated deletion is introduced.
- Bounded retrieval can miss occurrences; a missed match is inconclusive.
  Higher-resolution crop motion verification remains unresolved, and
  adaptive matching tests additional hypotheses. The natural results
  above reuse one source excerpt and are not independent population-wide
  recall or false-positive estimates.
- Release gates include the spatial raster and encoded-media suite,
  existing Linux/Windows checks, packaging and GUI checks, and ordinary
  visual evidence parity against published alpha.5. Registry publication
  remains a separate verified step.

## 0.6.0-alpha.5 — 2026-12-13

Experimental discovery prerelease. The independent acoustic and transformed-visual passes are opt-in.

### Experimental acoustic matching

- Add opt-in spectral-landmark acoustic interval retrieval, bounded candidate voting and offset verification, with independent acoustic evidence and persistent cache support.
- Measure short, noisy, interrupted and re-encoded audio against generated positive and negative controls. Shared audio alone is not evidence of shared footage or track equality.
- Associate independent audio and video reports using explicit stream origins where available.

### Experimental visual matching

- Add independent photometric, reverse-playback, fixed-angle center rotation and local-region search passes.
- Extend cropped and padded footage discovery, including joint crop/playback-rate experiments.
- Discover translated overlaps and fixed half-size and three-quarter-size insets, with RGB and temporal motion corroboration.
- Bound local target indexes in shards while retaining eligibility for cross-shard comparisons. Prefer at most 16 files per shard, configurable via experimental `--local-shard-files`. Prioritize rare descriptors and target diversity, isolate incompatible patch scales, and screen weak candidates before expensive geometric refinement.
- Add integral RGB sums, deterministic hash-based hypothesis accumulation and detailed local retrieval workload/timing diagnostics.
- Keep the new visual passes opt-in and separate from ordinary evidence, timeline reconstruction and desktop review.

### Validation and known limitations

- Generated transformation matrices, multi-shard tests, mixed-library stress fixtures and worker-count parity checks cover the new passes.
- The generated visual transformation matrix covered 24/24 positive cases across its tested profiles and flagged no designed negative case (5 controls). The acoustic matrix's signal-aware profile detected 6/6 challenging excerpts versus 4/6 in the baseline; no designed negative pair was flagged among 35 controls. Cold/warm acoustic evidence and serial/parallel verification evidence were identical in these tests.
- At the measured intermediate optimization revision, local-stage elapsed time fell by roughly 25–30% across the three small synthetic libraries. Natural-footage accuracy and large-library throughput remain unestablished.
- Repetitive descriptors, bounded admission, unsupported spatial transformations and incomplete content/track coverage remain limitations. Missing matches are inconclusive; matches do not authorize file deletion.
- The validated candidate passed all four CI workflows, including ordinary evidence parity against published alpha.4 in 41 generated pair/sampling combinations. The publication workflow reruns the release gates on main. Registry publication is a separate verified step.
- The preferred 16-file target shard cap recovered one previously missed relationship on the 50-file library (11/12), at the cost of roughly twice the posting visits compared with the earlier one-shard optimization. Peak indexed postings fell from 203,252 to 80,449; this is not process memory. Across four stress libraries the measured result is 32/33 intended relationships and zero of 2,104 designed negative pairs flagged. The remaining known miss is recovered in isolation and with an 8- or 4-file shard cap on the same library (12/12). The 8-file option used 1.175 s locally versus 0.734 s for 16 files, with no designed negatives and unchanged ordinary evidence; this is a measured higher-recall alternative, not a general accuracy guarantee. All figures describe synthetic controls at validated checkpoints, not a population-wide accuracy estimate.

## 0.6.0-alpha.4 — 2026-12-12

- Validate evidence, detail and log destinations before visual scans; preserve create-new protection at export.
- Handle closed terminal pipes without panicking or losing requested evidence and native logs; report other output errors.
- Bound stalled visual and normalized-audio decoding with progress-based watchdogs, and apply fixed timeouts to metadata and single-frame requests.
- Restrict core FFmpeg input protocols to local files. Timeouts reject visual fingerprints rather than caching them as complete evidence.
- Reject non-Unicode native paths before creating schema-1 evidence. Reviewers reject potentially ambiguous legacy path strings and duplicate video identities.
- Extract the schema-1 reader, grouping and bounded local preview helpers into the unpublished `uncopy-review` crate, shared by both GUI applications.
- Enforce Tauri Rust formatting and strict Clippy, run desktop compatibility checks on CLI report changes, and test the actual CLI exporter against the shared reader.
- No intended matching, fingerprint cache or review schema changes. Experimental acoustic retrieval is not included in this release.

## 0.6.0-alpha.3 — 2026-12-12

- Publish `uncopy-core` and the CLI package `uncopy` on crates.io.
- Rename the Cargo package `uncopy-cli` to `uncopy` without changing the executable name or CLI commands.
- Include package-specific README and license files, a Rustdoc example and versioned core dependency.
- Add workspace archive validation and an opt-in Trusted Publishing workflow.
- No intended matching, evidence schema or cache format changes.

## 0.6.0-alpha.2 — 2026-12-12

- Integrate the Tauri/Svelte desktop reviewer, synchronized playback, comparison tools, audio audition and quality diagnostics.
- Save and restore review sessions locally; validate portable review imports across versions.
- Add opt-in high-resolution visual verification with timing, geometry, motion and descriptive corroboration hints.
- Bind verification sidecars to the exact evidence report with BLAKE3.
- Preserve all matching evidence and invariant counters on the real-library regression benchmark.

## 0.6.0-alpha.1 — 2026-12-12

- Add opt-in micro sampling for short-support excerpts.
- Preserve earlier alignment grouping, fingerprint caching, timestamp recovery and deterministic matching optimizations.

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
