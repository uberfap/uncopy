//! Read-only, prefix-scoped postings preserve the sequential index semantics.
use super::*;
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub struct MatchingStats {
    pub sampling_hz: u32,
    pub index_time: Duration,
    pub query_time: Duration,
    /// Sum of elapsed retrieval/voting time across clip workers (not CPU time).
    pub retrieve_worker_time: Duration,
    /// Sum of elapsed offset verification time across clip workers.
    pub verify_worker_time: Duration,
    /// Sum of elapsed per-clip consolidation time across clip workers.
    pub coalesce_worker_time: Duration,
    /// Longest measured retrieval + verification + consolidation of one clip.
    pub max_clip_worker_time: Duration,
    pub query_samples: u64,
    pub rgb_comparisons: u64,
    /// Unique eligible postings before descriptor rejection.
    pub posting_candidates: u64,
    /// Legacy tree telemetry; zero for the restored prefix matcher.
    pub tree_nodes_tested: u64,
    pub tree_nodes_pruned: u64,
    /// Band memberships skipped by disjoint pruned nodes; includes future
    /// and duplicate memberships, not an exact unique-candidate count.
    pub tree_pruned_memberships: u64,
    pub tree_leaf_memberships: u64,
    /// Estimated posting buffers, excluding hash table overhead.
    pub index_bytes: usize,
    /// Estimated sample reference, contrast and descriptor view buffers.
    pub view_bytes: usize,
    pub lower_bound_rejections: u64,
    pub offset_candidates: u64,
    pub suppressed_lookups: usize,
    /// Number of oriented sample queries losing 0, 1, 2, 3 or 4 bands to the cap.
    pub suppressed_band_histogram: [u64; 5],
    /// Informative sample positions for which every orientation lost all bands.
    pub fully_suppressed_samples: u64,
    /// Ordinary-qualified forward RGB runs withheld for inconsistent fine motion.
    pub rejected_fine_motion_runs: usize,
    /// Ordinary-qualified runs accepted by fixed half/one-second motion.
    pub multiscale_motion_rescues: usize,
}

impl MatchingStats {
    fn merge(&mut self, other: Self) {
        self.retrieve_worker_time += other.retrieve_worker_time;
        self.verify_worker_time += other.verify_worker_time;
        self.coalesce_worker_time += other.coalesce_worker_time;
        self.max_clip_worker_time = self.max_clip_worker_time.max(other.max_clip_worker_time);
        self.query_samples += other.query_samples;
        self.rgb_comparisons += other.rgb_comparisons;
        self.posting_candidates += other.posting_candidates;
        self.tree_nodes_tested += other.tree_nodes_tested;
        self.tree_nodes_pruned += other.tree_nodes_pruned;
        self.tree_pruned_memberships += other.tree_pruned_memberships;
        self.tree_leaf_memberships += other.tree_leaf_memberships;
        self.lower_bound_rejections += other.lower_bound_rejections;
        self.offset_candidates += other.offset_candidates;
        self.suppressed_lookups += other.suppressed_lookups;
        for (total, count) in self
            .suppressed_band_histogram
            .iter_mut()
            .zip(other.suppressed_band_histogram)
        {
            *total += count;
        }
        self.fully_suppressed_samples += other.fully_suppressed_samples;
        self.rejected_fine_motion_runs = self
            .rejected_fine_motion_runs
            .saturating_add(other.rejected_fine_motion_runs);
        self.multiscale_motion_rescues = self
            .multiscale_motion_rescues
            .saturating_add(other.multiscale_motion_rescues);
    }
}

type Index = HashMap<u16, Vec<Posting>>;

fn insert(index: &mut Index, current: usize, clip: &ClipView<'_>) {
    insert_limited(index, current, clip, MAX_POSTINGS);
}

fn insert_limited(index: &mut Index, current: usize, clip: &ClipView<'_>, limit: usize) {
    for (pos, blocks) in clip.blocks.iter().enumerate() {
        if clip.informative[pos] {
            for key in blocks.keys() {
                let bucket = index.entry(key).or_default();
                if bucket.len() <= limit {
                    bucket.push((current, pos));
                }
            }
        }
    }
}

// The final capped bucket contains precisely the first MAX_POSTINGS+1
// insertions. Its prefix for a query has the same sentinel and contents
// as the original incremental index before that query.
fn prefix(bucket: &[Posting], current: usize) -> &[Posting] {
    &bucket[..bucket.partition_point(|&(clip, _)| clip < current)]
}

// The eligibility and historical prefixes depend only on the current clip,
// not on its individual frames. Band keys occupy exactly 14 bits.
struct QueryIndex<'a> {
    buckets: Vec<&'a [Posting]>,
    eligible: Vec<bool>,
    limit: usize,
}

impl<'a> QueryIndex<'a> {
    fn new(index: &'a Index, clips: &[ClipView<'_>], current: usize) -> Self {
        let mut buckets = vec![&[][..]; 1 << 14];
        for (&key, bucket) in index {
            buckets[usize::from(key)] = prefix(bucket, current);
        }
        let eligible = clips
            .iter()
            .map(|clip| clip.path != clips[current].path)
            .collect();
        Self {
            buckets,
            eligible,
            limit: MAX_POSTINGS,
        }
    }

    fn lookup(&self, key: u16, stats: &mut MatchingStats) -> &'a [Posting] {
        let bucket = self.buckets[usize::from(key)];
        if bucket.len() > self.limit {
            stats.suppressed_lookups += 1;
            &[]
        } else {
            bucket
        }
    }
}

// Four sorted posting lists, no per-transform hash table or duplicate
// RGB comparisons. The sentinel check is performed before the union.
fn unique_postings(mut lists: [&[Posting]; 4], mut visit: impl FnMut(Posting)) {
    while let Some(next) = lists.iter().filter_map(|list| list.first().copied()).min() {
        visit(next);
        for list in &mut lists {
            if list.first() == Some(&next) {
                *list = &list[1..];
            }
        }
    }
}

fn votes_for_sample(
    pos: usize,
    current: usize,
    clips: &[ClipView<'_>],
    query: &QueryIndex<'_>,
    step: f64,
    stats: &mut MatchingStats,
) -> BTreeSet<Vote> {
    let mut voted = BTreeSet::new();
    let sample = clips[current].samples[pos];
    let blocks = clips[current].blocks[pos];
    let mut all_suppressed = true;
    for transform in VisualTransform::ALL {
        let blocks = blocks.oriented(transform);
        let mut frame = None;
        let before = stats.suppressed_lookups;
        let lists = blocks.keys().map(|key| query.lookup(key, stats));
        let lost = stats.suppressed_lookups - before;
        stats.suppressed_band_histogram[lost] += 1;
        all_suppressed &= lost == lists.len();
        unique_postings(lists, |(other, pos)| {
            if !query.eligible[other] {
                return;
            }
            stats.posting_candidates += 1;
            if blocks.lower_bound(&clips[other].blocks[pos]) > MAX_DISTANCE {
                stats.lower_bound_rejections += 1;
                return;
            }
            let target = &clips[other].samples[pos];
            let frame = frame.get_or_insert_with(|| transform.apply(&sample.frame));
            stats.rgb_comparisons += 1;
            if distance(frame, &target.frame) <= MAX_DISTANCE {
                let bin = ((target.time - sample.time) / step).round() as i64;
                voted.insert((other, transform, bin));
            }
        });
    }
    stats.fully_suppressed_samples += u64::from(all_suppressed);
    voted
}

pub(super) struct SearchPass {
    pub hz: u32,
    pub decoded_hz: u32,
    pub jobs: usize,
    pub micro: bool,
    pub fine_motion_guard: bool,
}

pub(super) fn search(
    clips: &[Clip],
    pass: SearchPass,
    report: &mut ExcerptReport,
    stage: &Stage<'_>,
    replay_triggers: Option<&mut [u8]>,
) {
    search_refs(clips.iter(), pass, report, stage, replay_triggers);
}

// The offline replay lab can borrow existing clips in a different order
// without cloning thumbnails. Ordinary scans retain their original order.
fn search_refs<'a>(
    clips: impl IntoIterator<Item = &'a Clip>,
    pass: SearchPass,
    report: &mut ExcerptReport,
    stage: &Stage<'_>,
    mut replay_triggers: Option<&mut [u8]>,
) {
    let SearchPass {
        hz,
        decoded_hz,
        jobs,
        micro,
        fine_motion_guard,
    } = pass;
    let step = 1.0 / f64::from(hz);
    let began = Instant::now();
    let views: Vec<_> = clips
        .into_iter()
        .map(|clip| ClipView::new(clip, hz, decoded_hz))
        .collect();
    let mut index = Index::new();
    for (current, clip) in views.iter().enumerate() {
        insert(&mut index, current, clip);
    }
    let mut stats = MatchingStats {
        index_bytes: index
            .values()
            .map(|bucket| bucket.capacity() * std::mem::size_of::<Posting>())
            .sum(),
        view_bytes: views
            .iter()
            .map(|v| {
                v.samples.capacity() * std::mem::size_of::<&Sample>()
                    + v.informative.capacity() * std::mem::size_of::<bool>()
                    + v.blocks.capacity() * std::mem::size_of::<Blocks>()
            })
            .sum(),
        sampling_hz: hz,
        index_time: began.elapsed(),
        ..Default::default()
    };
    let began = Instant::now();
    let results = parallel_map((0..views.len()).collect(), jobs, |current| {
        let clip = &views[current];
        stage.start(clip.path);
        let mut stats = MatchingStats::default();
        let started = Instant::now();
        let query = QueryIndex::new(&index, &views, current);
        let mut votes = BTreeMap::<Vote, usize>::new();
        for i in 0..clip.samples.len() {
            if clip.informative[i] {
                stats.query_samples += 1;
                for vote in votes_for_sample(i, current, &views, &query, step, &mut stats) {
                    *votes.entry(vote).or_default() += 1;
                }
            }
            if i % 64 == 0 || i + 1 == clip.samples.len() {
                stage.match_progress(current, clip.path, "retrieve", i + 1, clip.samples.len());
            }
        }
        stats.retrieve_worker_time = started.elapsed();
        let started = Instant::now();
        let eligible =
            |vote: &Vote, n: usize| n >= 6 || (micro && n >= 3 && micro_pair(clip, &views[vote.0]));
        let count = votes.iter().filter(|(vote, n)| eligible(vote, **n)).count();
        let mut candidates = Vec::new();
        for (i, ((other, transform, bin), n)) in votes
            .into_iter()
            .filter(|(vote, n)| eligible(vote, *n))
            .enumerate()
        {
            stats.offset_candidates += 1;
            let micro_candidate = micro && micro_pair(clip, &views[other]);
            let rejected = std::cell::Cell::new(0);
            let rescued = std::cell::Cell::new(0);
            let verified = if fine_motion_guard {
                verify_mode(
                    clip,
                    &views[other],
                    transform,
                    bin as f64 * step,
                    hz,
                    VerifyMode::Forward {
                        micro: micro_candidate,
                        rejected: &rejected,
                        rescued: &rescued,
                    },
                )
            } else if micro_candidate {
                verify_mode(
                    clip,
                    &views[other],
                    transform,
                    bin as f64 * step,
                    hz,
                    VerifyMode::Micro,
                )
            } else {
                verify(clip, &views[other], transform, bin as f64 * step, hz)
            };
            stats.rejected_fine_motion_runs = stats
                .rejected_fine_motion_runs
                .saturating_add(rejected.get());
            stats.multiscale_motion_rescues = stats
                .multiscale_motion_rescues
                .saturating_add(rescued.get());
            candidates.extend(
                verified
                    .into_iter()
                    .filter(|m| n >= 6 || m.aligned_positions.len() < 8),
            );
            if i % 16 == 0 || i + 1 == count {
                stage.match_progress(current, clip.path, "verify", i + 1, count);
            }
        }
        stats.verify_worker_time = started.elapsed();
        let started = Instant::now();
        let matches = coalesce(candidates);
        stats.coalesce_worker_time = started.elapsed();
        stats.max_clip_worker_time =
            stats.retrieve_worker_time + stats.verify_worker_time + stats.coalesce_worker_time;
        stage.match_progress(current, clip.path, "done", 0, 0);
        stage.complete(clip.path);
        (matches, stats)
    });
    for (current, (matches, local)) in results.into_iter().enumerate() {
        if let Some(triggers) = replay_triggers.as_deref_mut() {
            // Retain the worst oriented band loss across both cadences.
            // A partially suppressed orientation can lose every useful vote
            // when its unsuppressed keys do not occur in the true target.
            let lost = (1..=4)
                .rev()
                .find(|&n| local.suppressed_band_histogram[n] != 0)
                .unwrap_or(0) as u8;
            triggers[current] = triggers[current].max(lost);
        }
        report.matches.extend(matches);
        stats.merge(local);
    }
    stats.query_time = began.elapsed();
    report.suppressed_lookups += stats.suppressed_lookups;
    report.metrics.matching.push(stats);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_keeps_the_original_overflow_boundary() {
        let mut bucket = vec![(0, 0); MAX_POSTINGS - 1];
        bucket.push((1, 0));
        bucket.push((2, 0));
        assert_eq!(prefix(&bucket, 1).len(), MAX_POSTINGS - 1);
        assert_eq!(prefix(&bucket, 2).len(), MAX_POSTINGS);
        assert_eq!(prefix(&bucket, 3).len(), MAX_POSTINGS + 1);
    }

    #[test]
    fn query_index_preserves_overflow_and_same_path_exclusion() {
        let make = |path: &str| Clip {
            path: path.into(),
            duration: 1.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: vec![],
        };
        let clips = [make("a"), make("b"), make("a"), make("c")];
        let views: Vec<_> = clips.iter().map(|clip| ClipView::new(clip, 4, 4)).collect();
        let mut index = Index::new();
        index.insert(0x3fff, vec![(0, 0); MAX_POSTINGS + 1]);
        index.insert(0, vec![(0, 0), (1, 0), (2, 0), (3, 0)]);
        let query = QueryIndex::new(&index, &views, 2);
        let mut stats = MatchingStats::default();
        assert_eq!(query.eligible, vec![false, true, false, true]);
        assert_eq!(query.lookup(0, &mut stats), &[(0, 0), (1, 0)]);
        assert!(query.lookup(0x3fff, &mut stats).is_empty());
        assert_eq!(stats.suppressed_lookups, 1);
        assert!(query.lookup(1, &mut stats).is_empty());
        assert_eq!(stats.suppressed_lookups, 1);
        let first = QueryIndex::new(&index, &views, 0);
        assert!(first.lookup(0x3fff, &mut stats).is_empty());
        assert_eq!(stats.suppressed_lookups, 1);
    }

    #[test]
    fn saturated_bands_are_distinct_from_missing_votes() {
        let make = |path: &str| Clip {
            path: path.into(),
            duration: 1.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: vec![Sample {
                time: 0.0,
                frame: std::array::from_fn(|i| (i * 37) as u8),
            }],
        };
        let clips = [make("a"), make("b")];
        let views: Vec<_> = clips.iter().map(|c| ClipView::new(c, 4, 4)).collect();
        let mut index = Index::new();
        let mut total = MatchingStats::default();
        for transform in VisualTransform::ALL {
            for key in views[1].blocks[0].oriented(transform).keys() {
                index.insert(key, vec![(0, 0); MAX_POSTINGS + 1]);
            }
        }
        // Model a true correspondence in every overfull bucket. The cap
        // removes its vote until one identity band becomes available.
        let query = QueryIndex::new(&index, &views, 1);
        assert!(votes_for_sample(0, 1, &views, &query, 0.25, &mut total).is_empty());
        assert_eq!(total.fully_suppressed_samples, 1);
        assert_eq!(
            total.suppressed_band_histogram[4],
            VisualTransform::ALL.len() as u64
        );
        index.insert(views[1].blocks[0].keys()[0], vec![(0, 0)]);
        let query = QueryIndex::new(&index, &views, 1);
        let mut next = MatchingStats::default();
        assert!(!votes_for_sample(0, 1, &views, &query, 0.25, &mut next).is_empty());
        assert_eq!(next.fully_suppressed_samples, 0);
        total.merge(next);
        assert_eq!(
            total.suppressed_band_histogram.iter().sum::<u64>(),
            2 * VisualTransform::ALL.len() as u64
        );
        assert_eq!(
            total
                .suppressed_band_histogram
                .iter()
                .enumerate()
                .map(|(i, &n)| i * n as usize)
                .sum::<usize>(),
            total.suppressed_lookups
        );
    }

    #[test]
    fn sorted_union_visits_each_posting_once() {
        let a = [(0, 0), (1, 2), (4, 3)];
        let b = [(0, 0), (1, 1), (4, 3)];
        let c = [(1, 2), (2, 0)];
        let mut result = Vec::new();
        unique_postings([&a, &b, &c, &[]], |p| result.push(p));
        assert_eq!(result, vec![(0, 0), (1, 1), (1, 2), (2, 0), (4, 3)]);
    }

    #[test]
    fn parallel_prefix_queries_match_incremental_reference() {
        let make = |path: &str, count: usize| Clip {
            path: path.into(),
            duration: count as f64 / 4.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..count)
                .map(|i| Sample {
                    time: i as f64 / 4.0,
                    frame: std::array::from_fn(|j| ((j * 17 + (i % 19) * 41) % 256) as u8),
                })
                .collect(),
        };
        let clips = [make("a", MAX_POSTINGS + 4), make("b", 48), make("c", 53)];
        let views: Vec<_> = clips.iter().map(|clip| ClipView::new(clip, 4, 4)).collect();
        let mut full = Index::new();
        for (i, clip) in views.iter().enumerate() {
            insert(&mut full, i, clip);
        }
        let mut old = Index::new();
        let mut old_suppressed = 0;
        let mut new_stats = MatchingStats::default();
        for (i, clip) in views.iter().enumerate() {
            let query = QueryIndex::new(&full, &views, i);
            for (pos, sample) in clip.samples.iter().enumerate().step_by(17) {
                assert_eq!(
                    vote_sample(sample, clip.path, &views, &old, 0.25, &mut old_suppressed),
                    votes_for_sample(pos, i, &views, &query, 0.25, &mut new_stats)
                );
            }
            insert(&mut old, i, clip);
        }
        assert_eq!(old_suppressed, new_stats.suppressed_lookups);
    }
    #[test]
    fn concurrent_matches_preserve_incremental_evidence_and_suppression() {
        let make = |path: &str, transform: VisualTransform| Clip {
            path: path.into(),
            duration: 12.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..48)
                .map(|i| Sample {
                    time: i as f64 / 4.0,
                    frame: transform.apply(&std::array::from_fn(|j| {
                        ((j * 17 + (i % 19) * 41) % 256) as u8
                    })),
                })
                .collect(),
        };
        let clips = [
            make("a", VisualTransform::Identity),
            make("b", VisualTransform::Rotate90Clockwise),
            make("c", VisualTransform::ReflectVertical),
        ];
        let views: Vec<_> = clips.iter().map(|clip| ClipView::new(clip, 4, 4)).collect();
        let mut reference = ExcerptReport::default();
        let mut index = Index::new();
        for (current, clip) in views.iter().enumerate() {
            let mut votes = BTreeMap::<Vote, usize>::new();
            for sample in &clip.samples {
                for vote in vote_sample(
                    sample,
                    clip.path,
                    &views,
                    &index,
                    0.25,
                    &mut reference.suppressed_lookups,
                ) {
                    *votes.entry(vote).or_default() += 1;
                }
            }
            let mut matches = Vec::new();
            for ((other, transform, bin), _) in votes.into_iter().filter(|(_, n)| *n >= 6) {
                matches.extend(verify(clip, &views[other], transform, bin as f64 * 0.25, 4));
            }
            reference.matches.extend(coalesce(matches));
            insert(&mut index, current, clip);
        }
        assert!(!reference.matches.is_empty());
        for jobs in [1, 4] {
            let mut report = ExcerptReport::default();
            let stage = Stage::new("Match", clips.len(), None);
            search(
                &clips,
                SearchPass {
                    hz: 4,
                    decoded_hz: 4,
                    jobs,
                    micro: false,
                    fine_motion_guard: false,
                },
                &mut report,
                &stage,
                None,
            );
            assert_eq!(report.suppressed_lookups, reference.suppressed_lookups);
            assert_eq!(
                format!("{:?}", report.matches),
                format!("{:?}", reference.matches)
            );
        }
    }

    #[test]
    fn future_overflow_does_not_hide_earlier_query_votes() {
        let frame = std::array::from_fn(|j| (j * 17 % 256) as u8);
        let make = |path: &str, count: usize| Clip {
            path: path.into(),
            duration: count as f64 / 4.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..count)
                .map(|i| Sample {
                    time: i as f64 / 4.0,
                    frame,
                })
                .collect(),
        };
        let clips = [
            make("a", 16),
            make("b", 16),
            make("c", MAX_POSTINGS + 1),
            make("d", 16),
        ];
        let views: Vec<_> = clips.iter().map(|clip| ClipView::new(clip, 4, 4)).collect();
        let mut full = Index::new();
        for (i, clip) in views.iter().enumerate() {
            insert(&mut full, i, clip);
        }
        let mut old = Index::new();
        let mut suppressed = 0;
        let mut stats = MatchingStats::default();
        for (i, clip) in views.iter().enumerate() {
            let query = QueryIndex::new(&full, &views, i);
            let sample = clip.samples[0];
            let expected = vote_sample(sample, clip.path, &views, &old, 0.25, &mut suppressed);
            if i == 1 {
                assert!(!expected.is_empty());
            }
            assert_eq!(
                expected,
                votes_for_sample(0, i, &views, &query, 0.25, &mut stats)
            );
            insert(&mut old, i, clip);
        }
        assert!(suppressed > 0);
        assert_eq!(suppressed, stats.suppressed_lookups);
    }
    #[test]
    fn brightness_shift_rejects_all_postings_without_full_rgb_comparisons() {
        let frame: Frame = std::array::from_fn(|j| ((j * 17) % 120) as u8);
        let shifted = frame.map(|p| p + 100);
        let make = |path: &str, frame| Clip {
            path: path.into(),
            duration: 1.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: vec![Sample { time: 0.0, frame }],
        };
        let clips = [make("a", frame), make("b", shifted)];
        let views: Vec<_> = clips.iter().map(|clip| ClipView::new(clip, 4, 4)).collect();
        let mut index = Index::new();
        insert(&mut index, 0, &views[0]);
        let mut stats = MatchingStats::default();
        assert_eq!(keys(&frame), keys(&shifted));
        let query = QueryIndex::new(&index, &views, 1);
        assert!(votes_for_sample(0, 1, &views, &query, 0.25, &mut stats).is_empty());
        assert!(stats.posting_candidates > 0);
        assert_eq!(stats.posting_candidates, stats.lower_bound_rejections);
        assert_eq!(stats.rgb_comparisons, 0);
    }
}

mod replay;
pub use replay::SaturationReplayReport;
pub(super) use replay::recover_saturation;

#[cfg(test)]
mod saturation;
