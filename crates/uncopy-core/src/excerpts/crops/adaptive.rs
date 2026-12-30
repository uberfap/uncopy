//! Residual, bounded crop proposal search over a mixed four-cell lattice.
//! A sparse RGB anchor hit is never a retained alignment. Only missing
//! direct pairs are considered, and complete-view verification plus
//! independent temporal/geometric corroboration remains mandatory.
use super::*;
use std::cmp::Reverse;

const MAX_SOURCE_ANCHORS: usize = 24;
const MAX_CONSIDERED_SOURCES: usize = 64;
const MAX_CONSIDERED_TARGET_CLIPS: usize = 4096;
const MAX_TARGET_FILES: usize = 16;
const MAX_TARGET_SAMPLES: usize = 16_384;
const MAX_INDEX_MEMBERSHIPS: usize = 1_000_000;
const MAX_GEOMETRY_PROBES: usize = 96_000;
const MAX_POSTING_MEMBERSHIPS: usize = 12_000_000;
const MAX_REGION_VOTES: usize = 4096;
const MAX_SOURCE_SEEDS: usize = 64;
const MAX_GLOBAL_CANDIDATES: usize = 64;
const MAX_REFINEMENT_PROBES: usize = 64_000;
const MAX_VERIFICATION_POSITIONS: usize = 750_000;
const MAX_RETAINED: usize = 128;
// Existing refine_region visits at most 4 * (10*4) plus its initial score;
// one score uses each retained anchor. Charge the worst case in advance.
const REFINE_SCORES: usize = 1 + 4 * 10 * 4;

#[derive(Debug, Default)]
pub struct AdaptiveCropStats {
    pub sampling_hz: u32,
    pub attempted_sources: usize,
    pub considered_sources: usize,
    pub uninspected_sources: usize,
    pub considered_target_clips: usize,
    pub uninspected_target_clips: usize,
    pub truncated_matches: usize,
    pub eligible_pairs: usize,
    pub skipped_pairs: usize,
    pub index_memberships: usize,
    pub geometry_probes: usize,
    pub posting_memberships: usize,
    pub posting_visits: usize,
    pub suppressed_lookups: usize,
    pub truncated_regions: usize,
    pub skipped_seeds: usize,
    pub attempted_candidates: usize,
    pub attempted_standard_fallback: usize,
    pub standard_fallback_matches: usize,
    pub charged_fallback_setup_samples: usize,
    pub refinement_probes: usize,
    pub verification_positions: usize,
    pub rejected_motion_runs: usize,
    pub added_matches: usize,
    pub budget_limited: bool,
    /// Sparse fixed-geometry proposals cannot establish absence.
    pub unresolved: bool,
}

// Retain prior midpoint candidates first (but without an orientation
// restriction), then every valid four-cell edge combination missing from
// the old eight-cell lattice. All edges 0..24 and retained dimensions >=32
// are included; mixed zero/nonzero midpoint edges and >16 offsets are not
// special cases. Bounded search does not imply continuous coverage.
fn mixed_regions() -> Vec<VisualRegion> {
    let old = hypotheses();
    let mut result = mirrored_midpoints();
    for max_edge in [16_u8, 24] {
        for left in (0..=max_edge).step_by(4) {
            for top in (0..=max_edge).step_by(4) {
                for right in (0..=max_edge).step_by(4) {
                    for bottom in (0..=max_edge).step_by(4) {
                        if let Some(region) = region_from_edges([left, top, right, bottom])
                            && !old.contains(&region)
                            && !result.contains(&region)
                        {
                            result.push(region);
                        }
                    }
                }
            }
        }
    }
    result
}

struct SparseGrid {
    time: f64,
    grid: GridIntegral,
}

fn sparse_points(
    source: &CropSource,
    indices: &[usize],
    reader: &mut BufReader<File>,
) -> io::Result<Vec<SparseGrid>> {
    let count = indices.len().min(MAX_SOURCE_ANCHORS);
    if count < 3 {
        return Ok(Vec::new());
    }
    let mut points = Vec::with_capacity(count);
    let mut grid = [0; GRID_BYTES];
    for n in 0..count {
        let i = indices[n * (indices.len() - 1) / (count - 1)];
        read_grid(reader, i, &mut grid)?;
        points.push(SparseGrid {
            time: source.times[i],
            grid: GridIntegral::new(&grid),
        });
    }
    Ok(points)
}

#[derive(Clone, Copy)]
struct Hit {
    sparse: usize,
    target_position: usize,
    error: u32,
}

#[derive(Default)]
struct Support {
    hits: Vec<Hit>,
    error: u64,
}

struct Seed {
    region: VisualRegion,
    vote: Vote,
    support: Support,
}

impl Seed {
    fn rank(&self) -> (Reverse<usize>, u64, Vote, [u8; 4]) {
        (
            Reverse(self.support.hits.len()),
            self.support.error,
            self.vote,
            edges(self.region),
        )
    }
}

fn retain_seed(seeds: &mut Vec<Seed>, seed: Seed, stats: &mut AdaptiveCropStats) {
    // One best geometry per target/orientation/offset. A different offset
    // remains a real candidate, not an alias of the first match.
    if let Some(existing) = seeds.iter_mut().find(|s| s.vote == seed.vote) {
        if seed.rank() < existing.rank() {
            *existing = seed;
        }
        return;
    }
    if seeds.len() < MAX_SOURCE_SEEDS {
        seeds.push(seed);
        return;
    }
    stats.skipped_seeds += 1;
    stats.budget_limited = true;
    let (i, worst) = seeds
        .iter()
        .enumerate()
        .max_by_key(|(_, s)| s.rank())
        .unwrap();
    if seed.rank() < worst.rank() {
        seeds[i] = seed;
    }
}

// Exact ordinary coarse-band and RGB gates on each sparse anchor, but
// track the closest original target position for later geometry fitting.
// Precharge all four list memberships, union duplicates, cap maps. A
// budget-limited region never admits partial hypotheses.
fn anchor_votes(
    sample: &Sample,
    views: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    step: f64,
    stats: &mut AdaptiveCropStats,
) -> Option<BTreeMap<Vote, (u32, usize)>> {
    let mut voted = BTreeMap::<Vote, (u32, usize)>::new();
    if !informative(&sample.frame) {
        return Some(voted);
    }
    let blocks = Blocks::new(&sample.frame);
    for transform in VisualTransform::ALL {
        let oriented = blocks.oriented(transform);
        let mut lists = oriented.keys().map(|key| {
            let bucket = index.get(&key).map_or(&[][..], Vec::as_slice);
            if bucket.len() > MAX_POSTINGS {
                stats.suppressed_lookups += 1;
                &[][..]
            } else {
                bucket
            }
        });
        let memberships = lists.iter().map(|b| b.len()).sum::<usize>();
        if stats
            .posting_memberships
            .checked_add(memberships)
            .is_none_or(|n| n > MAX_POSTING_MEMBERSHIPS)
        {
            stats.budget_limited = true;
            return None;
        }
        stats.posting_memberships += memberships;
        let mut frame = None;
        while let Some(next) = lists.iter().filter_map(|b| b.first().copied()).min() {
            for list in &mut lists {
                if list.first() == Some(&next) {
                    *list = &list[1..];
                }
            }
            stats.posting_visits += 1;
            let (other, pos) = next;
            if oriented.lower_bound(&views[other].blocks[pos]) > MAX_DISTANCE {
                continue;
            }
            let target = views[other].samples[pos];
            let transformed = frame.get_or_insert_with(|| transform.apply(&sample.frame));
            let error = distance(transformed, &target.frame);
            if error > MAX_DISTANCE {
                continue;
            }
            let bin = ((target.time - sample.time) / step).round() as i64;
            let vote = (other, transform, bin);
            if voted.len() == MAX_REGION_VOTES && !voted.contains_key(&vote) {
                return None;
            }
            voted
                .entry(vote)
                .and_modify(|v| *v = (*v).min((error, pos)))
                .or_insert((error, pos));
        }
    }
    Some(voted)
}

fn propose(
    points: &[SparseGrid],
    views: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    step: f64,
    stats: &mut AdaptiveCropStats,
) -> Vec<Seed> {
    let mut seeds = Vec::new();
    for region in mixed_regions() {
        let mut support = BTreeMap::<Vote, Support>::new();
        let mut complete = true;
        for (i, p) in points.iter().enumerate() {
            if stats.geometry_probes == MAX_GEOMETRY_PROBES {
                stats.budget_limited = true;
                complete = false;
                break;
            }
            stats.geometry_probes += 1;
            let sample = Sample {
                time: p.time,
                frame: p.grid.thumbnail(region),
            };
            let Some(votes) = anchor_votes(&sample, views, index, step, stats) else {
                complete = false;
                break;
            };
            for (vote, (error, pos)) in votes {
                if support.len() == MAX_REGION_VOTES && !support.contains_key(&vote) {
                    complete = false;
                    break;
                }
                let s = support.entry(vote).or_default();
                s.error += u64::from(error);
                s.hits.push(Hit {
                    sparse: i,
                    target_position: pos,
                    error,
                });
            }
            if !complete {
                break;
            }
        }
        if !complete {
            stats.truncated_regions += 1;
            stats.budget_limited = true;
            if stats.geometry_probes == MAX_GEOMETRY_PROBES
                || stats.posting_memberships
                    >= MAX_POSTING_MEMBERSHIPS.saturating_sub(4 * MAX_POSTINGS)
            {
                break;
            }
            continue;
        }
        for (vote, support) in support {
            if support.hits.len() < 3 {
                continue;
            }
            let first = points[support.hits[0].sparse].time;
            let last = points[support.hits.last().unwrap().sparse].time;
            if last - first < 0.5 {
                continue;
            }
            retain_seed(
                &mut seeds,
                Seed {
                    region,
                    vote,
                    support,
                },
                stats,
            );
        }
    }
    seeds.sort_by_key(Seed::rank);
    seeds
}

fn verification_charge(
    source: &CropSource,
    indices: &[usize],
    target: &ClipView<'_>,
    offset: f64,
    step: f64,
) -> Option<usize> {
    // Full region materialization and repeated full-view guard/independent
    // corroboration traversals, plus every actual candidate timestamp window.
    let mut charge = indices.len().checked_mul(5)?;
    for &i in indices {
        let t = source.times[i] + offset;
        let lo = target.samples.partition_point(|s| s.time < t - step);
        let hi = target.samples.partition_point(|s| s.time <= t + step);
        charge = charge.checked_add(hi.saturating_sub(lo))?;
    }
    Some(charge)
}

struct VerifyInputs<'a, 'b> {
    hz: u32,
    indices: &'a [usize],
    full: &'a ClipView<'b>,
    views: &'a [ClipView<'b>],
}

struct SeedVerifier<'a, 'b> {
    source: &'a CropSource,
    reader: &'a mut BufReader<File>,
    points: &'a [SparseGrid],
    primary: VerifyInputs<'a, 'b>,
    fallback: Option<VerifyInputs<'a, 'b>>,
}

#[derive(Clone, Copy)]
struct FittedSeed {
    region: VisualRegion,
    transform: VisualTransform,
    offset: f64,
    count: usize,
    other: usize,
}

fn charge_verification(
    source: &CropSource,
    inputs: &VerifyInputs<'_, '_>,
    other: usize,
    offset: f64,
    stats: &mut AdaptiveCropStats,
) -> bool {
    let indices = inputs.indices;
    if stats.attempted_candidates == MAX_GLOBAL_CANDIDATES
        || indices
            .len()
            .checked_mul(5)
            .and_then(|n| stats.verification_positions.checked_add(n))
            .is_none_or(|n| n > MAX_VERIFICATION_POSITIONS)
    {
        stats.budget_limited = true;
        stats.skipped_seeds += 1;
        return false;
    }
    let step = 1.0 / f64::from(inputs.hz);
    let Some(charge) = verification_charge(source, indices, &inputs.views[other], offset, step)
    else {
        stats.budget_limited = true;
        stats.skipped_seeds += 1;
        return false;
    };
    if stats
        .verification_positions
        .checked_add(charge)
        .is_none_or(|n| n > MAX_VERIFICATION_POSITIONS)
    {
        stats.budget_limited = true;
        stats.skipped_seeds += 1;
        return false;
    }
    stats.attempted_candidates += 1;
    stats.verification_positions += charge;
    true
}

fn verify_geometry(
    source: &CropSource,
    reader: &mut BufReader<File>,
    inputs: &VerifyInputs<'_, '_>,
    fit: FittedSeed,
    stats: &mut AdaptiveCropStats,
) -> io::Result<Vec<IntervalMatch>> {
    let target = &inputs.views[fit.other];
    let clip = region_clip(source, reader, inputs.indices, fit.region)?;
    let left = ClipView::new(&clip, inputs.hz, inputs.hz);
    let rejected = std::cell::Cell::new(0);
    let matches = verify_mode(
        &left,
        target,
        fit.transform,
        fit.offset,
        inputs.hz,
        VerifyMode::Replay(&rejected),
    );
    stats.rejected_motion_runs += rejected.get();
    Ok(matches
        .into_iter()
        .filter(|m| {
            m.aligned_positions.len() >= 2 * fit.count
                && small::corroborated_adaptive(m, &left, inputs.full, target)
        })
        .collect())
}

impl SeedVerifier<'_, '_> {
    fn verify(
        &mut self,
        seed: Seed,
        stats: &mut AdaptiveCropStats,
    ) -> io::Result<Vec<IntervalMatch>> {
        let (other, transform, bin) = seed.vote;
        let offset = bin as f64 / f64::from(self.primary.hz);
        let count = seed.support.hits.len().min(6);
        let fit_charge = count * REFINE_SCORES;
        if stats
            .refinement_probes
            .checked_add(fit_charge)
            .is_none_or(|n| n > MAX_REFINEMENT_PROBES)
        {
            stats.budget_limited = true;
            stats.skipped_seeds += 1;
            return Ok(Vec::new());
        }
        if !charge_verification(self.source, &self.primary, other, offset, stats) {
            return Ok(Vec::new());
        }
        stats.refinement_probes += fit_charge;
        let target = &self.primary.views[other];
        let anchors: Vec<_> = (0..count)
            .map(|i| {
                let hit = seed.support.hits[i * (seed.support.hits.len() - 1) / (count - 1)];
                debug_assert!(hit.error <= MAX_DISTANCE);
                Anchor {
                    source: self.points[hit.sparse].grid.clone(),
                    target: target.samples[hit.target_position].frame,
                }
            })
            .collect();
        let fit = FittedSeed {
            region: refine_region(seed.region, transform, &anchors),
            transform,
            offset,
            count,
            other,
        };
        let mut matches = verify_geometry(self.source, self.reader, &self.primary, fit, stats)?;
        // If a dense cadence introduces phase-sensitive residuals, retry the
        // same fixed geometry and nominal time map on the already-decoded
        // ordinary cadence. Do not dilute either motion/residual gate; admit
        // this extra verification only out of the existing global budget.
        if matches.is_empty()
            && let Some(fallback) = &self.fallback
            && charge_verification(self.source, fallback, other, offset, stats)
        {
            stats.attempted_standard_fallback += 1;
            matches = verify_geometry(self.source, self.reader, fallback, fit, stats)?;
            stats.standard_fallback_matches += matches.len();
        }
        Ok(matches)
    }
}

pub(super) fn search(
    sources: &[CropSource],
    clips: &[Clip],
    decoded_hz: u32,
    report: &mut ExcerptReport,
    stage: &Stage<'_>,
) -> AdaptiveCropStats {
    let existing: HashSet<_> = report
        .matches
        .iter()
        .map(|m| {
            let (a, b) = (m.left.as_path(), m.right.as_path());
            (a.min(b), a.max(b))
        })
        .collect();
    let mut stats = AdaptiveCropStats {
        sampling_hz: decoded_hz.min(DENSE_HZ),
        ..Default::default()
    };
    let mut additional = Vec::new();
    // Build the full-source lookup once, not a linear search for each source.
    let full_clips: HashMap<_, _> = clips
        .iter()
        .filter(|c| c.region.is_full_frame() && !report.partial_videos.contains_key(&c.path))
        .map(|c| (c.path.as_path(), c))
        .collect();
    for source in sources {
        stage.start(&source.path);
        if stats.considered_sources == MAX_CONSIDERED_SOURCES
            || stats.considered_target_clips == MAX_CONSIDERED_TARGET_CLIPS
            || stats.geometry_probes == MAX_GEOMETRY_PROBES
            || stats.posting_memberships == MAX_POSTING_MEMBERSHIPS
            || stats.attempted_candidates == MAX_GLOBAL_CANDIDATES
            || additional.len() == MAX_RETAINED
        {
            stats.uninspected_sources += 1;
            stats.budget_limited = true;
            stats.unresolved = true;
            stage.complete(&source.path);
            continue;
        }
        stats.considered_sources += 1;
        let Some(full) = full_clips.get(source.path.as_path()) else {
            stage.complete(&source.path);
            continue;
        };
        let result = search_source_missing(
            source,
            full,
            clips,
            decoded_hz,
            &existing,
            &report.partial_videos,
            &mut stats,
        );
        match result {
            Ok(mut matches) => {
                let remaining = MAX_RETAINED - additional.len();
                if matches.len() > remaining {
                    stats.truncated_matches += matches.len() - remaining;
                    stats.budget_limited = true;
                    matches.truncate(remaining);
                }
                additional.extend(matches);
            }
            Err(error) => report.issues.push(ScanIssue {
                path: source.path.clone(),
                error,
            }),
        }
        stage.complete(&source.path);
    }
    // Report caps through the existing incomplete candidate-group counter as
    // well as separate adaptive work telemetry; no missing-match claim.
    report.suppressed_lookups = report
        .suppressed_lookups
        .saturating_add(stats.suppressed_lookups);
    let limited = stats
        .skipped_pairs
        .saturating_add(stats.skipped_seeds)
        .saturating_add(stats.truncated_regions)
        .saturating_add(stats.uninspected_sources)
        .saturating_add(stats.uninspected_target_clips)
        .saturating_add(stats.truncated_matches);
    report.suppressed_rate_groups = report.suppressed_rate_groups.saturating_add(limited);
    let additional = coalesce(additional);
    stats.added_matches = additional.len();
    report.matches.extend(additional);
    stats
}

fn search_source_missing(
    source: &CropSource,
    full: &Clip,
    clips: &[Clip],
    decoded_hz: u32,
    existing: &HashSet<(&Path, &Path)>,
    incomplete: &BTreeMap<PathBuf, PartialDecode>,
    stats: &mut AdaptiveCropStats,
) -> io::Result<Vec<IntervalMatch>> {
    // Reuse the requested decoded cadence, including odd eighth-second
    // offsets. Downsampling a dense spool here loses genuine phase evidence.
    let hz = decoded_hz.min(DENSE_HZ);
    let minimum = (2 * hz) as usize;
    if source.times.len() < minimum {
        return Ok(Vec::new());
    }
    // Limit source views and selected-index construction before allocation.
    let oversized_source = source.times.len() > MAX_VERIFICATION_POSITIONS / 5
        || full.samples.len() > MAX_VERIFICATION_POSITIONS / 5;
    let mut targets = Vec::new();
    let mut target_clips = Vec::new();
    let mut samples = 0_usize;
    for (i, clip) in clips.iter().enumerate() {
        if stats.considered_target_clips == MAX_CONSIDERED_TARGET_CLIPS {
            stats.uninspected_target_clips += clips.len() - i;
            stats.budget_limited = true;
            stats.unresolved = true;
            break;
        }
        stats.considered_target_clips += 1;
        if !clip.region.is_full_frame()
            || clip.path == source.path
            || incomplete.contains_key(&clip.path)
        {
            continue;
        }
        let (a, b) = (source.path.as_path(), clip.path.as_path());
        if existing.contains(&(a.min(b), a.max(b))) {
            continue;
        }
        stats.eligible_pairs += 1;
        stats.unresolved = true;
        // Raw decoded count is a conservative admission bound; allocate
        // only after checking it, even when selecting a lower cadence.
        if oversized_source
            || clip.samples.len() < minimum
            || targets.len() == MAX_TARGET_FILES
            || samples
                .checked_add(clip.samples.len())
                .is_none_or(|n| n > MAX_TARGET_SAMPLES)
            || stats.geometry_probes == MAX_GEOMETRY_PROBES
            || stats.posting_memberships >= MAX_POSTING_MEMBERSHIPS
            || stats.attempted_candidates == MAX_GLOBAL_CANDIDATES
        {
            stats.skipped_pairs += 1;
            stats.budget_limited = true;
            continue;
        }
        let view = ClipView::new(clip, hz, decoded_hz);
        if view.samples.len() < minimum {
            continue;
        }
        samples += view.samples.len();
        targets.push(view);
        target_clips.push(clip);
    }
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    let indices = selected_indices(&source.times, hz);
    if indices.len() < minimum {
        return Ok(Vec::new());
    }
    let charge = samples * 4;
    if stats
        .index_memberships
        .checked_add(charge)
        .is_none_or(|n| n > MAX_INDEX_MEMBERSHIPS)
    {
        stats.skipped_pairs += targets.len();
        stats.budget_limited = true;
        return Ok(Vec::new());
    }
    stats.index_memberships += charge;
    stats.attempted_sources += 1;
    let index = build_index(&targets);
    let mut reader = BufReader::new(File::open(&source.raw)?);
    let points = sparse_points(source, &indices, &mut reader)?;
    let step = 1.0 / f64::from(hz);
    let seeds = propose(&points, &targets, &index, step, stats);
    if seeds.is_empty() {
        return Ok(Vec::new());
    }
    let full_clip = full;
    let full = ClipView::new(full_clip, hz, decoded_hz);
    let mut fallback_indices = Vec::new();
    let mut fallback_full = None;
    let mut fallback_targets = Vec::new();
    if hz == DENSE_HZ {
        let charge = full_clip.samples.len().saturating_add(samples);
        if stats
            .verification_positions
            .checked_add(charge)
            .is_some_and(|n| n <= MAX_VERIFICATION_POSITIONS)
        {
            stats.verification_positions += charge;
            stats.charged_fallback_setup_samples += charge;
            fallback_indices = selected_indices(&source.times, STANDARD_HZ);
            fallback_full = Some(ClipView::new(full_clip, STANDARD_HZ, decoded_hz));
            fallback_targets = target_clips
                .iter()
                .map(|c| ClipView::new(c, STANDARD_HZ, decoded_hz))
                .collect();
        } else {
            stats.budget_limited = true;
            stats.skipped_seeds += 1;
        }
    }
    let fallback = fallback_full.as_ref().map(|full| VerifyInputs {
        hz: STANDARD_HZ,
        indices: &fallback_indices,
        full,
        views: &fallback_targets,
    });
    let mut verifier = SeedVerifier {
        source,
        reader: &mut reader,
        points: &points,
        primary: VerifyInputs {
            hz,
            indices: &indices,
            full: &full,
            views: &targets,
        },
        fallback,
    };
    let mut matches = Vec::new();
    for seed in seeds {
        matches.extend(verifier.verify(seed, stats)?);
        if matches.len() >= MAX_RETAINED {
            stats.truncated_matches += matches.len() - MAX_RETAINED;
            matches.truncate(MAX_RETAINED);
            stats.budget_limited = true;
            break;
        }
    }
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clip(path: &str, samples: Vec<Sample>) -> Clip {
        Clip {
            path: PathBuf::from(path),
            duration: 10.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples,
        }
    }

    fn empty_source(path: PathBuf) -> CropSource {
        CropSource {
            path,
            duration: 10.0,
            times: Vec::new(),
            raw: tempfile::NamedTempFile::new().unwrap().into_temp_path(),
            inset: None,
        }
    }

    #[test]
    fn admission_bounds_source_count_and_uninspected_target_entries() {
        let sources: Vec<_> = (0..MAX_CONSIDERED_SOURCES + 1)
            .map(|i| empty_source(PathBuf::from(format!("source{i}"))))
            .collect();
        let mut report = ExcerptReport::default();
        let stats = search(
            &sources,
            &[],
            STANDARD_HZ,
            &mut report,
            &Stage::new("test", sources.len(), None),
        );
        assert_eq!(stats.considered_sources, MAX_CONSIDERED_SOURCES);
        assert_eq!(stats.uninspected_sources, 1);
        assert!(stats.budget_limited && stats.unresolved);
        assert_eq!(report.suppressed_rate_groups, 1);
        let mut source = empty_source(PathBuf::from("source"));
        source.times = (0..8).map(|i| i as f64 / 4.0).collect();
        let clips: Vec<_> = (0..MAX_CONSIDERED_TARGET_CLIPS + 2)
            .map(|i| clip(&format!("target{i}"), vec![]))
            .collect();
        let full = clip("source", vec![]);
        let mut stats = AdaptiveCropStats::default();
        assert!(
            search_source_missing(
                &source,
                &full,
                &clips,
                STANDARD_HZ,
                &HashSet::new(),
                &BTreeMap::new(),
                &mut stats
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(stats.considered_target_clips, MAX_CONSIDERED_TARGET_CLIPS);
        assert_eq!(stats.uninspected_target_clips, 2);
        assert_eq!(stats.index_memberships, 0);
        assert!(stats.budget_limited && stats.unresolved);
    }

    #[test]
    fn votes_precharge_and_deduplicate_memberships_before_distance() {
        let frame = std::array::from_fn(|i| {
            if (i / 3 / 16 + i / 3 % 16) % 2 == 0 {
                180
            } else {
                54
            }
        });
        let source = Sample { time: 0.0, frame };
        let target = clip("target", vec![Sample { time: 0.0, frame }]);
        let views = [ClipView::new(&target, STANDARD_HZ, STANDARD_HZ)];
        let index = build_index(&views);
        let mut stats = AdaptiveCropStats::default();
        let votes = anchor_votes(&source, &views, &index, 0.25, &mut stats).unwrap();
        assert_eq!(votes.get(&(0, VisualTransform::Identity, 0)), Some(&(0, 0)));
        assert!(stats.posting_memberships > stats.posting_visits);
        let mut stats = AdaptiveCropStats {
            posting_memberships: MAX_POSTING_MEMBERSHIPS,
            ..Default::default()
        };
        assert!(anchor_votes(&source, &views, &index, 0.25, &mut stats).is_none());
        assert_eq!(stats.posting_memberships, MAX_POSTING_MEMBERSHIPS);
        assert_eq!(stats.posting_visits, 0);
        assert!(stats.budget_limited);
    }

    #[test]
    fn bounded_seed_ledger_retains_distinct_offsets_and_best_geometry() {
        fn seed(bin: i64, error: u64) -> Seed {
            Seed {
                region: region_from_edges([4, 12, 12, 4]).unwrap(),
                vote: (0, VisualTransform::Identity, bin),
                support: Support {
                    hits: vec![Hit {
                        sparse: 0,
                        target_position: 0,
                        error: 0,
                    }],
                    error,
                },
            }
        }
        let mut stats = AdaptiveCropStats::default();
        let mut seeds = Vec::new();
        for i in 0..MAX_SOURCE_SEEDS + 10 {
            retain_seed(&mut seeds, seed(i as i64, i as u64 + 1), &mut stats);
        }
        retain_seed(&mut seeds, seed(0, 0), &mut stats);
        retain_seed(&mut seeds, seed(999, 0), &mut stats);
        assert_eq!(seeds.len(), MAX_SOURCE_SEEDS);
        assert_eq!(stats.skipped_seeds, 11);
        assert!(stats.budget_limited);
        assert!(seeds.iter().any(|s| s.vote.2 == 0 && s.support.error == 0));
        assert!(seeds.iter().any(|s| s.vote.2 == 999));
        assert_eq!(
            seeds.iter().map(|s| s.vote.2).collect::<HashSet<_>>().len(),
            MAX_SOURCE_SEEDS
        );
    }

    #[test]
    fn mixed_lattice_covers_all_valid_new_rectangles_without_legacy_duplicates() {
        let rows = mixed_regions();
        assert_eq!(rows.len(), 1440);
        let old = hypotheses();
        assert!(rows.iter().all(|r| !old.contains(r)));
        for l in (0..=24).step_by(4) {
            for t in (0..=24).step_by(4) {
                for r in (0..=24).step_by(4) {
                    for b in (0..=24).step_by(4) {
                        if let Some(region) = region_from_edges([l, t, r, b]) {
                            assert_eq!(
                                rows.iter().filter(|&&other| other == region).count(),
                                usize::from(!old.contains(&region))
                            );
                        }
                    }
                }
            }
        }
        assert!(rows.contains(&region_from_edges([4, 12, 12, 4]).unwrap()));
        assert!(rows.contains(&region_from_edges([0, 4, 20, 8]).unwrap()));
    }
}
