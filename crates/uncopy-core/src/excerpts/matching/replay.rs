//! Bounded opt-in recovery for saturated ordinary RGB postings.
use super::*;
use std::cmp::Reverse;
use std::collections::VecDeque;

const MIN_SHORT_SAMPLES: usize = 8;
const MAX_SHORT_SAMPLES: usize = 64;
const MAX_SHORT_SECONDS: f64 = 8.0;
// Bound each temporary posting index, not the complete target. Full-cadence
// views stay intact for timestamp verification across shard boundaries.
const MAX_INDEX_SAMPLES: usize = 16_384;
const MAX_BASELINE_MATCHES_PER_PAIR: usize = 256;
const MAX_TARGETS: usize = 16;
const MAX_TRIGGERED_QUERIES: usize = 32;
const MAX_POSTING_VISITS: usize = 12_000_000;
const MAX_VERIFICATION_WORK: usize = 750_000;
const MAX_VOTE_BINS: usize = 32_768;
const MAX_VERIFICATIONS_PER_PASS: usize = 64;
const MAX_RAW_MATCHES_PER_PAIR: usize = 64;
const MAX_RETAINED_MATCHES: usize = 128;

/// The replay is a bounded addition, not a completeness guarantee. Ordinary
/// suppression and matching counters remain unchanged.
#[derive(Debug, Default)]
pub struct SaturationReplayReport {
    /// Complete full-frame short clips that lost at least one band in an orientation.
    pub triggered_short_clips: usize,
    /// Triggered short clips with only partial (one to three) band losses.
    pub partial_band_short_clips: usize,
    pub attempted_pairs: usize,
    /// Earlier long-target pairs outside the retained target window or size limit.
    pub skipped_target_pairs: usize,
    /// Pairs with too many baseline records for bounded comparison.
    pub skipped_existing_pairs: usize,
    /// Attempted pairs already containing baseline evidence.
    pub replayed_existing_pairs: usize,
    /// Coalesced replay alignments shadowed by existing baseline evidence.
    pub redundant_matches: usize,
    /// Pairs skipped by the short-clip or scan-wide work limits.
    pub skipped_budget_pairs: usize,
    /// Attempts with unfinished retrieval, verification or result collection.
    pub truncated_pairs: usize,
    /// Unique eligible postings reached by replay (separate from ordinary search).
    pub posting_visits: u64,
    /// Conservative pairwise work charged against the scan-wide posting limit.
    pub charged_posting_visits: usize,
    /// Largest estimated isolated posting and sample-view buffers, respectively.
    /// These exclude hash table overhead, query votes and existing fingerprints.
    pub peak_index_bytes: usize,
    pub peak_view_bytes: usize,
    /// Total admitted short-sample and target-window work before verification.
    pub verification_work: usize,
    pub added_matches: usize,
    /// Ordinary RGB search suppressed some postings; omitted evidence remains unknown.
    pub unresolved: bool,
}

pub(in crate::excerpts) fn recover_saturation(
    clips: &[Clip],
    triggers: &[u8],
    report: &mut ExcerptReport,
) -> SaturationReplayReport {
    recover(
        clips,
        triggers,
        report,
        MAX_POSTING_VISITS,
        MAX_VERIFICATION_WORK,
    )
}

pub(super) fn recover(
    clips: &[Clip],
    triggers: &[u8],
    report: &mut ExcerptReport,
    mut budget: usize,
    mut verification_budget: usize,
) -> SaturationReplayReport {
    let mut stats = SaturationReplayReport {
        unresolved: report
            .metrics
            .matching
            .iter()
            .any(|m| m.suppressed_lookups != 0),
        ..Default::default()
    };
    if !triggers.iter().any(|&lost| lost != 0) {
        return stats;
    }

    let mut recovered = Vec::new();
    let initial_verification_budget = verification_budget;
    let cadences = usize::from(report.sampling_hz >= DENSE_HZ) + 1;
    // Any larger target is unaffordable even for the smallest allowed query.
    // Use the fixed scan cap, not the currently remaining budget, so exhausted
    // admitted pairs still contribute to the budget-skip counter.
    let max_target_samples =
        MAX_POSTING_VISITS / (MIN_SHORT_SAMPLES * VisualTransform::ALL.len() * cadences);
    // Preserve the entire old target-size pass order, including its severe
    // then partial-loss priority, before spending any budget on large pairs.
    // Otherwise an early expensive large pair could hide a later excerpt
    // that the previous bounded replay already recovered.
    let mut triggered_queries = 0;
    for (large_only, severe) in [(false, true), (false, false), (true, true), (true, false)] {
        if severe {
            triggered_queries = 0;
        }
        let mut eligible_targets = VecDeque::with_capacity(MAX_TARGETS);
        let mut large_targets = VecDeque::with_capacity(MAX_TARGETS);
        let mut earlier_targets: usize = 0;
        for (short, lost) in clips.iter().zip(triggers.iter().copied()) {
            if !short.region.is_full_frame() || report.partial_videos.contains_key(&short.path) {
                continue;
            }
            let count = short.samples.len();
            if short.duration > MAX_SHORT_SECONDS || count > MAX_SHORT_SAMPLES {
                earlier_targets += 1;
                if (MIN_SHORT_SAMPLES..=max_target_samples).contains(&count) {
                    // Large targets must not evict ordinary-sized candidates
                    // from the existing recent-target window.
                    let window = if count <= MAX_INDEX_SAMPLES {
                        &mut eligible_targets
                    } else {
                        &mut large_targets
                    };
                    if window.len() == MAX_TARGETS {
                        window.pop_front();
                    }
                    window.push_back(short);
                }
                continue;
            }
            if lost == 0 || (lost == 4) != severe || count < MIN_SHORT_SAMPLES {
                continue;
            }
            triggered_queries += 1;
            let large_count = large_targets
                .len()
                .min(MAX_TARGETS - eligible_targets.len());
            // Count each triggered query and excluded target only once, even
            // when its selected pairs are distributed over two size phases.
            if !large_only {
                stats.triggered_short_clips += 1;
                stats.partial_band_short_clips += usize::from(!severe);
                stats.skipped_target_pairs = stats
                    .skipped_target_pairs
                    .saturating_add(earlier_targets - eligible_targets.len() - large_count);
            }
            let (window, pair_count) = if large_only {
                (&large_targets, large_count)
            } else {
                (&eligible_targets, eligible_targets.len())
            };
            if triggered_queries > MAX_TRIGGERED_QUERIES {
                stats.skipped_budget_pairs = stats.skipped_budget_pairs.saturating_add(pair_count);
                continue;
            }
            for target in window.iter().rev().take(pair_count) {
                let short_path = short.path.as_path();
                let target_path = target.path.as_path();
                if short_path == target_path {
                    continue;
                }
                let pair = (short_path.max(target_path), short_path.min(target_path));
                // Baseline coalescing sorts by canonical pair. Keep the
                // baseline slice in place; only bounded new, distinct evidence
                // can be appended. This limits union work even in a pair with
                // many baseline alternatives.
                let lo = report
                    .matches
                    .partition_point(|m| (m.left.as_path(), m.right.as_path()) < pair);
                let hi = report
                    .matches
                    .partition_point(|m| (m.left.as_path(), m.right.as_path()) <= pair);
                if hi - lo > MAX_BASELINE_MATCHES_PER_PAIR {
                    stats.skipped_existing_pairs += 1;
                    continue;
                }
                // Each informative short sample can visit each long-target sample
                // at most once per orientation at each cadence, regardless of ties.
                let charge = count * target.samples.len() * VisualTransform::ALL.len() * cadences;
                if charge > budget
                    || verification_budget == 0
                    || recovered.len() == MAX_RETAINED_MATCHES
                {
                    stats.skipped_budget_pairs += 1;
                    continue;
                }
                budget -= charge;
                stats.charged_posting_visits += charge;
                stats.attempted_pairs += 1;
                stats.replayed_existing_pairs += usize::from(lo != hi);
                let mut trimmed = false;
                let mut pair_matches = Vec::new();
                // Dense first so a pathological result budget cannot discard it in
                // favor of 4 Hz evidence. Coalescing below still uses normal rules.
                for hz in [DENSE_HZ, STANDARD_HZ]
                    .into_iter()
                    .filter(|&hz| hz <= report.sampling_hz)
                {
                    trimmed |= replay_pair(
                        short,
                        target,
                        hz,
                        report.sampling_hz,
                        &mut pair_matches,
                        &mut stats,
                        &mut verification_budget,
                    );
                }
                // Coalesce the replay passes, but not the baseline. A replay
                // record duplicating baseline evidence must not replace it.
                let baseline = &mut report.matches[lo..hi];
                let mut additions = coalesce(pair_matches);
                let before = additions.len();
                additions.retain(|m| {
                    !baseline.iter().any(|r| {
                        // Do not discard ordinary full-frame evidence on
                        // account of a crop, overlay or rate-only candidate.
                        r.spatial_match == m.spatial_match
                            && r.left_region == m.left_region
                            && r.right_region == m.right_region
                            && r.overlay.is_none()
                            && r.temporal.rate == 1.0
                            && redundant_alignment(m, r)
                    })
                });
                stats.redundant_matches += before - additions.len();
                let room = MAX_RETAINED_MATCHES - recovered.len();
                if additions.len() > room {
                    additions.truncate(room);
                    trimmed = true;
                }
                // Only retained competing records update derived ambiguity;
                // original alignments and measured evidence stay unchanged.
                mark_competitors(baseline, &mut additions);
                if trimmed {
                    stats.truncated_pairs += 1;
                }
                recovered.extend(additions);
            }
        }
    }
    // Preserve baseline order. Sort only the new pairs for reproducibility.
    recovered.sort_by(|a, b| (&a.left, &a.right).cmp(&(&b.left, &b.right)));
    stats.added_matches = recovered.len();
    stats.verification_work = initial_verification_budget - verification_budget;
    report.matches.extend(recovered);
    stats
}

fn mark_competitors(baseline: &mut [IntervalMatch], additions: &mut [IntervalMatch]) {
    for addition in additions.iter_mut() {
        // Coalescing could have marked ambiguity with an addition now
        // discarded by the baseline comparison or result cap.
        addition.ambiguous = false;
        for existing in baseline.iter_mut() {
            if competing_alignment(existing, addition) {
                existing.ambiguous = true;
                addition.ambiguous = true;
            }
        }
    }
    for i in 0..additions.len() {
        for j in i + 1..additions.len() {
            if competing_alignment(&additions[i], &additions[j]) {
                additions[i].ambiguous = true;
                additions[j].ambiguous = true;
            }
        }
    }
}

fn replay_pair(
    short: &Clip,
    target: &Clip,
    hz: u32,
    decoded_hz: u32,
    matches: &mut Vec<IntervalMatch>,
    stats: &mut SaturationReplayReport,
    verification_budget: &mut usize,
) -> bool {
    let views = [
        ClipView::new(target, hz, decoded_hz),
        ClipView::new(short, hz, decoded_hz),
    ];
    stats.peak_view_bytes = stats.peak_view_bytes.max(
        views
            .iter()
            .map(|v| {
                v.samples.capacity() * std::mem::size_of::<&Sample>()
                    + v.informative.capacity() * std::mem::size_of::<bool>()
                    + v.blocks.capacity() * std::mem::size_of::<Blocks>()
            })
            .sum(),
    );
    let step = 1.0 / f64::from(hz);
    let Some(votes) = retrieve_votes(&views, step, MAX_INDEX_SAMPLES, stats) else {
        return true;
    };
    let mut hypotheses: Vec<_> = votes
        .into_iter()
        .map(|(vote, samples)| (vote, samples.count_ones()))
        .filter(|(_, n)| *n >= 6)
        .collect();
    hypotheses.sort_unstable_by_key(|&(vote, n)| (Reverse(n), vote));
    let truncated = hypotheses.len() > MAX_VERIFICATIONS_PER_PASS;
    for ((_, transform, bin), _) in hypotheses.into_iter().take(MAX_VERIFICATIONS_PER_PASS) {
        let offset = bin as f64 * step;
        let charge = verification_charge(&views[1], &views[0], offset, step);
        if charge > *verification_budget {
            return true;
        }
        *verification_budget -= charge;
        let mut verified = verify(&views[1], &views[0], transform, offset, hz);
        let room = MAX_RAW_MATCHES_PER_PAIR - matches.len();
        if verified.len() > room {
            verified.truncate(room);
            matches.extend(verified);
            return true;
        }
        matches.extend(verified);
    }
    truncated
}

// Each full-target vote is a set of supporting short-sample positions.
// A timestamp bin can occur on both sides of a shard boundary (especially
// with equal or nonuniform PTS). Union these masks, rather than adding
// separate shard counts, to preserve the ordinary per-sample vote rule.
// Only the temporary index is sharded; the verifier uses the original full
// views and therefore never crops or duplicates aligned evidence at seams.
fn retrieve_votes(
    views: &[ClipView<'_>; 2],
    step: f64,
    shard_size: usize,
    stats: &mut SaturationReplayReport,
) -> Option<BTreeMap<Vote, u64>> {
    debug_assert!(views[1].samples.len() <= MAX_SHORT_SAMPLES);
    debug_assert!(shard_size > 0);
    let mut votes = BTreeMap::<Vote, u64>::new();
    for begin in (0..views[0].samples.len()).step_by(shard_size) {
        let end = (begin + shard_size).min(views[0].samples.len());
        let mut index = Index::new();
        // Every key contains at most one posting per informative sample.
        // Store global sample positions into the unchanged complete view.
        for pos in begin..end {
            if views[0].informative[pos] {
                for key in views[0].blocks[pos].keys() {
                    index.entry(key).or_default().push((0, pos));
                }
            }
        }
        stats.peak_index_bytes = stats.peak_index_bytes.max(
            index
                .values()
                .map(|bucket| bucket.capacity() * std::mem::size_of::<Posting>())
                .sum(),
        );
        let mut query = QueryIndex::new(&index, views, 1);
        query.limit = shard_size;
        let mut pass_stats = MatchingStats::default();
        for i in 0..views[1].samples.len() {
            if views[1].informative[i] {
                for vote in votes_for_sample(i, 1, views, &query, step, &mut pass_stats) {
                    if votes.len() == MAX_VOTE_BINS && !votes.contains_key(&vote) {
                        stats.posting_visits += pass_stats.posting_candidates;
                        return None;
                    }
                    *votes.entry(vote).or_default() |= 1_u64 << i;
                }
            }
        }
        stats.posting_visits += pass_stats.posting_candidates;
    }
    Some(votes)
}

// Charge all short-sample visits and all candidate target positions in the
// verifier's actual floating-point windows. This also covers duplicate or
// nonuniform decoded PTS; assume neither one frame per tick nor smooth gaps.
fn verification_charge(
    short: &ClipView<'_>,
    target: &ClipView<'_>,
    offset: f64,
    step: f64,
) -> usize {
    short.samples.len()
        + short
            .samples
            .iter()
            .map(|sample| {
                let center = sample.time + offset;
                let lo = target.samples.partition_point(|s| s.time < center - step);
                let hi = target.samples.partition_point(|s| s.time <= center + step);
                hi.saturating_sub(lo)
            })
            .sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shards_union_support_without_double_counting_duplicate_pts() {
        let frame = std::array::from_fn(|i| (i * 37) as u8);
        let make = |path: &str, times: &[f64]| Clip {
            path: path.into(),
            duration: 10.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: times.iter().map(|&time| Sample { time, frame }).collect(),
        };
        let target = make("a", &[0.0, 0.0, 0.0, 0.125]);
        let short = make("b", &[0.0, 0.125]);
        let views = [
            ClipView::new(&target, DENSE_HZ, DENSE_HZ),
            ClipView::new(&short, DENSE_HZ, DENSE_HZ),
        ];
        let mut reference_stats = SaturationReplayReport::default();
        let reference = retrieve_votes(&views, 0.125, 4, &mut reference_stats).unwrap();
        for size in [1, 2, 3] {
            let mut stats = SaturationReplayReport::default();
            let actual = retrieve_votes(&views, 0.125, size, &mut stats).unwrap();
            assert_eq!(actual, reference);
            assert_eq!(actual[&(0, VisualTransform::Identity, 0)], 0b11);
            assert_eq!(stats.posting_visits, reference_stats.posting_visits);
            assert!(stats.peak_index_bytes <= reference_stats.peak_index_bytes);
        }
    }

    #[test]
    fn verifier_charge_counts_clustered_timestamps_in_the_actual_window() {
        let make = |times: Vec<f64>| Clip {
            path: "test".into(),
            duration: 10.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: times
                .into_iter()
                .map(|time| Sample {
                    time,
                    frame: [0; BYTES],
                })
                .collect(),
        };
        let short = make(vec![0.0, 0.125]);
        let target = make([vec![0.875], vec![1.0; 100], vec![1.25, 4.0]].concat());
        let short = ClipView::new(&short, DENSE_HZ, DENSE_HZ);
        let target = ClipView::new(&target, DENSE_HZ, DENSE_HZ);
        assert_eq!(verification_charge(&short, &target, 1.0, 0.125), 204);
    }
}
