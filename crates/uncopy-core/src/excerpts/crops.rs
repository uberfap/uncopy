//! Opt-in, bounded crop retrieval against the library's full-frame index.
use super::*;
use crate::spatial::{GRID, GridFrame, GridIntegral};
use std::fs::File;

mod adaptive;
pub use adaptive::AdaptiveCropStats;
mod oriented_rate;

pub(super) fn search_adaptive(
    sources: &[CropSource],
    clips: &[Clip],
    decoded_hz: u32,
    report: &mut ExcerptReport,
    stage: &Stage<'_>,
) -> AdaptiveCropStats {
    adaptive::search(sources, clips, decoded_hz, report, stage)
}
mod small;

pub(super) struct CropSource {
    pub(super) path: PathBuf,
    pub(super) duration: f64,
    pub(super) times: Vec<f64>,
    pub(super) raw: tempfile::TempPath,
    pub(super) inset: Option<Clip>,
}

// Chroma bleed can make the strict detector stop one or two grid cells
// before the actual picture. Keep the original geometry. A second target
// is eligible only inside an already established pair of black bars.
pub(super) struct Fringe {
    rows: [usize; GRID],
    cols: [usize; GRID],
    frames: usize,
}

impl Fringe {
    pub(super) fn new() -> Self {
        Self {
            rows: [0; GRID],
            cols: [0; GRID],
            frames: 0,
        }
    }

    pub(super) fn observe(&mut self, frame: &GridFrame) {
        self.frames += 1;
        for (i, pixel) in frame.as_chunks::<3>().0.iter().enumerate() {
            let peak = *pixel.iter().max().unwrap();
            if peak <= 24 {
                continue;
            }
            // One bright outlier vetoes the line. Mild outliers must be
            // sparse across the full sequence, not merely dark on average.
            let weight = if peak > 40 { usize::MAX } else { 1 };
            let row = &mut self.rows[i / GRID];
            let col = &mut self.cols[i % GRID];
            *row = row.saturating_add(weight);
            *col = col.saturating_add(weight);
        }
    }

    pub(super) fn inset(&self, strict: VisualRegion) -> Option<VisualRegion> {
        let extend = |lines: &[usize; GRID], depth: u8, reverse: bool| {
            if depth == 0 {
                return 0;
            }
            let mut n = usize::from(depth);
            while n < usize::from(depth) + 2 && n < 24 {
                let i = if reverse { GRID - 1 - n } else { n };
                if lines[i] > self.frames {
                    break;
                }
                n += 1;
            }
            n as u8
        };
        let [l, t, r, b] = edges(strict);
        let e = [
            extend(&self.cols, l, false),
            extend(&self.rows, t, false),
            extend(&self.cols, r, true),
            extend(&self.rows, b, true),
        ];
        if e[0].abs_diff(e[2]) > 2 || e[1].abs_diff(e[3]) > 2 {
            return None;
        }
        region_from_edges(e).filter(|r| *r != strict)
    }
}

fn region_from_edges([left, top, right, bottom]: [u8; 4]) -> Option<VisualRegion> {
    let size = GRID as u8;
    if [left, top, right, bottom].iter().any(|&v| v > 24)
        || left + right > size / 2
        || top + bottom > size / 2
    {
        return None;
    }
    let region = VisualRegion {
        x: left,
        y: top,
        width: size - left - right,
        height: size - top - bottom,
    };
    (!region.is_full_frame()).then_some(region)
}

fn edges(region: VisualRegion) -> [u8; 4] {
    [
        region.x,
        region.y,
        GRID as u8 - region.x - region.width,
        GRID as u8 - region.y - region.height,
    ]
}

fn hypotheses() -> Vec<VisualRegion> {
    let mut regions = Vec::new();
    for left in [0, 8, 16] {
        for top in [0, 8, 16] {
            for right in [0, 8, 16] {
                for bottom in [0, 8, 16] {
                    regions.extend(region_from_edges([left, top, right, bottom]));
                }
            }
        }
    }
    regions
}

// The ordinary 8-cell lattice misses offsets near 4 and 12 cells.
fn mirrored_midpoints() -> Vec<VisualRegion> {
    let mut regions = Vec::new();
    for left in [4, 12] {
        for top in [4, 12] {
            for right in [4, 12] {
                for bottom in [4, 12] {
                    regions.extend(region_from_edges([left, top, right, bottom]));
                }
            }
        }
    }
    regions
}

#[derive(Clone, Copy)]
enum CropSearch {
    Ordinary { rates: bool },
    MirroredMidpoints,
    RateMidpoints,
    MixedRateMidpoints { query_fast: bool },
}

const MAX_MIDPOINT_SOURCES: usize = 32;
const MAX_MIDPOINT_SECONDS: f64 = 32.0;

fn selected_indices(times: &[f64], hz: u32) -> Vec<usize> {
    let mut last_bucket = -1.0;
    times
        .iter()
        .enumerate()
        .filter_map(|(i, &time)| {
            let bucket = (time * f64::from(hz)).floor();
            if bucket <= last_bucket {
                return None;
            }
            last_bucket = bucket;
            Some(i)
        })
        .collect()
}

fn read_grid(reader: &mut BufReader<File>, i: usize, grid: &mut GridFrame) -> io::Result<()> {
    reader.seek(SeekFrom::Start(i as u64 * GRID_BYTES as u64))?;
    reader.read_exact(grid)
}

fn region_clip(
    source: &CropSource,
    reader: &mut BufReader<File>,
    indices: &[usize],
    region: VisualRegion,
) -> io::Result<Clip> {
    let mut grid = [0; GRID_BYTES];
    let mut samples = Vec::with_capacity(indices.len());
    for &i in indices {
        read_grid(reader, i, &mut grid)?;
        samples.push(Sample {
            time: source.times[i],
            frame: thumbnail(&grid, region),
        });
    }
    Ok(Clip {
        path: source.path.clone(),
        duration: source.duration,
        region,
        is_crop: true,
        samples,
    })
}

pub(super) fn search(
    sources: &[CropSource],
    clips: &[Clip],
    hz: u32,
    decoded_hz: u32,
    search_rates: bool,
    report: &mut ExcerptReport,
    stage: &Stage<'_>,
) -> Vec<IntervalMatch> {
    let mut additional = Vec::new();
    let views: Vec<_> = clips
        .iter()
        .filter(|clip| clip.region.is_full_frame())
        .map(|clip| ClipView::new(clip, hz, decoded_hz))
        .collect();
    // Keep the full-frame index independent: adding border variants to it
    // could suppress previously usable bands through the posting cap.
    let borders: Vec<_> = clips
        .iter()
        .filter(|clip| !clip.region.is_full_frame())
        .map(|clip| ClipView::new(clip, hz, decoded_hz))
        .collect();
    if views.len() < 2 {
        return additional;
    }
    let index = build_index(&views);
    let border_index = build_index(&borders);
    let border_regions = regions(&borders);
    let full_regions = hypotheses();
    // Separate postings keep the extra targets from suppressing either
    // existing index. Only try the bounded measured geometries here.
    let inset_views: Vec<_> = sources
        .iter()
        .filter_map(|s| s.inset.as_ref())
        .map(|clip| ClipView::new(clip, hz, decoded_hz))
        .collect();
    let inset_index = build_index(&inset_views);
    let inset_regions = border_hypotheses(&inset_views);
    let small_enabled = views.iter().any(|v| small::short(v, hz));
    for source in sources {
        stage.start(&source.path);
        for (targets, postings, candidates) in [
            (&views, &index, &full_regions),
            (&borders, &border_index, &border_regions),
            (&inset_views, &inset_index, &inset_regions),
        ] {
            if candidates.is_empty() || !targets.iter().any(|clip| clip.path != source.path) {
                continue;
            }
            match search_source(
                source,
                targets,
                postings,
                hz,
                candidates,
                CropSearch::Ordinary {
                    rates: search_rates,
                },
                report,
            ) {
                Ok(matches) => report.matches.extend(matches),
                Err(error) => report.issues.push(ScanIssue {
                    path: source.path.clone(),
                    error,
                }),
            }
        }
        if small_enabled {
            match small::search(source, hz, &views, &index, report) {
                Ok(matches) => additional.extend(matches),
                Err(error) => report.issues.push(ScanIssue {
                    path: source.path.clone(),
                    error,
                }),
            }
        }
        stage.complete(&source.path);
    }
    // Keep bounded new proposals out of the ordinary and rate-search
    // budgets. The combined result is appended only for previously missed pairs.
    let midpoints = mirrored_midpoints();
    for source in sources
        .iter()
        .filter(|s| s.duration <= MAX_MIDPOINT_SECONDS)
        .take(MAX_MIDPOINT_SOURCES)
    {
        if !views.iter().any(|target| midpoint_target(source, target)) {
            continue;
        }
        match search_source(
            source,
            &views,
            &index,
            hz,
            &midpoints,
            CropSearch::MirroredMidpoints,
            report,
        ) {
            Ok(matches) => additional.extend(matches),
            Err(error) => report.issues.push(ScanIssue {
                path: source.path.clone(),
                error,
            }),
        }
    }
    if search_rates {
        // Restrict the compound fallback to short, nearly full-length identity
        // matches. Search a separate bounded index so new votes cannot displace
        // ordinary crop-rate evidence.
        for source in sources
            .iter()
            .filter(|s| s.duration <= MAX_MIDPOINT_SECONDS)
            .take(MAX_MIDPOINT_SOURCES)
        {
            let targets: Vec<_> = clips
                .iter()
                .filter(|clip| {
                    clip.region.is_full_frame()
                        && clip.path != source.path
                        && rate_midpoint_target(source.duration, clip.duration)
                })
                .take(MAX_MIDPOINT_SOURCES)
                .map(|clip| ClipView::new(clip, hz, decoded_hz))
                .collect();
            if targets.is_empty() {
                continue;
            }
            let mut probe = ExcerptReport::default();
            let result = search_source(
                source,
                &targets,
                &build_index(&targets),
                hz,
                &midpoints,
                CropSearch::RateMidpoints,
                &mut probe,
            );
            report.suppressed_lookups += probe.suppressed_lookups;
            report.suppressed_rate_groups += probe.suppressed_rate_groups;
            match result {
                Ok(_) => {
                    additional.extend(probe.matches.into_iter().filter(rate_midpoint_supported))
                }
                Err(error) => report.issues.push(ScanIssue {
                    path: source.path.clone(),
                    error,
                }),
            }
        }
    }
    additional
}

// This is an independent pass, after both legacy crop cadences have had
// the chance to find the pair. It only uses the grid files already decoded.
pub(super) fn search_fractional(
    sources: &[CropSource],
    clips: &[Clip],
    report: &mut ExcerptReport,
) {
    let existing: HashSet<_> = report
        .matches
        .iter()
        .map(|m| {
            let (a, b) = (m.left.as_path(), m.right.as_path());
            (a.min(b), a.max(b))
        })
        .collect();
    let regions = mirrored_midpoints();
    let mut additional = Vec::new();
    for source in sources
        .iter()
        .filter(|s| (4.0..=MAX_MIDPOINT_SECONDS).contains(&s.duration))
        .take(MAX_MIDPOINT_SOURCES)
    {
        for query_fast in [true, false] {
            let targets: Vec<_> = clips
                .iter()
                .filter(|clip| {
                    let (a, b) = (source.path.as_path(), clip.path.as_path());
                    let ratio = if query_fast {
                        clip.duration / source.duration
                    } else {
                        source.duration / clip.duration
                    };
                    a != b
                        && !existing.contains(&(a.min(b), a.max(b)))
                        && clip.region.is_full_frame()
                        && (4.0..=MAX_MIDPOINT_SECONDS).contains(&clip.duration)
                        && (1.3..=1.8).contains(&ratio)
                })
                .take(MAX_MIDPOINT_SOURCES)
                .map(|clip| {
                    ClipView::new(
                        clip,
                        if query_fast { DENSE_HZ } else { STANDARD_HZ },
                        DENSE_HZ,
                    )
                })
                .collect();
            if targets.is_empty() {
                continue;
            }
            let mut probe = ExcerptReport::default();
            let result = search_source(
                source,
                &targets,
                &build_index(&targets),
                DENSE_HZ,
                &regions,
                CropSearch::MixedRateMidpoints { query_fast },
                &mut probe,
            );
            report.suppressed_lookups += probe.suppressed_lookups;
            report.suppressed_rate_groups += probe.suppressed_rate_groups;
            match result {
                Ok(_) => {
                    additional.extend(probe.matches.into_iter().filter(rate_midpoint_supported))
                }
                Err(error) => report.issues.push(ScanIssue {
                    path: source.path.clone(),
                    error,
                }),
            }
        }
    }
    append_missing(&mut report.matches, additional);
    oriented_rate::search(sources, clips, report);
}

fn rate_midpoint_target(a: f64, b: f64) -> bool {
    a.max(b) <= MAX_MIDPOINT_SECONDS
        && a.min(b) >= 4.0
        && (1.15..=2.08).contains(&(a.max(b) / a.min(b)))
}

fn rate_midpoint_supported(m: &IntervalMatch) -> bool {
    m.transform == VisualTransform::Identity && clean_rate_coverage(m)
}

fn clean_rate_coverage(m: &IntervalMatch) -> bool {
    m.left_interval.coverage >= 0.9
        && m.right_interval.coverage >= 0.9
        && m.mean_rgb_error <= 4.0
        && m.motion.mean_change >= 4.0
        && m.motion.relative_error.is_some_and(|e| e <= 0.10)
        && m.max_time_residual_seconds() <= 0.125
}

fn midpoint_target(source: &CropSource, target: &ClipView<'_>) -> bool {
    source.path != target.path
        && target.duration <= MAX_MIDPOINT_SECONDS
        && source.duration.min(target.duration) >= 0.9 * source.duration.max(target.duration)
}

// Wait for both ordinary crop passes, including rate hypotheses. A new
// geometry cannot displace or re-rank evidence for an already found pair.
pub(super) fn append_missing(matches: &mut Vec<IntervalMatch>, mut additional: Vec<IntervalMatch>) {
    if additional.is_empty() {
        return;
    }
    fn pair(m: &IntervalMatch) -> (&Path, &Path) {
        let (a, b) = (m.left.as_path(), m.right.as_path());
        (a.min(b), a.max(b))
    }
    let existing: HashSet<_> = matches.iter().map(pair).collect();
    additional.retain(|m| !existing.contains(&pair(m)));
    matches.extend(additional);
}

// Try measured padding geometry before coarse hypotheses. Inset/expand
// each dimension by two grid cells to tolerate border-analysis uncertainty.
// Keep this independent of the full-frame pass and bound the extra work.
fn border_hypotheses(views: &[ClipView<'_>]) -> Vec<VisualRegion> {
    let mut measured = Vec::new();
    for view in views {
        let [l, t, r, b] = edges(view.region);
        for e in [
            [l, t, r, b],
            [b, l, t, r],
            [r, b, l, t],
            [t, r, b, l],
            [r, t, l, b],
            [l, b, r, t],
            [t, l, b, r],
            [b, r, t, l],
        ] {
            if let Some(region) = region_from_edges(e)
                && !measured.contains(&region)
                && measured.len() < 32
            {
                measured.push(region);
            }
        }
    }
    let mut result = measured.clone();
    for region in measured {
        let e = edges(region);
        for (x, y) in [(-2_i16, 0), (2, 0), (0, -2), (0, 2), (-2, -2), (2, 2)] {
            if result.len() >= 32 {
                return result;
            }
            let candidate = [
                i16::from(e[0]) + x,
                i16::from(e[1]) + y,
                i16::from(e[2]) + x,
                i16::from(e[3]) + y,
            ];
            if let [Ok(l), Ok(t), Ok(r), Ok(b)] = candidate.map(u8::try_from)
                && let Some(region) = region_from_edges([l, t, r, b])
                && !result.contains(&region)
            {
                result.push(region);
            }
        }
    }
    result
}

fn regions(views: &[ClipView<'_>]) -> Vec<VisualRegion> {
    let mut regions = border_hypotheses(views);
    for region in hypotheses() {
        if !regions.contains(&region) {
            regions.push(region);
        }
    }
    regions
}

fn build_index(views: &[ClipView<'_>]) -> HashMap<u16, Vec<Posting>> {
    let mut index: HashMap<u16, Vec<Posting>> = HashMap::new();
    for (other, clip) in views.iter().enumerate() {
        for (pos, sample) in clip.samples.iter().enumerate() {
            if informative(&sample.frame) {
                for key in keys(&sample.frame) {
                    let bucket = index.entry(key).or_default();
                    if bucket.len() <= MAX_POSTINGS {
                        bucket.push((other, pos));
                    }
                }
            }
        }
    }
    index
}

// A speed change distributes votes across offsets instead of one peak.
// Rank geometry by support outside the strongest offset for the SAME target
// and orientation. Votes nominate queries only; they never establish a match.
const MAX_RATE_REGIONS: usize = 4;

#[derive(Default, Clone, Copy)]
struct Support {
    fixed: usize,
    strong: usize,
}

fn rate_regions(hz: u32, votes: &[BTreeMap<Vote, Support>], suppressed: &mut usize) -> Vec<usize> {
    let mut ranked = Vec::new();
    for (i, map) in votes.iter().enumerate() {
        let mut best = 0;
        let mut last = None;
        let (mut sum, mut peak, mut bins) = (0, 0, 0);
        for (&(target, transform, _), support) in map {
            let n = support.strong;
            if n == 0 {
                continue;
            }
            if last != Some((target, transform)) {
                last = Some((target, transform));
                sum = 0;
                peak = 0;
                bins = 0;
            }
            sum += n;
            peak = peak.max(n);
            bins += 1;
            // A half-second held frame spreads across both sides of one
            // offset. Require more distinct bins before fitting a rate.
            if bins >= hz {
                best = best.max(sum - peak);
            }
        }
        if best >= 6 {
            ranked.push((std::cmp::Reverse(best), i));
        }
    }
    ranked.sort_unstable();
    *suppressed += ranked.len().saturating_sub(MAX_RATE_REGIONS);
    ranked
        .into_iter()
        .take(MAX_RATE_REGIONS)
        .map(|(_, i)| i)
        .collect()
}

fn search_source(
    source: &CropSource,
    views: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    hz: u32,
    regions: &[VisualRegion],
    mode: CropSearch,
    report: &mut ExcerptReport,
) -> io::Result<Vec<IntervalMatch>> {
    let midpoint = matches!(mode, CropSearch::MirroredMidpoints);
    let query_fast = match mode {
        CropSearch::MixedRateMidpoints { query_fast } => Some(query_fast),
        _ => None,
    };
    let rate_midpoint = query_fast.is_some() || matches!(mode, CropSearch::RateMidpoints);
    let search_rates = rate_midpoint || matches!(mode, CropSearch::Ordinary { rates: true });
    let mut reader = BufReader::new(File::open(&source.raw)?);
    let indices = selected_indices(&source.times, hz);
    if indices.len() < 8 {
        return Ok(Vec::new());
    }
    let step = 1.0 / f64::from(hz);
    // Keep only offset votes per region, not a complete fingerprint library
    // for every geometric hypothesis. Only surviving regions are reread.
    let mut votes: Vec<BTreeMap<Vote, Support>> =
        (0..regions.len()).map(|_| BTreeMap::new()).collect();
    let mut grid = [0; GRID_BYTES];
    let mut integral = GridIntegral::new(&grid);
    for &i in &indices {
        read_grid(&mut reader, i, &mut grid)?;
        integral.update(&grid);
        for (&region, votes) in regions.iter().zip(&mut votes) {
            let sample = Sample {
                time: source.times[i],
                frame: integral.thumbnail(region),
            };
            for (vote, error) in vote_distances(
                &sample,
                &source.path,
                views,
                index,
                step,
                &mut report.suppressed_lookups,
            ) {
                if midpoint
                    && (vote.1 != VisualTransform::ReflectHorizontal
                        || !midpoint_target(source, &views[vote.0]))
                {
                    continue;
                }
                if rate_midpoint && vote.1 != VisualTransform::Identity {
                    continue;
                }
                let support = votes.entry(vote).or_default();
                support.fixed += 1;
                // Combined search has many more possible models. Restrict
                // proposals to close RGB anchors; verification is unchanged.
                support.strong += usize::from(error <= MAX_DISTANCE / 2);
            }
        }
    }
    let mut matches = Vec::new();
    let candidates = if search_rates {
        rate_regions(hz, &votes, &mut report.suppressed_rate_groups)
    } else {
        Vec::new()
    };
    for (i, (region, votes)) in regions.iter().copied().zip(votes).enumerate() {
        if !candidates.contains(&i) && (rate_midpoint || !votes.values().any(|s| s.fixed >= 6)) {
            continue;
        }
        let clip = region_clip(source, &mut reader, &indices, region)?;
        let view = ClipView::new(&clip, hz, hz);
        if candidates.contains(&i) {
            if let Some(query_fast) = query_fast {
                let mixed = ClipView::new(
                    &clip,
                    if query_fast { STANDARD_HZ } else { DENSE_HZ },
                    DENSE_HZ,
                );
                rates::search_mixed_query(&mixed, views, index, query_fast, report);
            } else if rate_midpoint {
                rates::search_identity_query(&view, views, index, hz, report);
            } else {
                rates::search_query(&view, views, index, hz, report);
            }
        }
        if rate_midpoint {
            continue;
        }
        for ((other, transform, bin), _) in votes.into_iter().filter(|(_, s)| s.fixed >= 6) {
            let right = &views[other];
            let coarse = verify(&view, right, transform, bin as f64 * step, hz);
            for m in coarse {
                if midpoint && (m.left_interval.coverage < 0.5 || m.right_interval.coverage < 0.5) {
                    continue;
                }
                let (mut refined, gate) =
                    refine_match(source, &mut reader, &indices, &view, right, m)?;
                if !midpoint {
                    match gate {
                        CropMotionGate::Withheld => {
                            report.withheld_crop_motion_runs =
                                report.withheld_crop_motion_runs.saturating_add(1);
                            continue;
                        }
                        CropMotionGate::Multiscale => {
                            report.crop_multiscale_motion_rescues =
                                report.crop_multiscale_motion_rescues.saturating_add(1)
                        }
                        CropMotionGate::Adjacent => {}
                    }
                }
                if !midpoint && uncertain_crop_endpoint(&refined) {
                    let clip = region_clip(source, &mut reader, &indices, refined.left_region)?;
                    let final_view = ClipView::new(&clip, hz, hz);
                    if let Some(tightened) = tighten_crop_boundary(&refined, &final_view, right) {
                        report.refined_crop_boundaries =
                            report.refined_crop_boundaries.saturating_add(1);
                        refined = tightened;
                    } else {
                        report.withheld_crop_boundary_runs =
                            report.withheld_crop_boundary_runs.saturating_add(1);
                        continue;
                    }
                }
                if midpoint {
                    let Some(full) = views.iter().find(|full| full.path == source.path) else {
                        continue;
                    };
                    let clip = region_clip(source, &mut reader, &indices, refined.left_region)?;
                    let refined_view = ClipView::new(&clip, hz, hz);
                    if refined.left_interval.coverage < 0.9
                        || refined.mean_rgb_error > 3.0
                        || refined
                            .motion
                            .half_second
                            .relative_error
                            .is_none_or(|e| e > 0.08)
                        || !small::corroborated_midpoint(&refined, &refined_view, full, right)
                    {
                        continue;
                    }
                }
                matches.push(refined);
            }
        }
    }
    Ok(matches)
}

struct Anchor {
    source: GridIntegral,
    target: Frame,
}

fn region_score(region: VisualRegion, transform: VisualTransform, anchors: &[Anchor]) -> u64 {
    anchors
        .iter()
        .map(|a| {
            u64::from(distance(
                &transform.apply(&a.source.thumbnail(region)),
                &a.target,
            ))
        })
        .sum()
}

fn refine_region(
    initial: VisualRegion,
    transform: VisualTransform,
    anchors: &[Anchor],
) -> VisualRegion {
    let mut best = initial;
    let mut score = region_score(best, transform, anchors);
    // Search coordinated moves as well as single-edge moves. Changing
    // both opposing edges together avoids local minima when position
    // and size are correlated. Start with a two-cell neighborhood so a
    // nearly correct coarse rectangle is not lost to a large step.
    for delta in [2_i16, 4, 2, 1] {
        if score == 0 {
            break;
        }
        let center = edges(best);
        for first in 0..4 {
            for second in first..4 {
                for sign_a in [-1, 1] {
                    for sign_b in [-1, 1] {
                        let mut candidate = center;
                        let a = i16::from(candidate[first]) + sign_a * delta;
                        let Ok(a) = u8::try_from(a) else {
                            continue;
                        };
                        candidate[first] = a;
                        if first != second {
                            let b = i16::from(candidate[second]) + sign_b * delta;
                            let Ok(b) = u8::try_from(b) else {
                                continue;
                            };
                            candidate[second] = b;
                        } else if sign_b == 1 {
                            continue;
                        }
                        if let Some(region) = region_from_edges(candidate) {
                            let next = region_score(region, transform, anchors);
                            if next < score {
                                score = next;
                                best = region;
                            }
                        }
                    }
                }
            }
        }
    }
    best
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CropMotionGate {
    Adjacent,
    Multiscale,
    Withheld,
}

// Verify signed temporal changes on exactly the geometry and actual PTS
// pairs being retained. Coarse geometry is allowed to nominate a candidate
// before refinement; bad motion on the coarse crop cannot prevent a true
// refined crop from being tested. Never silently choose among duplicate PTS.
fn crop_motion_gate(
    m: &IntervalMatch,
    left: &ClipView<'_>,
    right: &ClipView<'_>,
) -> CropMotionGate {
    let position = |view: &ClipView<'_>, time: f64| {
        let i = view
            .samples
            .binary_search_by(|s| s.time.total_cmp(&time))
            .ok()?;
        if (i > 0 && view.samples[i - 1].time == time)
            || (i + 1 < view.samples.len() && view.samples[i + 1].time == time)
        {
            None
        } else {
            Some(i)
        }
    };
    let Some(run): Option<Vec<_>> = m
        .aligned_positions
        .iter()
        .map(|&(a, b)| Some((position(left, a)?, position(right, b)?)))
        .collect()
    else {
        return CropMotionGate::Withheld;
    };
    if descriptor::shared_fine_motion(left, right, m.transform, &run) {
        CropMotionGate::Adjacent
    } else if descriptor::shared_multiscale_motion(left, right, m.transform, &run) {
        CropMotionGate::Multiscale
    } else {
        CropMotionGate::Withheld
    }
}

// A full-step retrieval window may greedily consume a target's first
// sample from one source cadence before a genuine excerpt begins. Only
// endpoint residuals outside half a cadence trigger this independent
// narrow-window recheck at the median actual offset. A tighter record
// must preserve at least 90% of the former support, remain within each
// old interval, improve RGB, and pass the exact same signed motion gate.
fn uncertain_crop_endpoint(m: &IntervalMatch) -> bool {
    let half = 0.5 / f64::from(m.sampling_hz) + 1e-9;
    m.aligned_positions
        .first()
        .iter()
        .chain(m.aligned_positions.last().iter())
        .any(|&&(a, b)| (m.temporal.right_time(a) - b).abs() > half)
}

fn tighten_crop_boundary(
    m: &IntervalMatch,
    left: &ClipView<'_>,
    right: &ClipView<'_>,
) -> Option<IntervalMatch> {
    let within = |new: VisualInterval, old: VisualInterval| {
        new.start_seconds + 1e-9 >= old.start_seconds
            && new.end_seconds <= old.end_seconds + 1e-9
            && overlap(new, old) >= 0.9 * (old.end_seconds - old.start_seconds)
    };
    verify_with_window(
        left,
        right,
        m.transform,
        m.temporal.offset_seconds,
        m.sampling_hz,
        VerifyMode::Ordinary,
        0.5,
    )
    .into_iter()
    .filter(|n| {
        n.aligned_positions.len() * 10 >= m.aligned_positions.len() * 9
            && within(n.left_interval, m.left_interval)
            && within(n.right_interval, m.right_interval)
            && n.mean_rgb_error <= m.mean_rgb_error
            && !uncertain_crop_endpoint(n)
            && crop_motion_gate(n, left, right) != CropMotionGate::Withheld
    })
    .min_by(|a, b| a.mean_rgb_error.total_cmp(&b.mean_rgb_error))
}

fn refine_match(
    source: &CropSource,
    reader: &mut BufReader<File>,
    indices: &[usize],
    coarse_view: &ClipView<'_>,
    target: &ClipView<'_>,
    coarse: IntervalMatch,
) -> io::Result<(IntervalMatch, CropMotionGate)> {
    let count = coarse.aligned_positions.len();
    let mut anchors = Vec::new();
    for n in 0..count.min(6) {
        let (a, b) = coarse.aligned_positions[n * (count - 1) / (count.min(6) - 1)];
        let i = source
            .times
            .binary_search_by(|time| time.total_cmp(&a))
            .map_err(|_| io::Error::other("missing crop source timestamp"))?;
        let j = target
            .samples
            .binary_search_by(|sample| sample.time.total_cmp(&b))
            .map_err(|_| io::Error::other("missing crop target timestamp"))?;
        let mut grid = [0; GRID_BYTES];
        read_grid(reader, i, &mut grid)?;
        anchors.push(Anchor {
            source: GridIntegral::new(&grid),
            target: target.samples[j].frame,
        });
    }
    let refined = refine_region(coarse.left_region, coarse.transform, &anchors);
    if refined == coarse.left_region {
        let gate = crop_motion_gate(&coarse, coarse_view, target);
        return Ok((coarse, gate));
    }
    // A lower anchor error alone is not evidence of a matching video.
    // Reverify the entire interval with the refined fixed geometry.
    let hz = coarse.sampling_hz;
    let clip = region_clip(source, reader, indices, refined)?;
    let view = ClipView::new(&clip, hz, hz);
    let candidate = verify(
        &view,
        target,
        coarse.transform,
        alignment_offset(&coarse),
        hz,
    )
    .into_iter()
    .filter(|m| {
        overlap(m.left_interval, coarse.left_interval)
            >= 0.8 * (coarse.left_interval.end_seconds - coarse.left_interval.start_seconds)
            && overlap(m.right_interval, coarse.right_interval)
                >= 0.8 * (coarse.right_interval.end_seconds - coarse.right_interval.start_seconds)
            && m.aligned_positions.len() >= coarse.aligned_positions.len()
            && m.mean_rgb_error < coarse.mean_rgb_error
    })
    .min_by(|a, b| a.mean_rgb_error.total_cmp(&b.mean_rgb_error));
    if let Some(candidate) = candidate {
        let gate = crop_motion_gate(&candidate, &view, target);
        Ok((candidate, gate))
    } else {
        let gate = crop_motion_gate(&coarse, coarse_view, target);
        Ok((coarse, gate))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midpoint_regions_are_bounded_and_do_not_repeat_the_coarse_lattice() {
        let coarse = hypotheses();
        let midpoints = mirrored_midpoints();
        assert_eq!(midpoints.len(), 16);
        assert!(midpoints.iter().all(|region| !coarse.contains(region)));
        assert!(
            midpoints
                .iter()
                .all(|region| region.width >= 32 && region.height >= 32)
        );
    }

    #[test]
    fn inset_only_extends_established_bars_across_sparse_dark_noise() {
        let strict = region_from_edges([7, 6, 7, 6]).unwrap();
        let mut frame = [0; GRID_BYTES];
        for y in 8..56 {
            for x in 8..56 {
                frame[(y * GRID + x) * 3] = 180;
            }
        }
        let mut fringe = Fringe::new();
        for n in 0..16 {
            if n == 0 {
                frame[(6 * GRID + 7) * 3] = 31;
            }
            fringe.observe(&frame);
            frame[(6 * GRID + 7) * 3] = 0;
        }
        assert_eq!(fringe.inset(strict), region_from_edges([8; 4]));
        assert_eq!(fringe.inset(VisualRegion::FULL), None);
        // Frequent dark content and even a single bright pixel are protected.
        frame[(6 * GRID + 7) * 3] = 41;
        fringe.observe(&frame);
        assert_eq!(edges(fringe.inset(strict).unwrap()), [7, 6, 8, 8]);
        let mut dark = Fringe::new();
        dark.observe(&[30; GRID_BYTES]);
        assert_eq!(dark.inset(strict), None);
    }

    #[test]
    fn rate_ranking_separates_targets_orientations_and_limits_ties() {
        let map = |count: i64| {
            (0..count)
                .map(|bin| {
                    (
                        (0, VisualTransform::Identity, bin),
                        Support {
                            fixed: 1,
                            strong: 1,
                        },
                    )
                })
                .collect::<BTreeMap<_, _>>()
        };
        let mut mixed = map(4);
        for bin in 4..8 {
            for key in [
                (1, VisualTransform::Identity, bin),
                (0, VisualTransform::Rotate180, bin),
            ] {
                mixed.insert(
                    key,
                    Support {
                        fixed: 8,
                        strong: 8,
                    },
                );
            }
            mixed.insert(
                (0, VisualTransform::Identity, bin),
                Support {
                    fixed: 8,
                    strong: 0,
                },
            );
        }
        let mut skipped = 0;
        assert!(rate_regions(8, &[mixed, map(7)], &mut skipped).is_empty());
        let pool = [map(8), map(8), map(8), map(8), map(10), map(9)];
        assert_eq!(rate_regions(8, &pool, &mut skipped), [4, 5, 0, 1]);
        assert_eq!(skipped, 2);
    }

    #[test]
    fn bounded_hypotheses_include_asymmetric_rectangles() {
        let regions = hypotheses();
        assert_eq!(regions.len(), 80);
        assert!(regions.contains(&VisualRegion {
            x: 8,
            y: 16,
            width: 48,
            height: 48,
        }));
        assert!(regions.iter().all(|r| r.width >= 32 && r.height >= 32));
        assert!(regions.iter().all(|r| !r.is_full_frame()));
    }

    #[test]
    fn border_hypotheses_include_measured_non_grid_geometry_and_rotation() {
        let clip = Clip {
            path: "padded".into(),
            duration: 1.0,
            region: region_from_edges([7, 9, 8, 10]).unwrap(),
            is_crop: false,
            samples: Vec::new(),
        };
        let view = ClipView::new(&clip, 4, 4);
        let regions = border_hypotheses(&[view]);
        assert!(regions.contains(&clip.region));
        assert!(regions.contains(&region_from_edges([10, 7, 9, 8]).unwrap()));
        assert!(regions.contains(&region_from_edges([9, 9, 10, 10]).unwrap()));
        assert!(regions.len() <= 32);
    }

    #[test]
    fn refinement_recovers_non_grid_aligned_geometry() {
        let grid = std::array::from_fn(|i| {
            let pixel = i / 3;
            ((pixel / GRID * 3 + pixel % GRID * 2 + i % 3 * 41) % 256) as u8
        });
        let expected = VisualRegion {
            x: 8,
            y: 10,
            width: 48,
            height: 44,
        };
        let anchors = [Anchor {
            source: GridIntegral::new(&grid),
            target: thumbnail(&grid, expected),
        }];
        let initial = region_from_edges([8, 8, 8, 8]).unwrap();
        assert_eq!(
            refine_region(initial, VisualTransform::Identity, &anchors),
            expected
        );
    }
}
