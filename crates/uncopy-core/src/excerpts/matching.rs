//! Read-only, prefix-scoped postings preserve the sequential index semantics.
use super::*;
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub struct MatchingStats {
    pub sampling_hz: u32,
    pub index_time: Duration,
    pub query_time: Duration,
    pub query_samples: u64,
    pub rgb_comparisons: u64,
    /// Unique eligible postings across unsuppressed bands, before descriptor filtering.
    pub posting_candidates: u64,
    /// Legacy tree telemetry, zero for flat retrieval.
    pub tree_nodes_tested: u64,
    pub tree_nodes_pruned: u64,
    /// Band memberships skipped by disjoint pruned nodes; includes future
    /// and duplicate memberships, not an exact unique-candidate count.
    pub tree_pruned_memberships: u64,
    pub tree_leaf_memberships: u64,
    /// Band memberships in historically eligible, unsuppressed prefixes.
    pub band_memberships: u64,
    /// Memberships owned by an earlier eligible band, skipped without a descriptor check.
    pub duplicate_band_memberships: u64,
    /// Estimated posting buffers, excluding hash table overhead.
    pub index_bytes: usize,
    /// Estimated sample reference, contrast and descriptor view buffers.
    pub view_bytes: usize,
    pub lower_bound_rejections: u64,
    pub offset_candidates: u64,
    pub suppressed_lookups: usize,
}

impl MatchingStats {
    fn merge(&mut self, other: Self) {
        self.query_samples += other.query_samples;
        self.rgb_comparisons += other.rgb_comparisons;
        self.posting_candidates += other.posting_candidates;
        self.tree_nodes_tested += other.tree_nodes_tested;
        self.tree_nodes_pruned += other.tree_nodes_pruned;
        self.tree_pruned_memberships += other.tree_pruned_memberships;
        self.tree_leaf_memberships += other.tree_leaf_memberships;
        self.band_memberships += other.band_memberships;
        self.duplicate_band_memberships += other.duplicate_band_memberships;
        self.lower_bound_rejections += other.lower_bound_rejections;
        self.offset_candidates += other.offset_candidates;
        self.suppressed_lookups += other.suppressed_lookups;
    }
}

#[derive(Clone, Copy)]
struct BandPosting {
    posting: Posting,
    keys: [u16; 4],
}

type BandIndex = HashMap<u16, Vec<BandPosting>>;

fn insert_band(index: &mut BandIndex, current: usize, clip: &ClipView<'_>) {
    for (pos, blocks) in clip.blocks.iter().enumerate() {
        if clip.informative[pos] {
            let keys = blocks.keys();
            let entry = BandPosting {
                posting: (current, pos),
                keys,
            };
            for key in keys {
                let bucket = index.entry(key).or_default();
                if bucket.len() <= MAX_POSTINGS {
                    bucket.push(entry);
                }
            }
        }
    }
}

#[cfg(test)]
type Index = HashMap<u16, Vec<Posting>>;

#[cfg(test)]
fn insert(index: &mut Index, current: usize, clip: &ClipView<'_>) {
    for (pos, blocks) in clip.blocks.iter().enumerate() {
        if clip.informative[pos] {
            for key in blocks.keys() {
                let bucket = index.entry(key).or_default();
                if bucket.len() <= MAX_POSTINGS {
                    bucket.push((current, pos));
                }
            }
        }
    }
}

#[cfg(test)]
fn prefix(bucket: &[Posting], current: usize) -> &[Posting] {
    &bucket[..bucket.partition_point(|&(clip, _)| clip < current)]
}

// A posting belongs to the first unsuppressed matching band. If it is
// present in a later prefix, then any matching earlier unsuppressed band
// must contain it: that historical prefix has not exceeded MAX_POSTINGS.
// This avoids both a sorted union and per-query visited-set allocation.
fn unique_postings(
    lists: [&[BandPosting]; 4],
    keys: [u16; 4],
    mut visit: impl FnMut(Posting),
) -> u64 {
    let active = lists.map(|list| !list.is_empty());
    let mut duplicates = 0;
    for (band, list) in lists.into_iter().enumerate() {
        for entry in list {
            if (0..band).any(|prior| active[prior] && entry.keys[prior] == keys[prior]) {
                duplicates += 1;
            } else {
                visit(entry.posting);
            }
        }
    }
    duplicates
}

fn votes_for_sample(
    pos: usize,
    current: usize,
    clips: &[ClipView<'_>],
    index: &BandIndex,
    step: f64,
    stats: &mut MatchingStats,
) -> BTreeSet<Vote> {
    let mut voted = BTreeSet::new();
    let sample = clips[current].samples[pos];
    let blocks = clips[current].blocks[pos];
    for transform in VisualTransform::ALL {
        let blocks = blocks.oriented(transform);
        let keys = blocks.keys();
        let mut frame = None;
        let lists = keys.map(|key| {
            let Some(bucket) = index.get(&key) else {
                return &[][..];
            };
            let end = bucket.partition_point(|entry| entry.posting.0 < current);
            if end > MAX_POSTINGS {
                stats.suppressed_lookups += 1;
                &[][..]
            } else {
                &bucket[..end]
            }
        });
        stats.band_memberships += lists.iter().map(|list| list.len() as u64).sum::<u64>();
        let duplicates = unique_postings(lists, keys, |(other, pos)| {
            if clips[current].path == clips[other].path {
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
        stats.duplicate_band_memberships += duplicates;
    }
    voted
}

pub(super) fn search(
    clips: &[Clip],
    hz: u32,
    decoded_hz: u32,
    jobs: usize,
    report: &mut ExcerptReport,
    stage: &Stage<'_>,
) {
    let step = 1.0 / f64::from(hz);
    let began = Instant::now();
    let views: Vec<_> = clips
        .iter()
        .map(|clip| ClipView::new(clip, hz, decoded_hz))
        .collect();
    let mut index = BandIndex::new();
    for (current, clip) in views.iter().enumerate() {
        insert_band(&mut index, current, clip);
    }
    for bucket in index.values_mut() {
        bucket.shrink_to_fit();
    }
    let mut stats = MatchingStats {
        index_bytes: index
            .values()
            .map(|bucket| bucket.capacity() * std::mem::size_of::<BandPosting>())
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
        let mut votes = BTreeMap::<Vote, usize>::new();
        for i in 0..clip.samples.len() {
            if clip.informative[i] {
                stats.query_samples += 1;
                for vote in votes_for_sample(i, current, &views, &index, step, &mut stats) {
                    *votes.entry(vote).or_default() += 1;
                }
            }
            if i % 64 == 0 || i + 1 == clip.samples.len() {
                stage.match_progress(current, clip.path, "retrieve", i + 1, clip.samples.len());
            }
        }
        let count = votes.values().filter(|&&n| n >= 6).count();
        let mut candidates = Vec::new();
        for (i, ((other, transform, bin), _)) in
            votes.into_iter().filter(|(_, n)| *n >= 6).enumerate()
        {
            stats.offset_candidates += 1;
            candidates.extend(verify(
                clip,
                &views[other],
                transform,
                bin as f64 * step,
                hz,
            ));
            if i % 16 == 0 || i + 1 == count {
                stage.match_progress(current, clip.path, "verify", i + 1, count);
            }
        }
        let matches = coalesce(candidates);
        stage.match_progress(current, clip.path, "done", 0, 0);
        stage.complete(clip.path);
        (matches, stats)
    });
    for (matches, local) in results {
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
    fn band_ownership_falls_back_when_earlier_band_is_suppressed() {
        let keys = [0, 4096, 8192, 12288];
        let entry = BandPosting {
            posting: (0, 0),
            keys,
        };
        let bucket = [entry];
        let mut seen = Vec::new();
        assert_eq!(
            unique_postings([&bucket, &bucket, &bucket, &bucket], keys, |p| seen.push(p)),
            3
        );
        assert_eq!(seen, vec![(0, 0)]);
        seen.clear();
        assert_eq!(
            unique_postings([&[], &bucket, &[], &bucket], keys, |p| seen.push(p)),
            1
        );
        assert_eq!(seen, vec![(0, 0)]);
    }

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
        let mut full = BandIndex::new();
        for (i, clip) in views.iter().enumerate() {
            insert_band(&mut full, i, clip);
        }
        let mut old = Index::new();
        let mut old_suppressed = 0;
        let mut new_stats = MatchingStats::default();
        for (i, clip) in views.iter().enumerate() {
            for (pos, sample) in clip.samples.iter().enumerate().step_by(17) {
                assert_eq!(
                    vote_sample(sample, clip.path, &views, &old, 0.25, &mut old_suppressed),
                    votes_for_sample(pos, i, &views, &full, 0.25, &mut new_stats)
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
            search(&clips, 4, 4, jobs, &mut report, &stage);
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
        let mut full = BandIndex::new();
        for (i, clip) in views.iter().enumerate() {
            insert_band(&mut full, i, clip);
        }
        let mut old = Index::new();
        let mut suppressed = 0;
        let mut stats = MatchingStats::default();
        for (i, clip) in views.iter().enumerate() {
            let sample = clip.samples[0];
            let expected = vote_sample(sample, clip.path, &views, &old, 0.25, &mut suppressed);
            if i == 1 {
                assert!(!expected.is_empty());
            }
            assert_eq!(
                expected,
                votes_for_sample(0, i, &views, &full, 0.25, &mut stats)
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
        let mut index = BandIndex::new();
        insert_band(&mut index, 0, &views[0]);
        let mut stats = MatchingStats::default();
        assert_eq!(keys(&frame), keys(&shifted));
        assert!(votes_for_sample(0, 1, &views, &index, 0.25, &mut stats).is_empty());
        assert!(stats.duplicate_band_memberships > 0);
        assert!(stats.posting_candidates > 0);
        assert_eq!(stats.lower_bound_rejections, stats.posting_candidates);
        assert_eq!(stats.rgb_comparisons, 0);
    }
}
