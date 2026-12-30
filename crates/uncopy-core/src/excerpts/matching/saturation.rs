//! Offline test for #62. Reuse 16x16 fingerprints and the existing verifier.
//! No changes to the production ordering, cap, cache or public API.
use super::*;

fn search(clips: &[Clip]) -> ExcerptReport {
    let mut report = ExcerptReport::default();
    for hz in [STANDARD_HZ, DENSE_HZ] {
        let stage = Stage::new("Replay", clips.len(), None);
        super::search(
            clips,
            SearchPass {
                hz,
                decoded_hz: DENSE_HZ,
                jobs: 1,
                micro: false,
                fine_motion_guard: true,
            },
            &mut report,
            &stage,
            None,
        );
    }
    report.matches = coalesce(report.matches);
    report
}

/// This lab admits one small batch, with exactly one long target. Every
/// posting lookup sees only *earlier* clips. If all the other samples
/// together fit the cap, even a constant band can never overflow a lookup.
/// Bound the target separately since it is queried in all eight orientations.
fn replay(mut clips: Vec<Clip>) -> Option<ExcerptReport> {
    if clips.len() < 2 || clips.len() > 3 {
        return None;
    }
    clips.sort_by_key(|c| c.samples.len());
    let (target, queries) = clips.split_last()?;
    if target.samples.len() > 4096 || queries.iter().any(|c| c.samples.len() > 64) {
        return None;
    }
    if queries.iter().map(|c| c.samples.len()).sum::<usize>() > MAX_POSTINGS {
        return None;
    }
    Some(search(&clips))
}

// Vary texture while preserving all coarse block sums. Neither static
// frames nor temporal duplication are necessary to saturate these keys.
fn texture(seed: &mut u32) -> Frame {
    texture_amplitude(seed, 45)
}

fn texture_amplitude(seed: &mut u32, amplitude: i16) -> Frame {
    let mut rgb = [0; BYTES];
    for cell in 0..16 {
        let mut offsets = [amplitude; 16];
        offsets[..8].fill(-amplitude);
        for i in (1..16).rev() {
            *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            offsets.swap(i, (*seed >> 8) as usize % (i + 1));
        }
        for (i, offset) in offsets.iter().enumerate() {
            let x = cell % 4 * 4 + i % 4;
            let y = cell / 4 * 4 + i / 4;
            let pos = (y * SIDE + x) * 3;
            rgb[pos..pos + 3].fill((70 + 7 * cell as i16 + offset) as u8);
        }
    }
    rgb
}

fn clip(path: &str, frames: impl Iterator<Item = Frame>) -> Clip {
    let samples: Vec<_> = frames
        .enumerate()
        .map(|(i, frame)| Sample {
            frame,
            time: i as f64 / 8.0,
        })
        .collect();
    Clip {
        path: path.into(),
        duration: samples.len() as f64 / 8.0,
        region: VisualRegion::FULL,
        is_crop: false,
        samples,
    }
}

#[test]
fn opt_in_replay_withholds_unrelated_near_threshold_fine_motion() {
    // All coarse cell sums are constant; unrelated ±15 texture is close
    // enough framewise for the ordinary threshold, but temporal changes
    // are not shared. Ordinary behavior is deliberately unchanged.
    let mut seed = 127;
    let source_frames: Vec<_> = (0..256).map(|_| texture_amplitude(&mut seed, 15)).collect();
    let target = clip("target", source_frames.iter().copied());
    let mut negative_seed = 993;
    let negative = clip(
        "negative",
        (0..256).map(|_| texture_amplitude(&mut negative_seed, 15)),
    );
    let rotated = clip(
        "rotated",
        source_frames
            .iter()
            .map(|f| VisualTransform::Rotate90Clockwise.apply(f)),
    );
    let t = ClipView::new(&target, DENSE_HZ, DENSE_HZ);
    let n = ClipView::new(&negative, DENSE_HZ, DENSE_HZ);
    let q = ClipView::new(&rotated, DENSE_HZ, DENSE_HZ);
    let ordinary = verify(&n, &t, VisualTransform::Identity, 0.0, DENSE_HZ);
    assert!(
        !ordinary.is_empty(),
        "negative no longer exercises original verifier"
    );
    let withheld = std::cell::Cell::new(0);
    assert!(
        verify_mode(
            &n,
            &t,
            VisualTransform::Identity,
            0.0,
            DENSE_HZ,
            VerifyMode::Replay(&withheld)
        )
        .is_empty()
    );
    assert!(withheld.get() > 0);
    let checked = std::cell::Cell::new(0);
    let rescued = std::cell::Cell::new(0);
    assert!(
        verify_mode(
            &n,
            &t,
            VisualTransform::Identity,
            0.0,
            DENSE_HZ,
            VerifyMode::Forward {
                micro: false,
                rejected: &checked,
                rescued: &rescued,
            }
        )
        .is_empty()
    );
    assert_eq!(checked.get(), withheld.get());
    assert_eq!(rescued.get(), 0);
    let withheld = std::cell::Cell::new(0);
    let expected = verify(&q, &t, VisualTransform::Rotate270Clockwise, 0.0, DENSE_HZ);
    assert!(!expected.is_empty());
    assert_eq!(
        verify_mode(
            &q,
            &t,
            VisualTransform::Rotate270Clockwise,
            0.0,
            DENSE_HZ,
            VerifyMode::Replay(&withheld)
        ),
        expected
    );
    assert_eq!(withheld.get(), 0);
}

#[test]
fn short_first_recovers_saturated_excerpts_without_another_decode() {
    let mut seed = 73;
    let frames: Vec<_> = (0..2080).map(|_| texture(&mut seed)).collect();
    for (start, transform) in [
        (0, VisualTransform::Identity),
        (931, VisualTransform::Rotate90Clockwise),
        (2038, VisualTransform::ReflectHorizontal),
    ] {
        let source = clip("a", frames.iter().copied());
        let query = clip(
            "b",
            frames[start..start + 42].iter().map(|f| transform.apply(f)),
        );
        let negative = clip("c", (0..42).map(|_| texture(&mut seed)));
        let clips = vec![source, query, negative];
        let first = search(&clips);
        assert!(first.matches.is_empty());
        assert_eq!(first.suppressed_lookups, 504);
        assert!(
            first
                .metrics
                .matching
                .iter()
                .all(|pass| pass.fully_suppressed_samples == 0)
        );

        let started = Instant::now();
        let recovered = replay(clips).unwrap();
        assert_eq!(recovered.suppressed_lookups, 0);
        assert_eq!(recovered.metrics.decoder_processes, 0);
        assert_eq!(recovered.matches.len(), 1);
        let hit = &recovered.matches[0];
        assert_eq!(hit.left, Path::new("b"));
        assert_eq!(hit.right, Path::new("a"));
        assert_eq!(hit.transform, transform.inverse());
        assert_eq!(hit.temporal.offset_seconds, start as f64 / 8.0);
        assert_eq!(hit.left_interval.start_seconds, 0.0);
        assert_eq!(hit.left_interval.end_seconds, 5.25);
        eprintln!(
            "{transform:?}, {start}, {:?}, visits {:?}",
            started.elapsed(),
            recovered
                .metrics
                .matching
                .iter()
                .map(|m| m.posting_candidates)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn exhausted_replay_is_unresolved_instead_of_an_empty_search() {
    let make = |n| clip("x", std::iter::repeat_n([0; BYTES], n));
    assert!(replay(vec![make(65), make(2000)]).is_none());
    assert!(replay(vec![make(42), make(4097)]).is_none());
    assert!(replay(vec![make(42), make(42), make(42), make(2600)]).is_none());
}

#[test]
fn replay_preserves_both_occurrences_and_excludes_a_same_key_negative() {
    let mut seed = 91;
    let mut frames: Vec<_> = (0..2080).map(|_| texture(&mut seed)).collect();
    frames.copy_within(32..74, 1600);
    let clips = vec![
        clip("a", frames.iter().copied()),
        clip("b", frames[32..74].iter().copied()),
        clip("c", (0..42).map(|_| texture(&mut seed))),
    ];
    let recovered = replay(clips).unwrap();
    assert_eq!(recovered.suppressed_lookups, 0);
    let mut offsets: Vec<_> = recovered
        .matches
        .iter()
        .map(|m| {
            assert_eq!(m.left, Path::new("b"));
            assert_eq!(m.right, Path::new("a"));
            m.temporal.offset_seconds
        })
        .collect();
    offsets.sort_by(f64::total_cmp);
    assert_eq!(offsets, [4.0, 200.0]);
}

// Compare the bounded multi-query replay to an independent per-pair
// short-first search. A single short query has fewer than MAX_POSTINGS
// total samples, so this oracle never suppresses a target lookup.
#[test]
fn batched_replay_agrees_with_unsuppressed_pair_oracle() {
    let mut seed = 193;
    let frames: Vec<_> = (0..2080).map(|_| texture(&mut seed)).collect();
    let cases = [
        (31, VisualTransform::Rotate270Clockwise),
        (1501, VisualTransform::ReflectMainDiagonal),
    ];
    let make_query = |index: usize| {
        let (start, transform) = cases[index];
        clip(
            if index == 0 { "b" } else { "c" },
            frames[start..start + 42].iter().map(|f| transform.apply(f)),
        )
    };
    let recovered = replay(vec![
        clip("a", frames.iter().copied()),
        make_query(0),
        make_query(1),
    ])
    .unwrap();
    assert_eq!(recovered.suppressed_lookups, 0);
    let mut oracle_matches = Vec::new();
    for index in 0..cases.len() {
        let oracle = search(&[make_query(index), clip("a", frames.iter().copied())]);
        assert_eq!(oracle.suppressed_lookups, 0);
        assert_eq!(oracle.matches.len(), 1);
        oracle_matches.extend(oracle.matches);
    }
    assert_eq!(recovered.matches, coalesce(oracle_matches));
    assert_eq!(recovered.metrics.decoder_processes, 0);
}

/// Research only: process a bounded number of target/short-query batches.
/// Charge all sample pairs and eight orientations at both cadences, even
/// when pruning would avoid most of that retrieval work. This limits the
/// posting visits, not the verifier's runtime or total process memory.
fn replay_targets(
    queries: &[&Clip],
    targets: &[&Clip],
    mut budget: usize,
) -> (Vec<IntervalMatch>, usize, usize) {
    let mut matches = Vec::new();
    let mut completed = 0;
    let mut skipped = 0;
    for target in targets {
        for batch in queries.chunks(2) {
            let samples: usize = batch.iter().map(|q| q.samples.len()).sum();
            let pairs = target
                .samples
                .len()
                .saturating_mul(samples)
                .saturating_add(samples.saturating_mul(samples));
            let charge = pairs.saturating_mul(16);
            if target.samples.len() > 4096
                || batch.iter().any(|q| q.samples.len() > 64)
                || samples > MAX_POSTINGS
                || charge > budget
            {
                skipped += 1;
                continue;
            }
            budget -= charge;
            let mut report = ExcerptReport::default();
            for hz in [STANDARD_HZ, DENSE_HZ] {
                let stage = Stage::new("Replay targets", batch.len() + 1, None);
                super::search_refs(
                    batch.iter().copied().chain(std::iter::once(*target)),
                    SearchPass {
                        hz,
                        decoded_hz: DENSE_HZ,
                        jobs: 1,
                        micro: false,
                        fine_motion_guard: true,
                    },
                    &mut report,
                    &stage,
                    None,
                );
            }
            assert_eq!(report.suppressed_lookups, 0);
            matches.extend(
                report
                    .matches
                    .into_iter()
                    .filter(|m| m.left == target.path || m.right == target.path),
            );
            completed += 1;
        }
    }
    (coalesce(matches), completed, skipped)
}

#[test]
fn multiple_targets_reuse_borrowed_fingerprints_and_report_exhaustion() {
    let mut seed = 391;
    let frames: Vec<_> = (0..2080).map(|_| texture(&mut seed)).collect();
    let source = clip("a", frames.iter().copied());
    let negative = clip("d", (0..2080).map(|_| texture(&mut seed)));
    let first = clip("b", frames[31..73].iter().copied());
    let second = clip(
        "c",
        frames[1501..1543]
            .iter()
            .map(|f| VisualTransform::ReflectMainDiagonal.apply(f)),
    );
    let queries = [&first, &second];
    let targets = [&source, &negative];
    let charge = 16 * (2080 * 84 + 84 * 84);
    let (hits, completed, skipped) = replay_targets(&queries, &targets, 2 * charge);
    assert_eq!((completed, skipped), (2, 0));
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|m| m.right == source.path));
    let (bounded, completed, skipped) = replay_targets(&queries, &targets, charge);
    assert_eq!((completed, skipped), (1, 1));
    assert_eq!(bounded, hits);
    let (none, completed, skipped) = replay_targets(&queries, &targets, charge - 1);
    assert_eq!((completed, skipped), (0, 2));
    assert!(none.is_empty());
}

fn tracked_search(clips: &[Clip]) -> (ExcerptReport, Vec<u8>) {
    let mut report = ExcerptReport {
        sampling_hz: DENSE_HZ,
        ..Default::default()
    };
    let mut triggers = vec![0_u8; clips.len()];
    for hz in [STANDARD_HZ, DENSE_HZ] {
        let stage = Stage::new("Baseline", clips.len(), None);
        super::search(
            clips,
            SearchPass {
                hz,
                decoded_hz: DENSE_HZ,
                jobs: 2,
                micro: false,
                fine_motion_guard: true,
            },
            &mut report,
            &stage,
            Some(&mut triggers),
        );
    }
    report.matches = coalesce(report.matches);
    (report, triggers)
}

#[test]
fn production_replay_uses_severe_orientation_loss_and_keeps_canonical_sides() {
    let mut seed = 429;
    let frames: Vec<_> = (0..2080).map(|_| texture(&mut seed)).collect();
    for (start, transform) in [
        (0, VisualTransform::Identity),
        (931, VisualTransform::Rotate90Clockwise),
        (2038, VisualTransform::ReflectMainDiagonal),
    ] {
        let make_target = |name| clip(name, frames.iter().copied());
        let make_query = |name| {
            clip(
                name,
                frames[start..start + 42].iter().map(|x| transform.apply(x)),
            )
        };
        let clips = [
            make_target("a"),
            make_query("b"),
            clip("c", (0..42).map(|_| texture(&mut seed))),
        ];
        let (mut baseline, triggers) = tracked_search(&clips);
        assert!(baseline.matches.is_empty());
        assert_eq!(triggers[1], 4);
        assert_eq!(baseline.suppressed_lookups, 504);
        assert!(
            baseline
                .metrics
                .matching
                .iter()
                .all(|m| m.fully_suppressed_samples == 0)
        );
        let stats = recover_saturation(&clips, &triggers, &mut baseline);
        assert_eq!(stats.added_matches, 1);
        assert!(stats.unresolved);
        assert!(stats.posting_visits > 0);
        assert!(stats.verification_work > 0);
        assert_eq!(baseline.suppressed_lookups, 504);
        let m = &baseline.matches[0];
        assert_eq!(m.left, Path::new("b"));
        assert_eq!(m.right, Path::new("a"));
        assert_eq!(m.transform, transform.inverse());
        assert_eq!(m.temporal.offset_seconds, start as f64 / 8.0);
        assert_eq!(m.left_interval.end_seconds, 5.25);
        assert_eq!(m.aligned_positions.len(), 42);
        let swapped = [make_query("b"), make_target("z")];
        let (mut unsuppressed, triggers) = tracked_search(&swapped);
        assert_eq!(unsuppressed.matches.len(), 1);
        assert_eq!(
            recover_saturation(&swapped, &triggers, &mut unsuppressed).attempted_pairs,
            0
        );
        let m = &unsuppressed.matches[0];
        assert_eq!(m.left, Path::new("z"));
        assert_eq!(m.right, Path::new("b"));
        assert_eq!(m.transform, transform);
        assert_eq!(m.temporal.offset_seconds, -(start as f64 / 8.0));
    }
}

#[test]
fn production_replay_reports_skipped_work_and_does_not_replace_baseline_alignments() {
    let mut seed = 473;
    let frames: Vec<_> = (0..2080).map(|_| texture(&mut seed)).collect();
    let clips = [
        clip("a", frames.iter().copied()),
        clip("b", frames[32..74].iter().copied()),
    ];
    let (mut report, triggers) = tracked_search(&clips);
    let stats = replay::recover(&clips, &triggers, &mut report, 0, usize::MAX);
    assert_eq!(stats.skipped_budget_pairs, 1);
    assert!(report.matches.is_empty() && stats.unresolved);
    let stats = replay::recover(&clips, &triggers, &mut report, usize::MAX, 1);
    assert_eq!(stats.attempted_pairs, 1);
    assert_eq!(stats.truncated_pairs, 1);
    assert!(report.matches.is_empty() && stats.unresolved);
    let stats = recover_saturation(&clips, &triggers, &mut report);
    assert_eq!(stats.added_matches, 1);
    let baseline = std::mem::take(&mut report.matches);
    report.matches = coalesce(verify(
        &ClipView::new(&clips[1], DENSE_HZ, DENSE_HZ),
        &ClipView::new(&clips[0], DENSE_HZ, DENSE_HZ),
        VisualTransform::Identity,
        4.0,
        DENSE_HZ,
    ));
    assert_eq!(report.matches, baseline);
    let stats = recover_saturation(&clips, &triggers, &mut report);
    assert_eq!(stats.skipped_existing_pairs, 0);
    assert_eq!(stats.attempted_pairs, 1);
    assert_eq!(stats.replayed_existing_pairs, 1);
    assert_eq!(stats.redundant_matches, 1);
    assert_eq!(stats.added_matches, 0);
    assert_eq!(report.matches, baseline);
}

// Change one cell's luminance order with only 0.5 mean absolute RGB error.
// Three identity bands still match the saturated target; the fourth does
// not occur in it. A lookup can lose all *useful* votes despite never losing
// all four bands of an orientation.
fn partial_loss(mut frame: Frame) -> Frame {
    for y in 0..4 {
        for x in 0..4 {
            let at = (y * SIDE + x) * 3;
            for channel in &mut frame[at..at + 3] {
                *channel += 8;
            }
        }
    }
    frame
}

#[test]
fn partial_band_loss_recovers_missing_occurrence_without_replacing_baseline() {
    let mut seed = 1261;
    let mut frames: Vec<_> = (0..2080).map(|_| texture(&mut seed)).collect();
    let shifted: Vec<_> = frames[32..74].iter().copied().map(partial_loss).collect();
    // The modified fourth band admits this occurrence but not the original.
    frames[1600..1642].copy_from_slice(&shifted);
    let clips = [
        clip("a", frames.iter().copied()),
        clip("b", shifted.iter().copied()),
        clip("c", (0..42).map(|_| partial_loss(texture(&mut seed)))),
    ];
    let (mut baseline, triggers) = tracked_search(&clips);
    assert_eq!(triggers[1], 3);
    assert_eq!(triggers[2], 3);
    assert_eq!(baseline.matches.len(), 1);
    assert_eq!(baseline.matches[0].temporal.offset_seconds, 200.0);
    assert!(!baseline.matches[0].ambiguous);
    let original = format!("{:?}", baseline.matches[0]);
    let suppressed = baseline.suppressed_lookups;
    let stats = recover_saturation(&clips, &triggers, &mut baseline);
    assert_eq!(stats.partial_band_short_clips, 2);
    assert_eq!(stats.attempted_pairs, 2);
    assert_eq!(stats.replayed_existing_pairs, 1);
    assert_eq!(stats.redundant_matches, 1);
    assert_eq!(stats.added_matches, 1);
    assert!(stats.unresolved);
    assert_eq!(baseline.suppressed_lookups, suppressed);
    assert_eq!(baseline.matches.len(), 2);
    assert!(baseline.matches.iter().all(|m| m.ambiguous));
    // The previously retained record must be unchanged except derived ambiguity.
    baseline.matches[0].ambiguous = false;
    assert_eq!(format!("{:?}", baseline.matches[0]), original);
    baseline.matches[0].ambiguous = true;
    assert_eq!(baseline.matches[1].temporal.offset_seconds, 4.0);
    assert_eq!(baseline.matches[1].mean_rgb_error, 0.5);
    assert_eq!(baseline.matches[1].aligned_positions.len(), 42);

    let mut oracle = search(&[
        clip("b", shifted.iter().copied()),
        clip("a", frames.iter().copied()),
    ]);
    assert_eq!(oracle.suppressed_lookups, 0);
    assert_eq!(oracle.matches.len(), 2);
    let order = |a: &IntervalMatch, b: &IntervalMatch| {
        a.temporal
            .offset_seconds
            .total_cmp(&b.temporal.offset_seconds)
    };
    oracle.matches.sort_by(order);
    baseline.matches.sort_by(order);
    assert_eq!(baseline.matches, oracle.matches);
}

#[test]
fn larger_target_replay_stays_bounded_and_prioritizes_full_band_loss() {
    let mut seed = 9081;
    let frames: Vec<_> = (0..4200).map(|_| texture(&mut seed)).collect();
    let clips = [
        clip("a", frames.iter().copied()),
        clip("b", frames[32..74].iter().copied().map(partial_loss)),
        clip("c", frames[4158..].iter().copied()),
    ];
    let (mut baseline, triggers) = tracked_search(&clips);
    // The earlier short query has partial loss; the later query has full
    // loss. Only the latter should get the single-pair posting budget.
    assert_eq!(triggers[1], 3);
    assert_eq!(triggers[2], 4);
    assert!(baseline.matches.is_empty());
    let charge = 42 * 4200 * VisualTransform::ALL.len() * 2;
    let stats = replay::recover(&clips, &triggers, &mut baseline, charge, 750_000);
    assert_eq!(stats.triggered_short_clips, 2);
    assert_eq!(stats.partial_band_short_clips, 1);
    assert_eq!(stats.attempted_pairs, 1);
    assert_eq!(stats.skipped_budget_pairs, 1);
    assert_eq!(stats.skipped_target_pairs, 0);
    assert_eq!(stats.added_matches, 1);
    assert!(stats.unresolved);
    assert_eq!(stats.charged_posting_visits, charge);
    assert!(stats.posting_visits <= charge as u64);
    assert_eq!(baseline.matches[0].left, Path::new("c"));
    assert_eq!(baseline.matches[0].temporal.offset_seconds, 4158.0 / 8.0);
    assert_eq!(baseline.matches[0].aligned_positions.len(), 42);
}

#[test]
fn replay_skips_unaffordable_targets_and_baseline_record_sets_without_work() {
    let mut seed = 375;
    let frames: Vec<_> = (0..100).map(|_| texture(&mut seed)).collect();
    let clips = [
        clip("a", frames.iter().copied()),
        clip("b", frames[5..47].iter().copied()),
        clip("c", std::iter::repeat_n(frames[0], 93_751)),
        clip("d", frames[5..47].iter().copied()),
    ];
    // Synthetic baseline and trigger metadata isolate the production
    // admission limits without doing a huge baseline search.
    let mut report = ExcerptReport {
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
    let a = ClipView::new(&clips[0], DENSE_HZ, DENSE_HZ);
    let b = ClipView::new(&clips[1], DENSE_HZ, DENSE_HZ);
    for _ in 0..257 {
        report.matches.extend(verify(
            &b,
            &a,
            VisualTransform::Identity,
            5.0 / 8.0,
            DENSE_HZ,
        ));
    }
    assert_eq!(report.matches.len(), 257);
    let stats = replay::recover(&clips, &[0, 4, 0, 4], &mut report, 0, 750_000);
    assert_eq!(stats.skipped_existing_pairs, 1);
    assert_eq!(stats.skipped_target_pairs, 1);
    assert_eq!(stats.skipped_budget_pairs, 1);
    assert_eq!(stats.attempted_pairs, 0);
    assert_eq!(stats.charged_posting_visits, 0);
    assert_eq!(stats.peak_index_bytes, 0);
    assert_eq!(stats.peak_view_bytes, 0);
    assert_eq!(stats.added_matches, 0);
    assert_eq!(report.matches.len(), 257);
    assert!(stats.unresolved);
}

#[test]
fn replay_recovers_a_suppressed_excerpt_across_large_target_shard_boundary() {
    let mut seed = 22781;
    let count = 16_448;
    let start = 16_374;
    let query_count = 20;
    let frames: Vec<_> = (0..count).map(|_| texture(&mut seed)).collect();
    let make_target = || clip("a", frames.iter().copied());
    let make_query = || {
        clip(
            "b",
            frames[start..start + query_count]
                .iter()
                .map(|f| VisualTransform::Rotate90Clockwise.apply(f)),
        )
    };
    let negative_frames: Vec<_> = (0..query_count).map(|_| texture(&mut seed)).collect();
    let make_negative = || clip("c", negative_frames.iter().copied());
    let clips = [make_target(), make_query(), make_negative()];
    let (mut baseline, triggers) = tracked_search(&clips);
    assert!(baseline.matches.is_empty());
    assert_eq!(triggers, [0, 4, 4]);
    let suppressed = baseline.suppressed_lookups;
    let stats = recover_saturation(&clips, &triggers, &mut baseline);
    assert_eq!(stats.attempted_pairs, 2);
    assert_eq!(stats.skipped_target_pairs, 0);
    assert_eq!(stats.skipped_budget_pairs, 0);
    assert_eq!(stats.truncated_pairs, 0);
    assert_eq!(stats.added_matches, 1);
    assert_eq!(stats.charged_posting_visits, 2 * count * query_count * 16);
    assert!(stats.posting_visits <= stats.charged_posting_visits as u64);
    assert!(stats.unresolved);
    assert_eq!(baseline.metrics.decoder_processes, 0);
    assert_eq!(baseline.suppressed_lookups, suppressed);
    let oracle = search(&[make_query(), make_negative(), make_target()]);
    assert_eq!(oracle.suppressed_lookups, 0);
    assert_eq!(oracle.matches.len(), 1);
    let hit = &oracle.matches[0];
    assert_eq!(hit.left, Path::new("b"));
    assert_eq!(hit.right, Path::new("a"));
    assert_eq!(hit.transform, VisualTransform::Rotate270Clockwise);
    assert_eq!(hit.temporal.offset_seconds, start as f64 / 8.0);
    assert_eq!(hit.aligned_positions.len(), query_count);
    assert_eq!(baseline.matches, oracle.matches);
    eprintln!("baseline suppressed={suppressed}, replay={stats:?}, oracle={hit:?}");
}

#[test]
fn large_early_pairs_never_spend_budget_before_legacy_partial_loss_pairs() {
    let mut seed = 9197;
    let large: Vec<_> = (0..16_448).map(|_| texture(&mut seed)).collect();
    let ordinary: Vec<_> = (0..2_080).map(|_| texture(&mut seed)).collect();
    let clips = [
        clip("a", large.iter().copied()),
        clip("b", large[40..60].iter().copied()),
        clip("c", ordinary.iter().copied()),
        clip("d", ordinary[32..52].iter().copied().map(partial_loss)),
    ];
    let (mut baseline, triggers) = tracked_search(&clips);
    assert!(baseline.matches.is_empty());
    assert_eq!(triggers[1], 4);
    assert_eq!(triggers[3], 3);
    // Exactly enough to admit the first large pair, or the later ordinary
    // pair. An implementation spending budget within each query, or even
    // just within each severity phase, would starve the old recovery.
    let budget = 20 * large.len() * VisualTransform::ALL.len() * 2;
    let ordinary_charge = 20 * ordinary.len() * VisualTransform::ALL.len() * 2;
    let stats = replay::recover(&clips, &triggers, &mut baseline, budget, 750_000);
    assert_eq!(stats.triggered_short_clips, 2);
    assert_eq!(stats.partial_band_short_clips, 1);
    // Exactly one legacy pair fits; any extra attempted pairs have been
    // admitted only by the final residual anchor phase.
    assert_eq!(
        stats.attempted_pairs - stats.attempted_exact_anchor_pairs,
        1
    );
    assert_eq!(stats.triggered_long_clips, 1);
    assert_eq!(
        stats.attempted_long_pairs,
        stats.attempted_exact_anchor_pairs - stats.attempted_short_exact_anchor_pairs
    );
    assert_eq!(
        stats.skipped_budget_pairs + stats.attempted_exact_anchor_pairs,
        3
    );
    assert_eq!(stats.skipped_target_pairs, 0);
    assert!(
        stats.charged_posting_visits >= ordinary_charge && stats.charged_posting_visits <= budget
    );
    assert!(stats.unresolved);
    let hit = baseline
        .matches
        .iter()
        .find(|m| m.left == Path::new("d") && m.right == Path::new("c"))
        .unwrap();
    assert_eq!(hit.temporal.offset_seconds, 4.0);
    assert_eq!(hit.aligned_positions.len(), 20);
    assert!(
        baseline
            .matches
            .iter()
            .all(|m| (m.left == Path::new("d") && m.right == Path::new("c"))
                || (m.left == Path::new("b") && m.right == Path::new("a")))
    );
    // With only the exact old charge available, the original priority
    // still yields that legacy record and no residual probe can steal it.
    let (mut limited, triggers) = tracked_search(&clips);
    let limited_stats = replay::recover(&clips, &triggers, &mut limited, ordinary_charge, 750_000);
    assert_eq!(limited_stats.attempted_pairs, 1);
    assert_eq!(limited_stats.attempted_exact_anchor_pairs, 0);
    assert_eq!(limited_stats.charged_posting_visits, ordinary_charge);
    assert_eq!(limited.matches.len(), 1);
    assert_eq!(&limited.matches[0], hit);
}

#[test]
fn longer_edit_replay_recovers_two_reordered_segments_and_no_negative() {
    let mut seed = 22781;
    let source_frames: Vec<_> = (0..2080).map(|_| texture(&mut seed)).collect();
    let unique: Vec<_> = (0..24).map(|_| texture(&mut seed)).collect();
    let negative_frames: Vec<_> = (0..120).map(|_| texture(&mut seed)).collect();
    let make_source = || clip("a", source_frames.iter().copied());
    let make_edit = || {
        clip(
            "b",
            source_frames[930..978]
                .iter()
                .map(|f| VisualTransform::Rotate90Clockwise.apply(f))
                .chain(unique.iter().copied())
                .chain(source_frames[32..80].iter().copied()),
        )
    };
    let make_negative = || clip("c", negative_frames.iter().copied());
    let clips = [make_source(), make_edit(), make_negative()];
    let (mut baseline, triggers) = tracked_search(&clips);
    assert!(baseline.matches.is_empty());
    assert_eq!(triggers, [0, 4, 4]);
    let suppressed = baseline.suppressed_lookups;
    let stats = recover_saturation(&clips, &triggers, &mut baseline);
    assert_eq!(stats.triggered_short_clips, 0);
    assert_eq!(stats.triggered_long_clips, 2);
    assert_eq!(stats.partial_band_long_clips, 0);
    assert_eq!(stats.skipped_long_queries, 0);
    assert_eq!(stats.attempted_pairs, 3);
    assert_eq!(stats.attempted_long_pairs, 3);
    assert_eq!(stats.skipped_target_pairs, 0);
    assert_eq!(stats.skipped_budget_pairs, 0);
    assert_eq!(stats.truncated_pairs, 0);
    assert_eq!(stats.added_matches, 2);
    let posting_envelope = (2 * 120 * 2080 + 120 * 120) * 16;
    assert_eq!(
        stats.charged_posting_visits,
        posting_envelope + stats.charged_long_setup_work
    );
    assert!(stats.charged_long_setup_work > 0);
    assert!(stats.charged_posting_visits <= 12_000_000);
    assert!(stats.posting_visits <= posting_envelope as u64);
    assert!(stats.verification_work > 0 && stats.verification_work <= 750_000);
    assert_eq!(baseline.metrics.decoder_processes, 0);
    assert_eq!(baseline.suppressed_lookups, suppressed);
    assert!(stats.unresolved);
    let mut oracle = search(&[make_edit(), make_negative(), make_source()]);
    assert_eq!(oracle.suppressed_lookups, 0);
    assert_eq!(oracle.matches.len(), 2);
    let by_start = |a: &IntervalMatch, b: &IntervalMatch| {
        a.left_interval
            .start_seconds
            .total_cmp(&b.left_interval.start_seconds)
    };
    baseline.matches.sort_by(by_start);
    oracle.matches.sort_by(by_start);
    assert_eq!(baseline.matches, oracle.matches);
    for (m, start, target, transform) in [
        (
            &baseline.matches[0],
            0,
            930,
            VisualTransform::Rotate270Clockwise,
        ),
        (&baseline.matches[1], 72, 32, VisualTransform::Identity),
    ] {
        assert_eq!(m.left, Path::new("b"));
        assert_eq!(m.right, Path::new("a"));
        assert_eq!(m.transform, transform);
        assert_eq!(m.mean_rgb_error, 0.0);
        assert_eq!(
            m.aligned_positions,
            (0..48)
                .map(|i| ((start + i) as f64 / 8.0, (target + i) as f64 / 8.0))
                .collect::<Vec<_>>()
        );
        assert_eq!(m.left_interval.end_seconds, (start + 48) as f64 / 8.0);
    }
}

#[test]
fn histogram_bounded_phase_recovers_budget_skipped_long_edit() {
    let mut seed = 22781;
    let source_frames: Vec<_> = (0..4160).map(|_| texture(&mut seed)).collect();
    let unique: Vec<_> = (0..64).map(|_| texture(&mut seed)).collect();
    let negative_frames: Vec<_> = (0..224).map(|_| texture(&mut seed)).collect();
    let make_source = || clip("a", source_frames.iter().copied());
    let make_edit = || {
        clip(
            "b",
            source_frames[930..1010]
                .iter()
                .map(|f| VisualTransform::Rotate90Clockwise.apply(f))
                .chain(unique.iter().copied())
                .chain(source_frames[32..112].iter().copied()),
        )
    };
    let make_negative = || clip("c", negative_frames.iter().copied());
    let clips = [make_source(), make_edit(), make_negative()];
    let (mut baseline, triggers) = tracked_search(&clips);
    assert!(baseline.matches.is_empty());
    assert_eq!(triggers, [0, 4, 4]);
    let suppressed = baseline.suppressed_lookups;
    // Even ONE full pair exceeds the original scan-wide budget, regardless
    // of preceding attempts. Actual bucket support is much smaller.
    assert!(clips[1].samples.len() * clips[0].samples.len() * 8 * 2 > 12_000_000);
    let stats = recover_saturation(&clips, &triggers, &mut baseline);
    assert_eq!(stats.triggered_long_clips, 2);
    assert!(stats.histogram_probes > 0 && stats.attempted_histogram_pairs > 0);
    assert!(stats.charged_histogram_probe_work > 0);
    assert!(stats.charged_histogram_probe_work <= stats.charged_long_setup_work);
    assert!(stats.charged_posting_visits <= 12_000_000);
    assert!(
        stats.posting_visits
            <= (stats.charged_posting_visits - stats.charged_long_setup_work) as u64
    );
    assert!(stats.verification_work > 0 && stats.verification_work <= 750_000);
    assert_eq!(stats.added_matches, 2);
    assert_eq!(baseline.suppressed_lookups, suppressed);
    assert!(stats.unresolved);
    let mut oracle = search(&[make_edit(), make_negative(), make_source()]);
    assert_eq!(oracle.suppressed_lookups, 0);
    assert_eq!(oracle.matches.len(), 2);
    let by_start = |a: &IntervalMatch, b: &IntervalMatch| {
        a.left_interval
            .start_seconds
            .total_cmp(&b.left_interval.start_seconds)
    };
    baseline.matches.sort_by(by_start);
    oracle.matches.sort_by(by_start);
    assert_eq!(baseline.matches, oracle.matches);
    for (m, start, target, transform) in [
        (
            &baseline.matches[0],
            0,
            930,
            VisualTransform::Rotate270Clockwise,
        ),
        (&baseline.matches[1], 144, 32, VisualTransform::Identity),
    ] {
        assert_eq!(m.left, Path::new("b"));
        assert_eq!(m.right, Path::new("a"));
        assert_eq!(m.transform, transform);
        assert_eq!(m.mean_rgb_error, 0.0);
        assert_eq!(
            m.aligned_positions,
            (0..80)
                .map(|i| ((start + i) as f64 / 8.0, (target + i) as f64 / 8.0))
                .collect::<Vec<_>>()
        );
        assert_eq!(m.left_interval.end_seconds, (start + 80) as f64 / 8.0);
    }
}

#[test]
fn longer_queries_never_spend_budget_before_legacy_sharded_pairs() {
    let mut seed = 9179;
    let large: Vec<_> = (0..16_448).map(|_| texture(&mut seed)).collect();
    let ordinary: Vec<_> = (0..8_192).map(|_| texture(&mut seed)).collect();
    let clips = [
        clip("a", large.iter().copied()),
        clip("b", ordinary.iter().copied()),
        clip("c", ordinary[400..465].iter().copied()),
        clip("d", large[16_374..16_394].iter().copied()),
    ];
    let (mut baseline, triggers) = tracked_search(&clips);
    assert!(baseline.matches.is_empty());
    assert_eq!(triggers, [0, 4, 4, 4]);
    // Enough to admit c→b on its own, but not with the existing short
    // replay (d→c, d→b and especially d→a across a target shard seam).
    let budget = 10_000_000;
    let stats = replay::recover(&clips, &triggers, &mut baseline, budget, 750_000);
    assert_eq!(stats.triggered_short_clips, 1);
    assert_eq!(stats.triggered_long_clips, 2);
    // Every legacy short attempt still runs. Histogram admission happens only
    // afterwards and may add the otherwise unaffordable c→b match.
    eprintln!("priority control: {stats:?}");
    assert_eq!(
        stats.attempted_pairs
            - stats.attempted_long_pairs
            - stats.attempted_short_exact_anchor_pairs,
        3
    );
    assert_eq!(
        stats.attempted_long_pairs,
        stats.attempted_histogram_pairs + stats.attempted_exact_anchor_pairs
            - stats.attempted_short_exact_anchor_pairs
    );
    assert_eq!(stats.attempted_long_pairs + stats.skipped_budget_pairs, 3);
    assert!(stats.charged_posting_visits >= 20 * (65 + 8192 + 16448) * 16);
    assert!(stats.charged_posting_visits <= budget);
    assert!(stats.charged_histogram_probe_work <= stats.charged_long_setup_work);
    assert!(stats.unresolved);
    let m = baseline
        .matches
        .iter()
        .find(|m| m.left == Path::new("d"))
        .unwrap();
    assert_eq!(m.left, Path::new("d"));
    assert_eq!(m.right, Path::new("a"));
    assert_eq!(m.temporal.offset_seconds, 16_374.0 / 8.0);
    assert_eq!(m.aligned_positions.len(), 20);
}

#[test]
fn longer_queries_respect_shared_query_slots_and_size_limit() {
    let mut seed = 5;
    let frame = texture(&mut seed);
    let make = |name: &str, count| clip(name, std::iter::repeat_n(frame, count));
    let mut report = ExcerptReport {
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
    let mut clips: Vec<_> = (0..32).map(|i| make(&format!("s{i:02}"), 8)).collect();
    clips.extend([make("t", 70), make("u", 65)]);
    let mut triggers = vec![4; clips.len()];
    triggers[32] = 0;
    let stats = recover_saturation(&clips, &triggers, &mut report);
    assert_eq!(stats.triggered_short_clips, 32);
    assert_eq!(stats.triggered_long_clips, 1);
    assert_eq!(stats.attempted_pairs, 0);
    assert_eq!(stats.skipped_budget_pairs, 1);
    assert_eq!(stats.charged_posting_visits, 0);
    let clips = [make("t", 70), make("u", 16_385)];
    let stats = recover_saturation(&clips, &[0, 4], &mut report);
    assert_eq!(stats.triggered_long_clips, 1);
    assert_eq!(stats.skipped_long_queries, 1);
    assert_eq!(stats.skipped_budget_pairs, 1);
    assert_eq!(stats.attempted_pairs, 0);
    assert_eq!(stats.charged_posting_visits, 0);
    assert!(stats.unresolved);
}
