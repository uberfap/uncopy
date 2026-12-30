//! Bounded opt-in recovery for saturated ordinary RGB postings.
use super::*;
use std::cmp::Reverse;
use std::collections::VecDeque;
mod anchors;
#[cfg(test)]
use anchors::retrieve_exact_votes_with;
use anchors::{
    exact_anchor_setup_charge, retrieve_exact_votes, retrieve_texture_votes,
    texture_anchor_setup_charge,
};

const MIN_SHORT_SAMPLES: usize = 8;
const MAX_SHORT_SAMPLES: usize = 64;
const MAX_SHORT_SECONDS: f64 = 8.0;
// Bound each temporary posting index, not the complete target. Full-cadence
// views stay intact for timestamp verification across shard boundaries.
const MAX_INDEX_SAMPLES: usize = 16_384;
// Longer queries may use the same bounded view size as one target index.
// Retrieval still processes disjoint blocks of at most MAX_SHORT_SAMPLES.
const MAX_LONG_QUERY_SAMPLES: usize = MAX_INDEX_SAMPLES;
const BAND_KEYS_PER_SAMPLE: usize = 4;
const LOOKUP_SLOTS: usize = 1 << 14;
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
    /// Suppressed complete full-frame longer clips considered in the final phase.
    pub triggered_long_clips: usize,
    /// Triggered longer clips losing one to three bands in an orientation.
    pub partial_band_long_clips: usize,
    /// Triggered longer clips above the explicit query sample ceiling.
    pub skipped_long_queries: usize,
    pub attempted_pairs: usize,
    /// Subset of attempted pairs whose query is a longer clip.
    pub attempted_long_pairs: usize,
    /// Longer pairs admitted in the final, histogram-bounded budget phase.
    pub attempted_histogram_pairs: usize,
    /// Budget-skipped longer pairs for which a histogram was actually built.
    pub histogram_probes: usize,
    /// Exact decoded-frame anchor attempts, including budget-skipped and
    /// previously admitted truncated coarse pairs.
    pub attempted_exact_anchor_pairs: usize,
    /// Exact-anchor attempts with short queries.
    pub attempted_short_exact_anchor_pairs: usize,
    /// Residual exact-anchor passes on previously attempted but truncated coarse pairs.
    pub attempted_truncated_exact_anchor_pairs: usize,
    /// Residual texture-anchor passes on previously attempted truncated coarse pairs.
    pub attempted_truncated_texture_anchor_pairs: usize,
    /// Repeat anchor passes themselves truncated after coarse admission.
    pub truncated_residual_anchor_passes: usize,
    /// Existing scan-budget work charged for exact-anchor setup and hashing.
    pub charged_exact_anchor_setup_work: usize,
    /// Anchor setup work for short queries, not included in long setup work.
    pub charged_short_anchor_setup_work: usize,
    /// Exact-anchor target positions actually visited (included in posting_visits).
    pub exact_anchor_posting_visits: u64,
    /// Subsequent texture-anchor passes over pairs already attempted with
    /// exact anchors (separate from the distinct attempted-pair count).
    pub attempted_texture_anchor_pairs: usize,
    /// Texture attempts whose retrieval/verification/result cap was reached.
    pub truncated_texture_anchor_pairs: usize,
    /// Texture anchor setup included in the existing scan-wide work budget.
    pub charged_texture_anchor_setup_work: usize,
    /// Texture-anchor candidate positions visited (included in posting_visits).
    pub texture_anchor_posting_visits: u64,
    /// Anchor hypotheses whose identical complete verification already ran
    /// in this pair's earlier coarse or exact-anchor pass.
    pub reused_anchor_hypotheses: usize,
    /// Replay-only ordinary-qualified runs withheld for inconsistent signed
    /// fine temporal change, before adding any interval records.
    pub rejected_fine_motion_runs: usize,
    /// Earlier long-target pairs outside the retained target window or size limit.
    pub skipped_target_pairs: usize,
    /// Pairs with too many baseline records for bounded comparison.
    pub skipped_existing_pairs: usize,
    /// Attempted pairs already containing baseline evidence.
    pub replayed_existing_pairs: usize,
    /// Coalesced replay alignments shadowed by existing baseline evidence.
    pub redundant_matches: usize,
    /// Pairs skipped by the query or scan-wide work limits.
    pub skipped_budget_pairs: usize,
    /// Attempts with unfinished retrieval, verification or result collection.
    pub truncated_pairs: usize,
    /// Unique eligible postings reached by replay (separate from ordinary search).
    pub posting_visits: u64,
    /// Conservative pairwise work charged against the scan-wide posting limit.
    pub charged_posting_visits: usize,
    /// Included conservative setup, indexing and lookup overhead for longer queries.
    pub charged_long_setup_work: usize,
    /// Included work for full-decoded-cadence histogram probes, even if a pair
    /// is still unaffordable. This is not a separate budget.
    pub charged_histogram_probe_work: usize,
    /// Largest estimated isolated posting and sample-view buffers, respectively.
    /// These exclude hash table overhead, query votes and existing fingerprints.
    pub peak_index_bytes: usize,
    pub peak_view_bytes: usize,
    /// Total admitted query-sample and target-window work before verification.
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
            .any(|m| m.suppressed_lookups != 0 || m.rejected_fine_motion_runs != 0),
        ..Default::default()
    };
    if !triggers.iter().any(|&lost| lost != 0) {
        return stats;
    }

    let mut recovered = Vec::new();
    // Each admitted longer query has at most MAX_TARGETS earlier candidates.
    // Reconsider budget-skipped ones only after ALL previous replay phases.
    let mut deferred = Vec::new();
    let mut short_anchor_deferred = Vec::new();
    // At most MAX_TRIGGERED_QUERIES × MAX_TARGETS ledgers, with at most
    // two cadences × MAX_VERIFICATIONS_PER_PASS completed hypotheses each.
    // These are only reconsidered after every established replay phase.
    let mut truncated_deferred = Vec::new();
    let initial_verification_budget = verification_budget;
    let cadences = usize::from(report.sampling_hz >= DENSE_HZ) + 1;
    // Keep the original worst-case target ceiling, even for the final
    // histogram pass. Use the fixed scan cap, not the currently remaining
    // budget, so exhausted eligible pairs contribute to the budget-skip count.
    let max_target_samples =
        MAX_POSTING_VISITS / (MIN_SHORT_SAMPLES * VisualTransform::ALL.len() * cadences);
    // Preserve the entire old target-size pass order, including its severe
    // then partial-loss priority, before spending any budget on large pairs.
    // Otherwise an early expensive large pair could hide a later excerpt
    // that the previous bounded replay already recovered.
    let mut triggered_queries = 0;
    for (long_query, large_only, severe) in [
        (false, false, true),
        (false, false, false),
        (false, true, true),
        (false, true, false),
        (true, false, true),
        (true, false, false),
    ] {
        if severe {
            // Longer queries use only the global query slots left after all
            // four legacy phases, even if an old query had no eligible target.
            triggered_queries = if long_query {
                stats.triggered_short_clips.min(MAX_TRIGGERED_QUERIES)
            } else {
                0
            };
        }
        let mut eligible_targets = VecDeque::<&Clip>::with_capacity(MAX_TARGETS);
        let mut large_targets = VecDeque::<&Clip>::with_capacity(MAX_TARGETS);
        let mut earlier_targets: usize = 0;
        for (short, lost) in clips.iter().zip(triggers.iter().copied()) {
            if !short.region.is_full_frame() || report.partial_videos.contains_key(&short.path) {
                continue;
            }
            let count = short.samples.len();
            let longer = short.duration > MAX_SHORT_SECONDS || count > MAX_SHORT_SAMPLES;
            let triggered = longer == long_query
                && lost != 0
                && (lost == 4) == severe
                && count >= MIN_SHORT_SAMPLES;
            // A longer clip can be a query and a target. Capture its earlier
            // target window BEFORE admitting it for subsequent queries, so
            // it cannot evict an older target or match itself.
            let ordinary_count = eligible_targets.len();
            let large_count = large_targets.len().min(MAX_TARGETS - ordinary_count);
            let prior_targets = earlier_targets;
            let targets: Vec<_> = if !triggered {
                Vec::new()
            } else if long_query {
                eligible_targets
                    .iter()
                    .rev()
                    .chain(large_targets.iter().rev())
                    .take(MAX_TARGETS)
                    .copied()
                    .collect()
            } else if large_only {
                large_targets
                    .iter()
                    .rev()
                    .take(large_count)
                    .copied()
                    .collect()
            } else {
                eligible_targets.iter().rev().copied().collect()
            };
            if longer {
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
            }
            if !triggered {
                continue;
            }
            triggered_queries += 1;
            // Count each triggered query and excluded target only once, even
            // when its selected pairs are distributed over legacy size phases.
            if !large_only {
                if long_query {
                    stats.triggered_long_clips += 1;
                    stats.partial_band_long_clips += usize::from(!severe);
                    stats.skipped_long_queries += usize::from(count > MAX_LONG_QUERY_SAMPLES);
                } else {
                    stats.triggered_short_clips += 1;
                    stats.partial_band_short_clips += usize::from(!severe);
                }
                stats.skipped_target_pairs = stats
                    .skipped_target_pairs
                    .saturating_add(prior_targets - ordinary_count - large_count);
            }
            if triggered_queries > MAX_TRIGGERED_QUERIES
                || (long_query && count > MAX_LONG_QUERY_SAMPLES)
            {
                stats.skipped_budget_pairs =
                    stats.skipped_budget_pairs.saturating_add(targets.len());
                continue;
            }
            for target in targets {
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
                if verification_budget == 0 || recovered.len() == MAX_RETAINED_MATCHES {
                    stats.skipped_budget_pairs += 1;
                    continue;
                }
                let charge = pair_charge(count, target.samples.len(), cadences, long_query);
                let Some((charge, setup)) = charge.filter(|&(charge, _)| charge <= budget) else {
                    stats.skipped_budget_pairs += 1;
                    if long_query {
                        deferred.push((short, target, lo..hi));
                    } else {
                        short_anchor_deferred.push((short, target, lo..hi, false));
                    }
                    continue;
                };
                budget -= charge;
                stats.charged_posting_visits += charge;
                stats.charged_long_setup_work += setup;
                stats.attempted_long_pairs += usize::from(long_query);
                let mut tested = BTreeSet::new();
                let trimmed = replay_admitted_pair(
                    short,
                    target,
                    report,
                    lo..hi,
                    &mut recovered,
                    &mut stats,
                    &mut ReplayBudget {
                        verification: &mut verification_budget,
                        anchor: None,
                        tested: Some(&mut tested),
                        already_attempted: false,
                    },
                );
                if trimmed {
                    truncated_deferred.push((short, target, lo..hi, long_query, tested));
                }
            }
        }
    }
    // A conservative histogram of the actual band memberships can be far
    // tighter than all query × target sample pairs at all eight orientations.
    // Pay for each probe before running it, including probes that still fail
    // admission. Never take budget away from any preceding replay attempt.
    let mut exact_deferred = Vec::new();
    for (short, target, baseline) in deferred {
        if verification_budget == 0 || recovered.len() == MAX_RETAINED_MATCHES {
            break;
        }
        let count = short.samples.len();
        let target_count = target.samples.len();
        let Some(probe) = histogram_probe_charge(count, target_count) else {
            continue;
        };
        let Some(setup) = long_setup_charge(count, target_count, cadences) else {
            continue;
        };
        // If even zero postings cannot fit, no descriptor work is justified.
        if probe.checked_add(setup).is_none_or(|cost| cost > budget) {
            exact_deferred.push((short, target, baseline, true));
            continue;
        }
        budget -= probe;
        stats.histogram_probes += 1;
        stats.charged_posting_visits += probe;
        stats.charged_histogram_probe_work += probe;
        stats.charged_long_setup_work += probe;
        let Some(posting) = histogram_posting_bound(short, target, cadences) else {
            exact_deferred.push((short, target, baseline, true));
            continue;
        };
        let Some(charge) = posting.checked_add(setup).filter(|&cost| cost <= budget) else {
            exact_deferred.push((short, target, baseline, true));
            continue;
        };
        budget -= charge;
        stats.charged_posting_visits += charge;
        stats.charged_long_setup_work += setup;
        stats.skipped_budget_pairs -= 1;
        stats.attempted_long_pairs += 1;
        stats.attempted_histogram_pairs += 1;
        let mut tested = BTreeSet::new();
        let trimmed = replay_admitted_pair(
            short,
            target,
            report,
            baseline.clone(),
            &mut recovered,
            &mut stats,
            &mut ReplayBudget {
                verification: &mut verification_budget,
                anchor: None,
                tested: Some(&mut tested),
                already_attempted: false,
            },
        );
        if trimmed {
            truncated_deferred.push((short, target, baseline, true, tested));
        }
    }
    // Last, a narrower retrieval method can still find exact decoded-frame
    // anchors when coarse-band posting unions exceed the remaining budget.
    // No earlier admitted pair loses any work. The original, full RGB
    // verifier remains the only source of retained alignment evidence.
    // Keep already validated long-anchor priority; short pairs previously
    // skipped by the old worst-case charge use only unused residual budget.
    exact_deferred.extend(short_anchor_deferred);
    let mut texture_deferred = Vec::new();
    for (short, target, baseline, long_query) in exact_deferred {
        if verification_budget == 0 || recovered.len() == MAX_RETAINED_MATCHES {
            break;
        }
        let Some(setup) =
            exact_anchor_setup_charge(short.samples.len(), target.samples.len(), cadences)
                .filter(|&cost| cost <= budget)
        else {
            continue;
        };
        budget -= setup;
        stats.charged_posting_visits += setup;
        if long_query {
            stats.charged_long_setup_work += setup;
        } else {
            stats.charged_short_anchor_setup_work += setup;
        }
        stats.charged_exact_anchor_setup_work += setup;
        stats.skipped_budget_pairs -= 1;
        stats.attempted_long_pairs += usize::from(long_query);
        stats.attempted_exact_anchor_pairs += 1;
        stats.attempted_short_exact_anchor_pairs += usize::from(!long_query);
        let mut tested = BTreeSet::new();
        replay_admitted_pair(
            short,
            target,
            report,
            baseline.clone(),
            &mut recovered,
            &mut stats,
            &mut ReplayBudget {
                verification: &mut verification_budget,
                anchor: Some((AnchorKind::Exact, &mut budget)),
                tested: Some(&mut tested),
                already_attempted: false,
            },
        );
        texture_deferred.push((short, target, baseline, long_query, tested));
    }
    // Exact equality does not survive many encodes. Only after ALL exact
    // attempts, reconsider their pairs through an independent fine-texture
    // index, still requiring the original ordinary RGB retrieval gates.
    // Previously recovered evidence is never replaced by this extra pass.
    for (short, target, baseline, long_query, mut tested) in texture_deferred {
        if verification_budget == 0 || recovered.len() == MAX_RETAINED_MATCHES {
            break;
        }
        let Some(setup) =
            texture_anchor_setup_charge(short.samples.len(), target.samples.len(), cadences)
                .filter(|&cost| cost <= budget)
        else {
            continue;
        };
        budget -= setup;
        stats.charged_posting_visits += setup;
        if long_query {
            stats.charged_long_setup_work += setup;
        } else {
            stats.charged_short_anchor_setup_work += setup;
        }
        stats.charged_texture_anchor_setup_work += setup;
        stats.attempted_texture_anchor_pairs += 1;
        replay_admitted_pair(
            short,
            target,
            report,
            baseline,
            &mut recovered,
            &mut stats,
            &mut ReplayBudget {
                verification: &mut verification_budget,
                anchor: Some((AnchorKind::Texture, &mut budget)),
                tested: Some(&mut tested),
                already_attempted: false,
            },
        );
    }
    // A fully affordable coarse pair can still truncate at its vote-bin,
    // verification or result cap. Low-amplitude independent backgrounds
    // can tie many earlier offsets ahead of a true late excerpt. Try the
    // existing narrower anchor generators using only unused residual work;
    // completed coarse hypotheses are not verified twice. Keep all previous
    // priorities and preserve every already retained measurement.
    let mut residual_texture = Vec::new();
    for (short, target, baseline, long_query, mut tested) in truncated_deferred {
        if verification_budget == 0 || recovered.len() == MAX_RETAINED_MATCHES {
            break;
        }
        let Some(setup) =
            exact_anchor_setup_charge(short.samples.len(), target.samples.len(), cadences)
                .filter(|&cost| cost <= budget)
        else {
            continue;
        };
        budget -= setup;
        stats.charged_posting_visits += setup;
        if long_query {
            stats.charged_long_setup_work += setup;
        } else {
            stats.charged_short_anchor_setup_work += setup;
        }
        stats.charged_exact_anchor_setup_work += setup;
        stats.attempted_exact_anchor_pairs += 1;
        stats.attempted_short_exact_anchor_pairs += usize::from(!long_query);
        stats.attempted_truncated_exact_anchor_pairs += 1;
        replay_admitted_pair(
            short,
            target,
            report,
            baseline.clone(),
            &mut recovered,
            &mut stats,
            &mut ReplayBudget {
                verification: &mut verification_budget,
                anchor: Some((AnchorKind::Exact, &mut budget)),
                tested: Some(&mut tested),
                already_attempted: true,
            },
        );
        residual_texture.push((short, target, baseline, long_query, tested));
    }
    for (short, target, baseline, long_query, mut tested) in residual_texture {
        if verification_budget == 0 || recovered.len() == MAX_RETAINED_MATCHES {
            break;
        }
        let Some(setup) =
            texture_anchor_setup_charge(short.samples.len(), target.samples.len(), cadences)
                .filter(|&cost| cost <= budget)
        else {
            continue;
        };
        budget -= setup;
        stats.charged_posting_visits += setup;
        if long_query {
            stats.charged_long_setup_work += setup;
        }
        stats.charged_texture_anchor_setup_work += setup;
        stats.attempted_texture_anchor_pairs += 1;
        stats.attempted_truncated_texture_anchor_pairs += 1;
        replay_admitted_pair(
            short,
            target,
            report,
            baseline,
            &mut recovered,
            &mut stats,
            &mut ReplayBudget {
                verification: &mut verification_budget,
                anchor: Some((AnchorKind::Texture, &mut budget)),
                tested: Some(&mut tested),
                already_attempted: true,
            },
        );
    }
    // Preserve baseline order. Sort only the new pairs for reproducibility.
    recovered.sort_by(|a, b| (&a.left, &a.right).cmp(&(&b.left, &b.right)));
    stats.added_matches = recovered.len();
    stats.verification_work = initial_verification_budget - verification_budget;
    report.matches.extend(recovered);
    stats
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnchorKind {
    Exact,
    Texture,
}

struct ReplayBudget<'a> {
    verification: &'a mut usize,
    anchor: Option<(AnchorKind, &'a mut usize)>,
    tested: Option<&'a mut BTreeSet<(u32, VisualTransform, i64)>>,
    already_attempted: bool,
}

fn replay_admitted_pair(
    short: &Clip,
    target: &Clip,
    report: &mut ExcerptReport,
    baseline: std::ops::Range<usize>,
    recovered: &mut Vec<IntervalMatch>,
    stats: &mut SaturationReplayReport,
    limits: &mut ReplayBudget<'_>,
) -> bool {
    let texture_pass = limits
        .anchor
        .as_ref()
        .is_some_and(|(kind, _)| *kind == AnchorKind::Texture);
    if !texture_pass && !limits.already_attempted {
        stats.attempted_pairs += 1;
        stats.replayed_existing_pairs += usize::from(!baseline.is_empty());
    }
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
            stats,
            limits,
        );
    }
    // Coalesce the replay passes, but not the baseline. A replay
    // record duplicating baseline evidence must not replace it.
    let baseline = &mut report.matches[baseline];
    let mut additions = coalesce(pair_matches);
    let before = additions.len();
    additions.retain(|m| {
        !baseline.iter().chain(recovered.iter()).any(|r| {
            // Do not discard ordinary full-frame evidence on account of a
            // crop, overlay, rate-only candidate or different file pair.
            // A second anchor pass must also preserve the original retained
            // exact-anchor measurements and distinct repeat occurrences.
            r.left == m.left
                && r.right == m.right
                && r.spatial_match == m.spatial_match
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
    // Previous recovered records were not part of the ordinary baseline
    // slice. Only same-pair retained alternatives can mark ambiguity.
    for new in &mut additions {
        for existing in recovered.iter_mut() {
            if new.left == existing.left
                && new.right == existing.right
                && competing_alignment(new, existing)
            {
                new.ambiguous = true;
                existing.ambiguous = true;
            }
        }
    }
    if trimmed {
        if limits.already_attempted {
            stats.truncated_residual_anchor_passes += 1;
        }
        if texture_pass {
            stats.truncated_texture_anchor_pairs += 1;
        } else if !limits.already_attempted {
            stats.truncated_pairs += 1;
        }
    }
    recovered.extend(additions);
    trimmed
}

// Each informative query sample can visit each target sample at most once
// per orientation and cadence, irrespective of posting ties or block seams.
// Legacy pairs retain exactly their prior envelope. Longer queries also pay
// for full views, per-block target index rebuilds, lookup table initialization
// and fill, and oriented per-query-sample lookups per shard. Counts use the
// decoded (largest) sample counts at every cadence, and checked arithmetic.
fn pair_charge(
    query_count: usize,
    target_count: usize,
    cadences: usize,
    long_query: bool,
) -> Option<(usize, usize)> {
    let posting = query_count
        .checked_mul(target_count)?
        .checked_mul(VisualTransform::ALL.len())?
        .checked_mul(cadences)?;
    if !long_query {
        return Some((posting, 0));
    }
    let setup = long_setup_charge(query_count, target_count, cadences)?;
    Some((posting.checked_add(setup)?, setup))
}

fn long_setup_charge(query_count: usize, target_count: usize, cadences: usize) -> Option<usize> {
    let blocks = query_count.div_ceil(MAX_SHORT_SAMPLES);
    let shards = target_count.div_ceil(MAX_INDEX_SAMPLES);
    let per_block = target_count
        .checked_mul(BAND_KEYS_PER_SAMPLE)?
        .checked_add(shards.checked_mul(2 * LOOKUP_SLOTS)?)?;
    let lookup_work = query_count
        .checked_mul(shards)?
        .checked_mul(VisualTransform::ALL.len())?
        .checked_mul(BAND_KEYS_PER_SAMPLE)?;
    query_count
        .checked_add(target_count)?
        .checked_add(blocks.checked_mul(per_block)?)?
        .checked_add(lookup_work)?
        .checked_mul(cadences)
}

// One full-cadence sample preparation per frame, fixed histogram zeroing,
// four target counts per sample and 32 oriented lookups per query sample.
// As with the preceding setup model, units are conservative position/lookup
// work estimates, not a CPU instruction count or runtime guarantee.
fn histogram_probe_charge(query_count: usize, target_count: usize) -> Option<usize> {
    LOOKUP_SLOTS
        .checked_add(target_count.checked_mul(1 + BAND_KEYS_PER_SAMPLE)?)?
        .checked_add(
            query_count.checked_mul(1 + VisualTransform::ALL.len() * BAND_KEYS_PER_SAMPLE)?,
        )
}

// For each full-decoded-cadence informative query position and orientation,
// the union of its four sorted posting lists has size at most both the sum
// of the four bucket lengths and the number of informative target positions.
// Shards partition positions, so no shard can increase the overall union.
// Every lower-cadence view is a subset of the decoded samples (with the same
// information gate and blocks). Multiplication by the number of decoded
// cadences therefore also bounds the sum of ALL unique posting visits.
fn histogram_posting_bound(short: &Clip, target: &Clip, cadences: usize) -> Option<usize> {
    let mut frequencies = vec![0_usize; LOOKUP_SLOTS];
    let mut informative_target = 0;
    for sample in &target.samples {
        if informative(&sample.frame) {
            informative_target += 1;
            for key in Blocks::new(&sample.frame).keys() {
                frequencies[usize::from(key)] += 1;
            }
        }
    }
    let mut posting = 0_usize;
    for sample in &short.samples {
        if informative(&sample.frame) {
            let blocks = Blocks::new(&sample.frame);
            for transform in VisualTransform::ALL {
                let sum: usize = blocks
                    .oriented(transform)
                    .keys()
                    .iter()
                    .map(|&key| frequencies[usize::from(key)])
                    .sum();
                posting = posting.checked_add(sum.min(informative_target))?;
            }
        }
    }
    posting.checked_mul(cadences)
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
    limits: &mut ReplayBudget<'_>,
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
    let votes = match limits.anchor.as_mut() {
        Some((AnchorKind::Exact, budget)) => retrieve_exact_votes(&views, step, stats, budget),
        Some((AnchorKind::Texture, budget)) => retrieve_texture_votes(&views, step, stats, budget),
        None => retrieve_votes(&views, step, MAX_INDEX_SAMPLES, MAX_SHORT_SAMPLES, stats),
    };
    let Some(votes) = votes else {
        return true;
    };
    let mut hypotheses: Vec<_> = votes.into_iter().filter(|(_, n)| *n >= 6).collect();
    if let Some(tested) = limits.tested.as_deref() {
        let before = hypotheses.len();
        // Identical clips, cadence, orientation and offset imply precisely
        // the same verifier input; no second verification can add evidence.
        // An earlier raw-result truncation does not enter this set.
        hypotheses.retain(|&((_, transform, bin), _)| !tested.contains(&(hz, transform, bin)));
        stats.reused_anchor_hypotheses += before - hypotheses.len();
    }
    hypotheses.sort_unstable_by_key(|&(vote, n)| (Reverse(n), vote));
    let truncated = hypotheses.len() > MAX_VERIFICATIONS_PER_PASS;
    for ((_, transform, bin), _) in hypotheses.into_iter().take(MAX_VERIFICATIONS_PER_PASS) {
        let offset = bin as f64 * step;
        let charge = verification_charge(&views[1], &views[0], offset, step);
        if charge > *limits.verification {
            return true;
        }
        *limits.verification -= charge;
        let rejected = std::cell::Cell::new(0);
        let mut verified = verify_mode(
            &views[1],
            &views[0],
            transform,
            offset,
            hz,
            VerifyMode::Replay(&rejected),
        );
        stats.rejected_fine_motion_runs += rejected.get();
        let room = MAX_RAW_MATCHES_PER_PAIR - matches.len();
        if verified.len() > room {
            verified.truncate(room);
            matches.extend(verified);
            return true;
        }
        if let Some(tested) = limits.tested.as_deref_mut() {
            tested.insert((hz, transform, bin));
        }
        matches.extend(verified);
    }
    truncated
}

// For each disjoint query block, a vote records supporting query positions
// in a u64. A timestamp bin can occur on both sides of a target shard seam
// (including duplicate/nonuniform PTS), so union masks across ALL target
// shards before adding the block's popcount to the full-query support count.
// Blocks are disjoint positions, not cropped/rebased clips. The verifier
// sees complete original views and original global timestamps.
fn retrieve_votes(
    views: &[ClipView<'_>; 2],
    step: f64,
    shard_size: usize,
    query_block_size: usize,
    stats: &mut SaturationReplayReport,
) -> Option<BTreeMap<Vote, usize>> {
    debug_assert!((1..=MAX_SHORT_SAMPLES).contains(&query_block_size));
    debug_assert!(views[1].samples.len() <= MAX_LONG_QUERY_SAMPLES);
    debug_assert!(shard_size > 0);
    let mut totals = BTreeMap::<Vote, usize>::new();
    for block_begin in (0..views[1].samples.len()).step_by(query_block_size) {
        let block_end = (block_begin + query_block_size).min(views[1].samples.len());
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
            for i in block_begin..block_end {
                if views[1].informative[i] {
                    for vote in votes_for_sample(i, 1, views, &query, step, &mut pass_stats) {
                        if votes.len() == MAX_VOTE_BINS && !votes.contains_key(&vote) {
                            stats.posting_visits += pass_stats.posting_candidates;
                            return None;
                        }
                        *votes.entry(vote).or_default() |= 1_u64 << (i - block_begin);
                    }
                }
            }
            stats.posting_visits += pass_stats.posting_candidates;
        }
        // Both maps are separately capped: memory is independent of the
        // number of query blocks, not one full-length bitmap per vote bin.
        for (vote, mask) in votes {
            if totals.len() == MAX_VOTE_BINS && !totals.contains_key(&vote) {
                return None;
            }
            *totals.entry(vote).or_default() += mask.count_ones() as usize;
        }
    }
    Some(totals)
}

// Charge all query-sample visits and all candidate target positions in the
// verifier's actual floating-point windows. This also covers duplicate or
// nonuniform decoded PTS; assume neither one frame per tick nor smooth gaps.
fn verification_charge(
    short: &ClipView<'_>,
    target: &ClipView<'_>,
    offset: f64,
    step: f64,
) -> usize {
    // One additional full query traversal bounds the new signed fine-motion
    // guard: verified runs are disjoint in query positions and therefore
    // have at most this many transitions in total.
    short.samples.len().saturating_mul(2)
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
    fn truncated_coarse_retry_uses_only_residual_budget_and_recovers_late_exact_offset() {
        // Every coarse cell has the same brightness sum across all frames.
        // Independent, low-amplitude texture therefore gives many tied RGB
        // offset proposals, but only the exact copied interval has shared
        // signed temporal changes. The true offset is later than the cap.
        let mut state = 0x5eeda123_u32;
        let mut next = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state
        };
        let mut frames = Vec::new();
        for _ in 0..576 {
            let mut frame = [0_u8; BYTES];
            for cell in 0..16 {
                let mut values = [0; 16];
                values[..8].fill(1);
                for i in (1..16).rev() {
                    values.swap(i, next() as usize % (i + 1));
                }
                let (x, y) = (4 * (cell % 4), 4 * (cell / 4));
                let shade = 70 + 7 * cell as u8;
                for (i, &v) in values.iter().enumerate() {
                    let off = 3 * ((y + i / 4) * SIDE + x + i % 4);
                    frame[off..off + 3].fill(if v == 0 { shade - 12 } else { shade + 12 });
                }
            }
            frames.push(frame);
        }
        // Ensure the plant also exceeds the ordinary contrast-change gate.
        let mut complement = frames[400];
        for y in 0..SIDE {
            for x in 0..SIDE {
                let shade = 70 + 7 * (4 * (y / 4) + x / 4) as u8;
                for c in 0..3 {
                    let i = 3 * (y * SIDE + x) + c;
                    complement[i] = (2 * u16::from(shade) - u16::from(complement[i])) as u8;
                }
            }
        }
        frames[401] = complement;
        let clip = |name: &str, items: &[Frame]| Clip {
            path: name.into(),
            duration: items.len() as f64 / 8.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: items
                .iter()
                .enumerate()
                .map(|(i, &frame)| Sample {
                    time: i as f64 / 8.0,
                    frame,
                })
                .collect(),
        };
        let clips = [clip("a", &frames), clip("z", &frames[400..464])];
        let make_report = || ExcerptReport {
            sampling_hz: DENSE_HZ,
            metrics: ScanMetrics {
                matching: vec![MatchingStats {
                    suppressed_lookups: 1,
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let cap = pair_charge(64, 576, 2, false).unwrap().0;
        let mut limited = make_report();
        let old = recover(&clips, &[0, 4], &mut limited, cap, MAX_VERIFICATION_WORK);
        assert_eq!(old.truncated_pairs, 1);
        assert_eq!(old.attempted_truncated_exact_anchor_pairs, 0);
        assert_eq!(old.charged_posting_visits, cap);
        assert!(limited.matches.is_empty());
        let mut full = make_report();
        let new = recover(
            &clips,
            &[0, 4],
            &mut full,
            MAX_POSTING_VISITS,
            MAX_VERIFICATION_WORK,
        );
        assert_eq!(new.attempted_pairs, 1);
        assert_eq!(new.truncated_pairs, 1);
        assert_eq!(new.attempted_truncated_exact_anchor_pairs, 1);
        assert_eq!(new.attempted_truncated_texture_anchor_pairs, 1);
        assert!(new.reused_anchor_hypotheses > 0 && new.unresolved);
        assert!(
            new.charged_posting_visits <= MAX_POSTING_VISITS
                && new.verification_work <= MAX_VERIFICATION_WORK
        );
        assert_eq!(full.matches.len(), 1);
        assert_eq!(full.matches[0].temporal.offset_seconds, 50.0);
        assert_eq!(full.matches[0].mean_rgb_error, 0.0);
    }

    #[test]
    fn unaffordable_histogram_probe_is_charged_and_never_admits_verification() {
        let frame = std::array::from_fn(|i| (i * 37) as u8);
        let make = |name: &str, count: usize| Clip {
            path: name.into(),
            duration: count as f64 / 8.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..count)
                .map(|i| Sample {
                    time: i as f64 / 8.0,
                    frame,
                })
                .collect(),
        };
        let clips = [make("a", 2048), make("b", 128)];
        let probe = histogram_probe_charge(128, 2048).unwrap();
        let setup = long_setup_charge(128, 2048, 2).unwrap();
        assert!(histogram_posting_bound(&clips[1], &clips[0], 2).unwrap() > 0);
        let report = || ExcerptReport {
            sampling_hz: DENSE_HZ,
            metrics: ScanMetrics {
                matching: vec![MatchingStats {
                    suppressed_lookups: 1,
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let exact_setup = exact_anchor_setup_charge(128, 2048, 2).unwrap();
        let mut too_little = report();
        let skipped = recover(&clips, &[0, 4], &mut too_little, exact_setup - 1, 750_000);
        assert_eq!(skipped.histogram_probes, 0);
        assert_eq!(skipped.attempted_exact_anchor_pairs, 0);
        assert_eq!(skipped.charged_posting_visits, 0);
        assert_eq!(skipped.skipped_budget_pairs, 1);
        let mut probed = report();
        let cap = probe + setup;
        let rejected = recover(&clips, &[0, 4], &mut probed, cap, 750_000);
        assert_eq!(rejected.histogram_probes, 1);
        assert_eq!(rejected.attempted_histogram_pairs, 0);
        assert_eq!(rejected.attempted_exact_anchor_pairs, 1);
        assert_eq!(rejected.charged_histogram_probe_work, probe);
        assert_eq!(rejected.charged_exact_anchor_setup_work, exact_setup);
        assert_eq!(
            rejected.charged_long_setup_work,
            probe + exact_setup + rejected.charged_texture_anchor_setup_work
        );
        assert_eq!(rejected.skipped_budget_pairs, 0);
        assert_eq!(rejected.truncated_pairs, 1);
        assert!(rejected.charged_posting_visits <= cap);
        assert_eq!(
            rejected.exact_anchor_posting_visits,
            rejected.posting_visits
        );
        assert!(
            rejected.posting_visits as usize
                <= rejected.charged_posting_visits - rejected.charged_long_setup_work
        );
        assert_eq!(rejected.verification_work, 0);
        assert!(rejected.unresolved && probed.matches.is_empty());
    }

    #[test]
    fn exact_anchor_matches_independent_quadratic_oracle_despite_forced_digest_collisions() {
        let make_frame = |seed: u32| {
            let mut state = seed;
            std::array::from_fn(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
        };
        let frames: Vec<_> = (0..23).map(|i| make_frame(73 + i * 19)).collect();
        let target = Clip {
            path: "target".into(),
            duration: 10.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..91)
                .map(|i| Sample {
                    time: (i * 3 / 4) as f64 / 8.0,
                    frame: if i % 13 == 0 {
                        [0; BYTES]
                    } else {
                        frames[i % frames.len()]
                    },
                })
                .collect(),
        };
        let query = Clip {
            path: "query".into(),
            duration: 10.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..73)
                .map(|i| Sample {
                    time: (i * 4 / 5) as f64 / 8.0,
                    frame: VisualTransform::ALL[i % 8].apply(&if i % 11 == 0 {
                        make_frame(i as u32 + 9000)
                    } else {
                        frames[i % frames.len()]
                    }),
                })
                .collect(),
        };
        for hz in [DENSE_HZ, STANDARD_HZ] {
            let step = 1.0 / f64::from(hz);
            let views = [
                ClipView::new(&target, hz, DENSE_HZ),
                ClipView::new(&query, hz, DENSE_HZ),
            ];
            let mut oracle = BTreeMap::<Vote, usize>::new();
            for (i, q) in views[1].samples.iter().enumerate() {
                if !views[1].informative[i] {
                    continue;
                }
                let mut supported = BTreeSet::new();
                for transform in VisualTransform::ALL {
                    let frame = transform.apply(&q.frame);
                    for (j, t) in views[0].samples.iter().enumerate() {
                        if views[0].informative[j] && t.frame == frame {
                            supported.insert((
                                0,
                                transform,
                                ((t.time - q.time) / step).round() as i64,
                            ));
                        }
                    }
                }
                for v in supported {
                    *oracle.entry(v).or_default() += 1;
                }
            }
            assert!(!oracle.is_empty());
            let mut stats = SaturationReplayReport::default();
            let mut budget = 1_000_000;
            assert_eq!(
                retrieve_exact_votes(&views, step, &mut stats, &mut budget),
                Some(oracle.clone())
            );
            assert_eq!(stats.posting_visits, stats.exact_anchor_posting_visits);
            assert_eq!(stats.charged_posting_visits, 1_000_000 - budget);
            assert_eq!(stats.posting_visits as usize, stats.charged_posting_visits);
            let mut collide = SaturationReplayReport::default();
            let mut collision_budget = 1_000_000;
            let collision = blake3::hash(b"every entry");
            assert_eq!(
                retrieve_exact_votes_with(
                    &views,
                    step,
                    &mut collide,
                    &mut collision_budget,
                    |_| collision
                ),
                Some(oracle.clone())
            );
            assert!(collide.posting_visits > stats.posting_visits);
            assert_eq!(collide.charged_posting_visits, 1_000_000 - collision_budget);
            // Every exact-anchor vote is also supported by unbounded ordinary
            // band retrieval, including duplicate PTS and all orientations.
            let mut band = SaturationReplayReport::default();
            let votes = retrieve_votes(&views, step, 17, 7, &mut band).unwrap();
            assert!(
                oracle
                    .iter()
                    .all(|(v, n)| votes.get(v).is_some_and(|c| c >= n))
            );
        }
        assert_eq!(
            exact_anchor_setup_charge(65, 73, 2),
            Some((25 * 65 + 3 * 73) * 2)
        );
        assert_eq!(exact_anchor_setup_charge(usize::MAX, 1, 2), None);
    }

    #[test]
    fn exact_anchor_exhaustion_and_vote_cap_do_not_admit_partial_retrieval() {
        // Eight fully symmetric orientations; informative, but static.
        let frame = std::array::from_fn(|i| {
            let x = i / 3 % SIDE;
            let y = i / 3 / SIDE;
            if (4..12).contains(&x) && (4..12).contains(&y) {
                210
            } else {
                35
            }
        });
        assert!(informative(&frame));
        let make = |name: &str, count: usize| Clip {
            path: name.into(),
            duration: count as f64 / 8.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..count)
                .map(|i| Sample {
                    time: i as f64 / 8.0,
                    frame,
                })
                .collect(),
        };
        let target = make("target", 4097);
        let query = make("query", 1);
        let views = [
            ClipView::new(&target, DENSE_HZ, DENSE_HZ),
            ClipView::new(&query, DENSE_HZ, DENSE_HZ),
        ];
        let mut stats = SaturationReplayReport::default();
        let mut budget = 4096;
        assert!(retrieve_exact_votes(&views, 0.125, &mut stats, &mut budget).is_none());
        assert_eq!(budget, 4096);
        assert_eq!(stats.posting_visits, 0);
        budget = 4097;
        assert!(retrieve_exact_votes(&views, 0.125, &mut stats, &mut budget).is_none());
        assert_eq!(budget, 0);
        assert_eq!(stats.posting_visits, 4097);
        let mut stats = SaturationReplayReport::default();
        let mut budget = 8 * 4097;
        assert!(retrieve_exact_votes(&views, 0.125, &mut stats, &mut budget).is_none());
        assert_eq!(stats.charged_posting_visits, 8 * 4097 - budget);
        assert_eq!(stats.posting_visits, (MAX_VOTE_BINS + 1) as u64);
        assert!(stats.posting_visits <= stats.charged_posting_visits as u64);
    }

    #[test]
    fn histogram_bounds_actual_posting_unions_at_both_cadences() {
        // Repeated descriptors, distinct keys, constant/uninformative frames,
        // irregular/duplicate PTS, all orientation families and shard seams.
        let patterned = |seed: usize| std::array::from_fn(|i| ((i * 37 + seed * 29) % 256) as u8);
        let mixed = [
            patterned(2),
            [128; BYTES],
            patterned(9),
            patterned(2),
            patterned(1),
        ];
        let target = Clip {
            path: "target".into(),
            duration: 10.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..73)
                .map(|i| Sample {
                    time: (i * 3 / 4) as f64 / 8.0,
                    frame: mixed[i % mixed.len()],
                })
                .collect(),
        };
        let query = Clip {
            path: "query".into(),
            duration: 10.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..65)
                .map(|i| Sample {
                    time: (i * 4 / 5) as f64 / 8.0,
                    frame: VisualTransform::ALL[i % 8].apply(&mixed[i % mixed.len()]),
                })
                .collect(),
        };
        let bound = histogram_posting_bound(&query, &target, 2).unwrap();
        let all_pairs = query.samples.len() * target.samples.len() * 8 * 2;
        assert!(bound > 0 && bound < all_pairs);
        let mut stats = SaturationReplayReport::default();
        for hz in [DENSE_HZ, STANDARD_HZ] {
            let views = [
                ClipView::new(&target, hz, DENSE_HZ),
                ClipView::new(&query, hz, DENSE_HZ),
            ];
            retrieve_votes(&views, 1.0 / f64::from(hz), 17, 7, &mut stats).unwrap();
        }
        assert!(stats.posting_visits > 0 && stats.posting_visits <= bound as u64);
        assert_eq!(
            histogram_probe_charge(65, 73),
            Some(LOOKUP_SLOTS + 5 * 73 + 33 * 65)
        );
        assert_eq!(histogram_probe_charge(usize::MAX, 1), None);
    }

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
        let mut index = Index::new();
        insert_limited(&mut index, 0, &views[0], views[0].samples.len());
        let mut query = QueryIndex::new(&index, &views, 1);
        query.limit = views[0].samples.len();
        let mut reference_stats = MatchingStats::default();
        let mut reference = BTreeMap::<Vote, usize>::new();
        for i in 0..views[1].samples.len() {
            for vote in votes_for_sample(i, 1, &views, &query, 0.125, &mut reference_stats) {
                *reference.entry(vote).or_default() += 1;
            }
        }
        for shard_size in [1, 2, 3, 4] {
            for block_size in [1, 2] {
                let mut stats = SaturationReplayReport::default();
                let actual =
                    retrieve_votes(&views, 0.125, shard_size, block_size, &mut stats).unwrap();
                assert_eq!(actual, reference);
                assert_eq!(actual[&(0, VisualTransform::Identity, 0)], 2);
                assert_eq!(stats.posting_visits, reference_stats.posting_candidates);
            }
        }
    }

    #[test]
    fn longer_charge_accounts_for_each_block_and_target_shard_without_overflow() {
        let count = 65;
        let target = 16_385;
        let cadences = 2;
        let (charge, setup) = pair_charge(count, target, cadences, true).unwrap();
        let expected_setup =
            (count + target + 2 * (4 * target + 2 * 32_768) + count * 2 * 8 * 4) * cadences;
        assert_eq!(setup, expected_setup);
        assert_eq!(charge, count * target * 8 * cadences + expected_setup);
        assert_eq!(
            pair_charge(64, target, cadences, false),
            Some((64 * target * 8 * cadences, 0))
        );
        assert_eq!(pair_charge(usize::MAX, target, cadences, true), None);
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
        assert_eq!(verification_charge(&short, &target, 1.0, 0.125), 206);
    }
}
