//! Streaming shortlist of scheduled offsets. These cues cannot accept a match.
mod postings;

use super::sketches::{PageKey, Sample, SketchPage};
pub use postings::PostingCache;
use std::{
    cmp::Ordering,
    collections::BTreeSet,
    io,
    time::{Duration, Instant},
};

const MAX_POSTINGS: usize = 64;
const COARSE: usize = 1 << 15;
const KEY_COUNT: usize = COARSE + 8 * 256;

/// Pages must be in increasing file order. Successive pages of one file
/// overlap by query length minus one, so each eligible start is scored once.
#[derive(Clone, Debug)]
pub struct TargetPage {
    pub file: u64,
    pub page: SketchPage,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// 1–8 pages of at most 256 samples each.
    pub shard_pages: usize,
    /// 1–256 scheduled offsets per file.
    pub per_file: usize,
    /// 1–4096 total scheduled offsets.
    pub global: usize,
    /// 1–3 workers for independent query anchors.
    pub workers: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub file: u64,
    pub page_key: PageKey,
    pub page_start_index: usize,
    /// Set only by the optional whole-query verification ordering pass.
    pub consistency_score: Option<i32>,
    pub target_seconds: f64,
    pub approximate_offset_seconds: f64,
    pub descriptor_score: u32,
    pub coarse_score: u32,
    pub file_rank: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct Shortlist {
    pub query_key: Option<PageKey>,
    pub candidates: Vec<Candidate>,
    pub shards: usize,
    pub pages: usize,
    pub eligible_starts: usize,
    pub supported_starts: usize,
    pub omitted_per_file: usize,
    pub omitted_global: usize,
    pub suppressed_buckets: usize,
    pub peak_stored_postings: usize,
}

#[derive(Debug, Default)]
pub struct SearchTimings {
    pub index: Duration,
    pub retrieval: Duration,
    pub posting_cache_hits: usize,
    pub posting_cache_misses: usize,
    pub posting_cache_writes: usize,
    pub posting_cache_skipped: usize,
}

fn rotate(bits: u64) -> u64 {
    let mut result = 0;
    for i in 0..64 {
        result |= ((bits >> i) & 1) << ((i % 8) * 8 + 7 - i / 8);
    }
    result
}

// Index four target crop scales. Probe with four orientations of the
// full query. Deduplicate votes within each sampled frame and namespace.
fn coarse_keys(sample: &Sample, query: bool) -> BTreeSet<usize> {
    let mut keys = BTreeSet::new();
    let mut bins = sample.coarse;
    if query {
        for i in 1..4 {
            bins[i] = rotate(bins[i - 1]);
        }
    }
    for bits in bins {
        if bits != 0 {
            for (band, byte) in bits.to_le_bytes().into_iter().enumerate() {
                keys.insert(COARSE + band * 256 + byte as usize);
            }
        }
    }
    keys
}

fn keys(sample: &Sample, query: bool) -> impl Iterator<Item = usize> + '_ {
    sample
        .keys
        .iter()
        .map(|&key| key as usize)
        .chain(coarse_keys(sample, query))
}

type Index = Vec<Vec<(u8, u8)>>;

fn build(pages: &[TargetPage], report: &mut Shortlist) -> Index {
    let mut index = vec![Vec::new(); KEY_COUNT];
    let mut stored = 0;
    for (p, target) in pages.iter().enumerate() {
        for (i, sample) in target.page.samples.iter().enumerate() {
            for key in keys(sample, false) {
                let bucket = &mut index[key];
                if bucket.len() <= MAX_POSTINGS {
                    bucket.push((p as u8, i as u8));
                    stored += 1;
                    if bucket.len() > MAX_POSTINGS {
                        report.suppressed_buckets += 1;
                    }
                }
            }
        }
    }
    report.peak_stored_postings = report.peak_stored_postings.max(stored);
    index
}

type Votes = Vec<Vec<[u32; 2]>>;

fn vote(query: &SketchPage, anchor: usize, pages: &[TargetPage], index: &Index) -> Votes {
    let mut scores: Votes = pages
        .iter()
        .map(|t| vec![[0; 2]; t.page.sample_count() - query.sample_count() + 1])
        .collect();
    for key in keys(&query.samples[anchor], true) {
        let bucket = &index[key];
        if bucket.is_empty() || bucket.len() > MAX_POSTINGS {
            continue;
        }
        let weight = (MAX_POSTINGS / bucket.len()) as u32;
        for &(page, position) in bucket {
            if let Some(start) = (position as usize).checked_sub(anchor)
                && let Some(score) = scores[page as usize].get_mut(start)
            {
                score[usize::from(key >= COARSE)] += weight;
            }
        }
    }
    scores
}

fn rank(a: &Candidate, b: &Candidate) -> Ordering {
    // Scale each channel by its own theoretical per-anchor key budget.
    // These are retrieval heuristics, never verification thresholds.
    let score = |c: &Candidate| c.descriptor_score.max(48 * c.coarse_score);
    a.file_rank
        .cmp(&b.file_rank)
        .then_with(|| b.consistency_score.cmp(&a.consistency_score))
        .then_with(|| score(b).cmp(&score(a)))
        .then_with(|| a.file.cmp(&b.file))
        .then_with(|| a.target_seconds.total_cmp(&b.target_seconds))
}

fn admit(file: &mut Vec<Candidate>, report: &mut Shortlist, limit: usize) {
    for (i, mut candidate) in file.drain(..).enumerate() {
        candidate.file_rank = i + 1;
        report.candidates.push(candidate);
    }
    report.candidates.sort_unstable_by(rank);
    report.omitted_global += report.candidates.len().saturating_sub(limit);
    report.candidates.truncate(limit);
}

fn search_shard(
    query: &SketchPage,
    pages: &[TargetPage],
    layout: (&[usize], Option<&PostingCache>, bool),
    limits: Limits,
    file: &mut Vec<Candidate>,
    report: &mut Shortlist,
    timings: &mut SearchTimings,
) -> io::Result<()> {
    let (owned_starts, cache, sequence) = layout;
    if sequence {
        search_sequence_shard(query, pages, owned_starts, limits, file, report, timings);
        return Ok(());
    }
    let started = Instant::now();
    let index = match cache {
        Some(cache) => cache.get(pages, report, timings)?,
        None => build(pages, report),
    };
    timings.index += started.elapsed();
    let started = Instant::now();
    let anchors = [0, query.sample_count() / 2, query.sample_count() - 1];
    let mut votes = Vec::new();
    for group in anchors.chunks(limits.workers) {
        if group.len() == 1 {
            votes.push(vote(query, group[0], pages, &index));
        } else {
            std::thread::scope(|scope| -> io::Result<()> {
                let mut handles = Vec::new();
                for &anchor in group {
                    let idx = &index;
                    handles.push(
                        std::thread::Builder::new()
                            .spawn_scoped(scope, move || vote(query, anchor, pages, idx))?,
                    );
                }
                for handle in handles {
                    votes.push(handle.join().map_err(|_| io::Error::other("vote failed"))?);
                }
                Ok(())
            })?;
        }
    }
    for (p, target) in pages.iter().enumerate() {
        if file.first().is_some_and(|c| c.file != target.file) {
            admit(file, report, limits.global);
        }
        let starts = owned_starts[p];
        report.eligible_starts += starts;
        for start in 0..starts {
            let channel = |i: usize| {
                let scores = votes.iter().map(|v| v[p][start][i]);
                if scores.clone().filter(|&s| s > 0).count() >= 2 {
                    scores.sum::<u32>()
                } else {
                    0
                }
            };
            let (descriptor_score, coarse_score) = (channel(0), channel(1));
            if descriptor_score == 0 && coarse_score == 0 {
                continue;
            }
            report.supported_starts += 1;
            let target_seconds = target.page.origin_seconds() + start as f64 * 0.25;
            file.push(Candidate {
                file: target.file,
                page_key: target.page.key(),
                page_start_index: start,
                consistency_score: None,
                target_seconds,
                approximate_offset_seconds: target_seconds - query.origin_seconds(),
                descriptor_score,
                coarse_score,
                file_rank: 0,
            });
        }
        file.sort_unstable_by(rank);
        report.omitted_per_file += file.len().saturating_sub(limits.per_file);
        file.truncate(limits.per_file);
    }
    report.shards += 1;
    report.pages += pages.len();
    timings.retrieval += started.elapsed();
    Ok(())
}

/// Consume at most one shard plus a lookahead page. Pages may come from disk.
/// Input errors abort the search. Absence of a candidate is inconclusive.
/// Results are deterministic for a fixed shard partition and input order.
pub fn shortlist(
    query: &SketchPage,
    targets: impl IntoIterator<Item = io::Result<TargetPage>>,
    limits: Limits,
) -> io::Result<(Shortlist, SearchTimings)> {
    shortlist_inner(query, targets, limits, Layout::Legacy, None)
}

/// Query-independent pages overlap by 31 samples. Each nonfinal page
/// owns exactly 225 starts; a final page owns every remaining valid start.
/// Optional persisted shards reuse postings across query lengths, not votes
/// or verification. Ranking can differ from the query-specific layout.
pub fn shortlist_fixed(
    query: &SketchPage,
    targets: impl IntoIterator<Item = io::Result<TargetPage>>,
    limits: Limits,
    cache: Option<&PostingCache>,
) -> io::Result<(Shortlist, SearchTimings)> {
    shortlist_inner(query, targets, limits, Layout::Fixed, cache)
}

/// Stable file-ID buckets confine insertion/removal churn to one bucket.
/// IDs must be persistent, sorted, and unique per source (not renumbered
/// after edits). Ranking is deterministic within this layout, not across
/// layouts: shard-local frequency weights depend on the page grouping.
pub fn shortlist_incremental(
    query: &SketchPage,
    targets: impl IntoIterator<Item = io::Result<TargetPage>>,
    limits: Limits,
    cache: Option<&PostingCache>,
) -> io::Result<(Shortlist, SearchTimings)> {
    shortlist_inner(query, targets, limits, Layout::Stable, cache)
}

/// Independent full-sequence retrieval profile over existing fixed compact
/// pages. Compare every owned start, with consistent quarter turns and
/// centered crop scales on either side. No posting index or anchor vote
/// is required. Cost is linear in eligible starts and query length; use
/// explicitly on bounded research libraries. Scores are not evidence.
pub fn shortlist_sequence(
    query: &SketchPage,
    targets: impl IntoIterator<Item = io::Result<TargetPage>>,
    limits: Limits,
) -> io::Result<(Shortlist, SearchTimings)> {
    shortlist_inner(query, targets, limits, Layout::Sequence, None)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Legacy,
    Fixed,
    Stable,
    Sequence,
}

fn shortlist_inner(
    query: &SketchPage,
    targets: impl IntoIterator<Item = io::Result<TargetPage>>,
    limits: Limits,
    layout: Layout,
    cache: Option<&PostingCache>,
) -> io::Result<(Shortlist, SearchTimings)> {
    let fixed = layout != Layout::Legacy;
    let n = query.sample_count();
    if !(5..=32).contains(&n)
        || !(1..=8).contains(&limits.shard_pages)
        || !(1..=256).contains(&limits.per_file)
        || !(1..=4096).contains(&limits.global)
        || !(1..=3).contains(&limits.workers)
    {
        return Err(io::Error::other("invalid spatial shortlist limits"));
    }
    let mut report = Shortlist {
        query_key: Some(query.key()),
        ..Default::default()
    };
    let mut timings = SearchTimings::default();
    let mut file = Vec::new();
    let mut pages = Vec::new();
    let mut owned = Vec::new();
    let mut previous: Option<(u64, f64, bool)> = None;
    let mut overlap = Vec::new();
    let mut targets = targets.into_iter().peekable();
    while let Some(target) = targets.next() {
        let target = target?;
        let origin = target.page.origin_seconds();
        let count = target.page.sample_count();
        let seam = if fixed { 31 } else { n - 1 };
        if count < n
            || previous.is_some_and(|(id, next, full)| {
                target.file < id
                    || (target.file == id
                        && (!full
                            || (origin - next).abs() > 1e-6
                            || count <= seam
                            || target.page.samples[..seam] != overlap))
            })
        {
            return Err(io::Error::other("invalid spatial page order or overlap"));
        }
        let followed = targets
            .peek()
            .and_then(|next| next.as_ref().ok())
            .is_some_and(|next| next.file == target.file);
        if fixed && followed && count != 256 {
            return Err(io::Error::other("nonfinal fixed spatial page is short"));
        }
        let tail = count.saturating_sub(seam);
        let starts = if fixed && followed {
            tail
        } else {
            count - n + 1
        };
        let next = origin + tail as f64 * 0.25;
        if (!fixed || followed) && next <= origin {
            return Err(io::Error::other("unrepresentable spatial page timing"));
        }
        overlap = target.page.samples[tail..].to_vec();
        previous = Some((target.file, next, !fixed || count == 256));
        // Stable buckets never mix file IDs across a bucket boundary.
        // Changes inside a bucket may repartition only that bucket.
        if layout == Layout::Stable
            && pages.first().is_some_and(|first: &TargetPage| {
                first.file / limits.shard_pages as u64 != target.file / limits.shard_pages as u64
            })
        {
            search_shard(
                query,
                &pages,
                (&owned, cache, layout == Layout::Sequence),
                limits,
                &mut file,
                &mut report,
                &mut timings,
            )?;
            pages.clear();
            owned.clear();
        }
        pages.push(target);
        owned.push(starts);
        if pages.len() == limits.shard_pages {
            search_shard(
                query,
                &pages,
                (&owned, cache, layout == Layout::Sequence),
                limits,
                &mut file,
                &mut report,
                &mut timings,
            )?;
            pages.clear();
            owned.clear();
        }
    }
    if !pages.is_empty() {
        search_shard(
            query,
            &pages,
            (&owned, cache, layout == Layout::Sequence),
            limits,
            &mut file,
            &mut report,
            &mut timings,
        )?;
    }
    admit(&mut file, &mut report, limits.global);
    Ok((report, timings))
}

/// A fixed rotation and centered crop must explain the whole query. Reward
/// agreement above chance (32 of 64 bits) in appearance and successive
/// change masks. Missing texture contributes zero. This is only a sort key.
fn consistency(query: &[[u64; 4]], target: &[Sample]) -> i32 {
    let mut best = i32::MIN;
    for turn in 0..4 {
        for scale in 0..4 {
            let mut score = 0;
            let mut last = None;
            for (q, t) in query.iter().zip(target) {
                let (a, b) = (q[turn], t.coarse[scale]);
                if a == 0 || b == 0 {
                    last = None;
                    continue;
                }
                score += 32 - (a ^ b).count_ones() as i32;
                if let Some((prev_a, prev_b)) = last {
                    let da: u64 = a ^ prev_a;
                    let db: u64 = b ^ prev_b;
                    if da != 0 && db != 0 {
                        score += 32 - (da ^ db).count_ones() as i32;
                    }
                }
                last = Some((a, b));
            }
            best = best.max(score);
        }
    }
    best
}

// Score the complete query before truncating per-file candidates. Four
// query crop scales reuse the same immutable sketches; no new cache format.
fn search_sequence_shard(
    query: &SketchPage,
    pages: &[TargetPage],
    owned: &[usize],
    limits: Limits,
    file: &mut Vec<Candidate>,
    report: &mut Shortlist,
    timings: &mut SearchTimings,
) {
    let started = Instant::now();
    let rotations: Vec<Vec<[u64; 4]>> = (0..4)
        .map(|scale| {
            query
                .samples
                .iter()
                .map(|s| {
                    let a = s.coarse[scale];
                    let b = rotate(a);
                    let c = rotate(b);
                    [a, b, c, rotate(c)]
                })
                .collect()
        })
        .collect();
    let n = query.sample_count();
    for (p, target) in pages.iter().enumerate() {
        if file.first().is_some_and(|c| c.file != target.file) {
            admit(file, report, limits.global);
        }
        report.eligible_starts += owned[p];
        for start in 0..owned[p] {
            let samples = &target.page.samples[start..start + n];
            let score = rotations
                .iter()
                .map(|turns| consistency(turns, samples))
                .max()
                .unwrap_or(0);
            // Positive agreement above chance is a retrieval cue only.
            if score <= 0 {
                continue;
            }
            report.supported_starts += 1;
            let target_seconds = target.page.origin_seconds() + start as f64 * 0.25;
            file.push(Candidate {
                file: target.file,
                page_key: target.page.key(),
                page_start_index: start,
                consistency_score: Some(score),
                target_seconds,
                approximate_offset_seconds: target_seconds - query.origin_seconds(),
                descriptor_score: 0,
                coarse_score: 0,
                file_rank: 0,
            });
        }
        file.sort_unstable_by(rank);
        report.omitted_per_file += file.len().saturating_sub(limits.per_file);
        file.truncate(limits.per_file);
    }
    report.shards += 1;
    report.pages += pages.len();
    timings.retrieval += started.elapsed();
}

impl Shortlist {
    /// Optionally reorder the existing candidates before spending a limited
    /// native budget. Load each referenced compact page once. Equal scores
    /// keep the original file-diverse priority. On error the list is unchanged.
    pub fn prioritize(
        &mut self,
        query: &SketchPage,
        mut load: impl FnMut(PageKey) -> io::Result<SketchPage>,
    ) -> io::Result<()> {
        if self.query_key != Some(query.key()) || self.candidates.len() > 4096 {
            return Err(io::Error::other("invalid query for shortlist"));
        }
        let turns: Vec<_> = query
            .samples
            .iter()
            .map(|s| {
                let a = s.coarse[0];
                let b = rotate(a);
                let c = rotate(b);
                [a, b, c, rotate(c)]
            })
            .collect();
        let mut order: Vec<_> = (0..self.candidates.len()).collect();
        order.sort_unstable_by_key(|&i| self.candidates[i].page_key.to_bytes());
        let mut scores = vec![0; order.len()];
        let mut current: Option<SketchPage> = None;
        for i in order {
            let c = &self.candidates[i];
            if current.as_ref().is_none_or(|p| p.key() != c.page_key) {
                let page = load(c.page_key)?;
                if page.key() != c.page_key {
                    return Err(io::Error::other("unexpected shortlist page"));
                }
                current = Some(page);
            }
            let page = current.as_ref().unwrap();
            let start = c.page_start_index;
            if start > page.sample_count().saturating_sub(turns.len())
                || page.sample_count() < turns.len()
                || page.origin_seconds() + start as f64 * 0.25 != c.target_seconds
            {
                return Err(io::Error::other("invalid shortlist page location"));
            }
            scores[i] = consistency(&turns, &page.samples[start..start + turns.len()]);
        }
        for (c, score) in self.candidates.iter_mut().zip(scores) {
            c.consistency_score = Some(score);
        }
        self.candidates
            .sort_by_key(|c| std::cmp::Reverse(c.consistency_score));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial_features::SpatialFrame;

    fn frame(mut seed: u32) -> SpatialFrame {
        let pixels = (0..4096)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        SpatialFrame::new(64, 64, pixels).unwrap()
    }

    fn target(file: u64, start: usize, frames: &[SpatialFrame]) -> io::Result<TargetPage> {
        Ok(TargetPage {
            file,
            page: SketchPage::extract(start as f64 * 0.25, frames)?,
        })
    }

    const LIMITS: Limits = Limits {
        shard_pages: 1,
        per_file: 2,
        global: 3,
        workers: 1,
    };

    #[test]
    fn retain_repeats_and_files_across_shards_and_workers() {
        let frames: Vec<_> = (0..5).map(frame).collect();
        let q = SketchPage::extract(1.0, &frames).unwrap();
        let mut a: Vec<_> = (100..124).map(frame).collect();
        a[7..12].clone_from_slice(&frames);
        a[19..24].clone_from_slice(&frames);
        let pages = [
            target(1, 0, &a[..12]).unwrap(),
            target(1, 8, &a[8..]).unwrap(),
            target(2, 0, &frames).unwrap(),
        ];
        for shard_pages in [1, 2, 3] {
            let run = |workers, global| {
                let limits = Limits {
                    workers,
                    global,
                    shard_pages,
                    ..LIMITS
                };
                shortlist(&q, pages.iter().cloned().map(Ok), limits)
                    .unwrap()
                    .0
            };
            let report = run(1, 3);
            assert_eq!(report, run(2, 3));
            assert_eq!(report, run(3, 3));
            assert_eq!(report.eligible_starts, 21);
            assert_eq!(report.candidates.len(), 3);
            for (file, seconds) in [(1, 1.75), (1, 4.75), (2, 0.0)] {
                assert!(
                    report.candidates.iter().any(|c| {
                        c.file == file && c.approximate_offset_seconds == seconds - 1.0
                    })
                );
            }
            let capped = run(1, 2);
            assert_eq!(capped.omitted_global, 1);
            assert_ne!(capped.candidates[0].file, capped.candidates[1].file);
            assert_eq!(
                capped.supported_starts,
                capped.omitted_per_file + capped.omitted_global + 2
            );
        }
        let wrong = [Ok(pages[0].clone()), Ok(pages[0].clone())];
        assert!(shortlist(&q, wrong, LIMITS).is_err());
        let changed = [Ok(pages[0].clone()), target(1, 8, &frames)];
        assert!(shortlist(&q, changed, LIMITS).is_err());
        let failed = [Err(io::Error::other("missing page"))];
        assert!(shortlist(&q, failed, LIMITS).is_err());
    }

    #[test]
    fn coarse_channel_survives_without_descriptor_votes_and_frequent_keys_are_bounded() {
        let frames: Vec<_> = (0..5).map(frame).collect();
        let mut q = SketchPage::extract(0.0, &frames).unwrap();
        let mut t = target(1, 0, &frames).unwrap();
        for sample in &mut q.samples {
            sample.keys.clear();
            sample.coarse[0] = rotate(sample.coarse[0]);
        }
        let (report, _) = shortlist(&q, [Ok(t.clone())], LIMITS).unwrap();
        assert_eq!(report.candidates[0].descriptor_score, 0);
        assert!(report.candidates[0].coarse_score > 0);
        t.page.samples = vec![t.page.samples[0].clone(); 256];
        let (report, _) = shortlist(&q, [Ok(t)], LIMITS).unwrap();
        assert!(report.suppressed_buckets > 0);
        assert!(report.peak_stored_postings <= KEY_COUNT * (MAX_POSTINGS + 1));
        assert!(report.candidates.is_empty());
    }

    #[test]
    fn verification_order_uses_whole_query_and_validates_pages_atomically() {
        let frames: Vec<_> = (0..12).map(frame).collect();
        let query = SketchPage::extract(0.0, &frames).unwrap();
        let mut decoy = frames.clone();
        decoy[1..6].reverse();
        decoy[7..11].reverse();
        let pages = [
            target(1, 0, &decoy).unwrap(),
            target(2, 0, &frames).unwrap(),
        ];
        let mut list = shortlist(&query, pages.iter().cloned().map(Ok), LIMITS)
            .unwrap()
            .0;
        assert_eq!(list.candidates[0].file, 1);
        let before = list.candidates.clone();
        assert!(list.prioritize(&query, |_| Ok(query.clone())).is_err());
        assert_eq!(list.candidates, before);
        let mut loads = 0;
        list.prioritize(&query, |key| {
            loads += 1;
            let page = pages.iter().find(|p| p.page.key() == key).unwrap();
            Ok(page.page.clone())
        })
        .unwrap();
        assert_eq!(loads, 2);
        assert_eq!(list.candidates[0].file, 2);
        assert_eq!(list.candidates[1].file, 1);
    }

    #[test]
    fn rotated_center_crop_ranks_first_on_real_sketches() {
        let target_frames: Vec<_> = (0..32)
            .map(|seed| {
                let noise = frame(seed);
                let pixels = (0..4096)
                    .map(|i| noise.pixels()[(i / 256) * 256 + (i % 64) / 4 * 4])
                    .collect();
                SpatialFrame::new(64, 64, pixels).unwrap()
            })
            .collect();
        let cropped: Vec<_> = target_frames[9..17]
            .iter()
            .map(|f| {
                let pixels = (0..4096)
                    .map(|i| f.pixels()[(47 - (i % 64) / 2) * 64 + 16 + i / 128])
                    .collect();
                SpatialFrame::new(64, 64, pixels).unwrap()
            })
            .collect();
        let q = SketchPage::extract(0.0, &cropped).unwrap();
        let pages = [target(0, 0, &target_frames)];
        let (report, _) = shortlist(&q, pages, LIMITS).unwrap();
        assert_eq!(report.candidates[0].target_seconds, 2.25);
        assert!(report.candidates[0].coarse_score > 0);
    }

    #[test]
    fn fixed_pages_and_postings_reuse_across_query_lengths() {
        let dir = tempfile::tempdir().unwrap();
        let cache = PostingCache::open(dir.path());
        let frames: Vec<_> = (0..32).map(frame).collect();
        let mut target_frames = vec![SpatialFrame::new(64, 64, vec![17; 4096]).unwrap(); 280];
        target_frames[224..256].clone_from_slice(&frames);
        let pages = [
            target(1, 0, &target_frames[..256]).unwrap(),
            target(1, 225, &target_frames[225..]).unwrap(),
        ];
        for (i, n) in [5, 12, 32].into_iter().enumerate() {
            let query = SketchPage::extract(0.0, &frames[..n]).unwrap();
            let limits = Limits {
                shard_pages: 1,
                per_file: 256,
                global: 4096,
                workers: 1,
            };
            let run = |cache, workers| {
                shortlist_fixed(
                    &query,
                    pages.iter().cloned().map(Ok),
                    Limits { workers, ..limits },
                    cache,
                )
                .unwrap()
            };
            let (reference, _) = run(None, 1);
            let (cached, times) = run(Some(&cache), 3);
            assert_eq!(cached, reference);
            assert_eq!(times.posting_cache_hits, if i == 0 { 0 } else { 2 });
            assert_eq!(times.posting_cache_misses, if i == 0 { 2 } else { 0 });
            assert_eq!(cached.eligible_starts, 280 - n + 1);
            assert!(cached.candidates.iter().any(|c| c.target_seconds == 56.0));
            let starts: BTreeSet<_> = cached
                .candidates
                .iter()
                .map(|c| (c.file, c.target_seconds.to_bits()))
                .collect();
            assert_eq!(starts.len(), cached.candidates.len());
            assert_eq!(
                cached.supported_starts,
                cached.candidates.len() + cached.omitted_per_file + cached.omitted_global
            );
        }
        let query = SketchPage::extract(0.0, &frames[..5]).unwrap();
        let wrong = [Ok(pages[0].clone()), target(1, 226, &target_frames[225..])];
        assert!(shortlist_fixed(&query, wrong, LIMITS, None).is_err());
        let shard = std::fs::read_dir(dir.path().join("spatial-postings-v1"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|ext| ext == "ucpi"))
            .unwrap();
        let mut bytes = std::fs::read(&shard).unwrap();
        bytes[40] ^= 1;
        std::fs::write(&shard, &bytes).unwrap();
        assert!(
            shortlist_fixed(&query, pages.iter().cloned().map(Ok), LIMITS, Some(&cache),).is_err()
        );
        assert_eq!(std::fs::read(shard).unwrap(), bytes);
    }

    #[test]
    fn stable_buckets_isolate_insert_remove_replace_and_rename() {
        let dir = tempfile::tempdir().unwrap();
        let cache = PostingCache::open(dir.path());
        let frames: Vec<_> = (0..5).map(frame).collect();
        let query = SketchPage::extract(0.0, &frames).unwrap();
        let mut pages: Vec<_> = (0..24)
            .filter(|&file| file != 9)
            .map(|file| target(file, 0, &frames).unwrap())
            .collect();
        let limits = Limits {
            shard_pages: 8,
            per_file: 2,
            global: 64,
            workers: 1,
        };
        let run = |pages: &[TargetPage], cache| {
            shortlist_incremental(&query, pages.iter().cloned().map(Ok), limits, cache).unwrap()
        };
        let (initial, times) = run(&pages, Some(&cache));
        assert_eq!(initial, run(&pages, None).0);
        // All pages above are content-identical, so two full 8-page
        // buckets intentionally share a posting record.
        assert_eq!(times.posting_cache_misses, 2);
        assert_eq!(times.posting_cache_hits, 1);
        // Replace fixture pages with distinct content to measure bucket
        // locality without accidental deduplication of equal shards.
        for page in &mut pages {
            let distinct: Vec<_> = (0..5).map(|i| frame(page.file as u32 * 10 + i)).collect();
            *page = target(page.file, 0, &distinct).unwrap();
        }
        let (initial, times) = run(&pages, Some(&cache));
        assert_eq!(initial, run(&pages, None).0);
        assert_eq!(times.posting_cache_misses, 3);
        let inserted: Vec<_> = (90..95).map(frame).collect();
        pages.insert(9, target(9, 0, &inserted).unwrap());
        let (report, times) = run(&pages, Some(&cache));
        assert_eq!(report, run(&pages, None).0);
        assert_eq!(
            (times.posting_cache_hits, times.posting_cache_misses),
            (2, 1)
        );
        pages.remove(9);
        let (report, times) = run(&pages, Some(&cache));
        assert_eq!(report, initial);
        assert_eq!(
            (times.posting_cache_hits, times.posting_cache_misses),
            (3, 0)
        );
        pages[9] = target(10, 0, &inserted).unwrap();
        let (report, times) = run(&pages, Some(&cache));
        assert_eq!(report, run(&pages, None).0);
        assert_eq!(
            (times.posting_cache_hits, times.posting_cache_misses),
            (2, 1)
        );
        // A path rename does not change the supplied persistent ID or page.
        let (again, times) = run(&pages, Some(&cache));
        assert_eq!(again, report);
        assert_eq!(
            (times.posting_cache_hits, times.posting_cache_misses),
            (3, 0)
        );
    }

    #[test]
    fn sequence_ranking_recovers_planted_start_before_candidate_truncation() {
        let frames: Vec<_> = (0..20).map(frame).collect();
        let query = SketchPage::extract(0.0, &frames).unwrap();
        let mut footage: Vec<_> = (100..164).map(frame).collect();
        footage[32..52].clone_from_slice(&frames);
        for i in [0, 10, 19] {
            footage[i] = frames[i].clone();
        }
        let limits = Limits {
            shard_pages: 1,
            per_file: 1,
            global: 1,
            workers: 1,
        };
        let (report, times) = shortlist_sequence(&query, [target(1, 0, &footage)], limits).unwrap();
        assert_eq!(report.eligible_starts, 45);
        assert_eq!(report.candidates.len(), 1);
        assert_eq!(report.candidates[0].target_seconds, 8.0);
        assert!(report.candidates[0].consistency_score.unwrap() > 0);
        assert_eq!(report.candidates[0].descriptor_score, 0);
        assert_eq!(times.posting_cache_hits + times.posting_cache_misses, 0);
        assert_eq!(report.peak_stored_postings, 0);
        let (again, _) = shortlist_sequence(
            &query,
            [target(1, 0, &footage)],
            Limits {
                workers: 3,
                ..limits
            },
        )
        .unwrap();
        assert_eq!(report, again);
    }
}
