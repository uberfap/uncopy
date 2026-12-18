//! Narrow opt-in recovery for saturated ordinary RGB postings.
use super::*;
use std::cmp::Reverse;
use std::collections::VecDeque;

const MAX_SHORT_SAMPLES: usize = 64;
const MAX_SHORT_SECONDS: f64 = 8.0;
const MAX_TARGET_SAMPLES: usize = 4096;
const MAX_TARGETS: usize = 16;
const MAX_TRIGGERED_QUERIES: usize = 32;
const MAX_POSTING_VISITS: usize = 12_000_000;
const MAX_VERIFICATION_WORK: usize = 750_000;
const MAX_VOTE_BINS: usize = 32_768;
const MAX_VERIFICATIONS_PER_PASS: usize = 64;
const MAX_RAW_MATCHES_PER_PAIR: usize = 64;
const MAX_RAW_MATCHES: usize = 128;

/// The replay is a bounded addition, not a completeness guarantee. Ordinary
/// suppression and matching counters remain unchanged.
#[derive(Debug, Default)]
pub struct SaturationReplayReport {
    /// Complete full-frame short clips that lost all four bands in at least one orientation.
    pub triggered_short_clips: usize,
    pub attempted_pairs: usize,
    /// Earlier long-target pairs outside the retained target window or size limit.
    pub skipped_target_pairs: usize,
    /// Pairs left unchanged because the baseline already found visual evidence.
    pub skipped_existing_pairs: usize,
    /// Pairs skipped by the short-clip or scan-wide work limits.
    pub skipped_budget_pairs: usize,
    /// Attempts with unfinished retrieval, verification or result collection.
    pub truncated_pairs: usize,
    /// Unique eligible postings reached by replay (separate from ordinary search).
    pub posting_visits: u64,
    /// Total admitted short-sample and target-window work before verification.
    pub verification_work: usize,
    pub added_matches: usize,
    /// Ordinary RGB search suppressed some postings; omitted evidence remains unknown.
    pub unresolved: bool,
}

pub(in crate::excerpts) fn recover_saturation(
    clips: &[Clip],
    triggers: &[bool],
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
    triggers: &[bool],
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
    if !triggers.contains(&true) {
        return stats;
    }

    let mut eligible_targets = VecDeque::with_capacity(MAX_TARGETS);
    let mut earlier_targets: usize = 0;
    let mut recovered = Vec::new();
    let initial_verification_budget = verification_budget;
    let cadences = usize::from(report.sampling_hz >= DENSE_HZ) + 1;
    for (short, triggered) in clips.iter().zip(triggers.iter().copied()) {
        if !short.region.is_full_frame() || report.partial_videos.contains_key(&short.path) {
            continue;
        }
        let count = short.samples.len();
        if short.duration > MAX_SHORT_SECONDS || count > MAX_SHORT_SAMPLES {
            earlier_targets += 1;
            if count > MAX_SHORT_SAMPLES && count <= MAX_TARGET_SAMPLES {
                if eligible_targets.len() == MAX_TARGETS {
                    eligible_targets.pop_front();
                }
                eligible_targets.push_back(short);
            }
            continue;
        }
        if !triggered || count < 8 {
            continue;
        }
        stats.triggered_short_clips += 1;
        stats.skipped_target_pairs = stats
            .skipped_target_pairs
            .saturating_add(earlier_targets - eligible_targets.len());
        if stats.triggered_short_clips > MAX_TRIGGERED_QUERIES {
            stats.skipped_budget_pairs = stats
                .skipped_budget_pairs
                .saturating_add(eligible_targets.len());
            continue;
        }
        for target in eligible_targets.iter().rev() {
            let short_path = short.path.as_path();
            let target_path = target.path.as_path();
            if short_path == target_path {
                continue;
            }
            let pair = (short_path.max(target_path), short_path.min(target_path));
            // Baseline `coalesce` sorted by canonical path pair. Protect all
            // of its evidence, including its selected cadence and rank.
            if report
                .matches
                .binary_search_by(|m| (m.left.as_path(), m.right.as_path()).cmp(&pair))
                .is_ok()
            {
                stats.skipped_existing_pairs += 1;
                continue;
            }
            // Each informative short sample can visit each long-target sample
            // at most once per orientation at each cadence, regardless of ties.
            let charge = count * target.samples.len() * VisualTransform::ALL.len() * cadences;
            if charge > budget || verification_budget == 0 || recovered.len() == MAX_RAW_MATCHES {
                stats.skipped_budget_pairs += 1;
                continue;
            }
            budget -= charge;
            stats.attempted_pairs += 1;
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
                    &mut stats.posting_visits,
                    &mut verification_budget,
                );
            }
            let room = MAX_RAW_MATCHES - recovered.len();
            if pair_matches.len() > room {
                pair_matches.truncate(room);
                trimmed = true;
            }
            if trimmed {
                stats.truncated_pairs += 1;
            }
            recovered.extend(pair_matches);
        }
    }
    // Coalesce replay pairs on their own. Never replace or re-coalesce the
    // baseline. Ranking runs per pair after this append.
    let recovered = coalesce(recovered);
    stats.added_matches = recovered.len();
    stats.verification_work = initial_verification_budget - verification_budget;
    report.matches.extend(recovered);
    stats
}

fn replay_pair(
    short: &Clip,
    target: &Clip,
    hz: u32,
    decoded_hz: u32,
    matches: &mut Vec<IntervalMatch>,
    posting_visits: &mut u64,
    verification_budget: &mut usize,
) -> bool {
    let views = [
        ClipView::new(target, hz, decoded_hz),
        ClipView::new(short, hz, decoded_hz),
    ];
    let mut index = Index::new();
    // A one-target index bounded by MAX_TARGET_SAMPLES can keep every posting.
    // Reuse the original short-query verifier direction and voting semantics.
    insert_limited(&mut index, 0, &views[0], MAX_TARGET_SAMPLES);
    let mut query = QueryIndex::new(&index, &views, 1);
    query.limit = MAX_TARGET_SAMPLES;
    let step = 1.0 / f64::from(hz);
    let mut votes = BTreeMap::<Vote, usize>::new();
    let mut pass_stats = MatchingStats::default();
    for i in 0..views[1].samples.len() {
        if views[1].informative[i] {
            for vote in votes_for_sample(i, 1, &views, &query, step, &mut pass_stats) {
                if votes.len() == MAX_VOTE_BINS && !votes.contains_key(&vote) {
                    *posting_visits += pass_stats.posting_candidates;
                    return true;
                }
                *votes.entry(vote).or_default() += 1;
            }
        }
    }
    *posting_visits += pass_stats.posting_candidates;
    let mut hypotheses: Vec<_> = votes.into_iter().filter(|(_, n)| *n >= 6).collect();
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
