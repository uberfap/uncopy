//! Compare bounded approximate offset retrieval against exhaustive search
//! on identical decoded real-video windows. No files are modified.
use std::{io, path::Path, time::Instant};
use uncopy_core::spatial_features::{
    MAX_SPATIAL_BATCH, SPATIAL_FRAME_SIZES, SpatialFrame,
    comparison::{FrameDiagnostic, diagnose_frames},
    correspondence::Similarity,
    decode_spatial_batch,
    discovery::{
        ExcerptSearch, MAX_PAGED_TARGET_SAMPLES, TimedFrame, discover_multilag_excerpts,
        discover_paged_excerpts, discover_ranked_excerpts,
    },
    temporal::{
        AlignedPair, MAX_ALIGNED_PAIRS, SequenceCheck, diagnose_motion_lags,
        verify_aligned_sequence,
    },
};

fn load(path: &Path, start: f64, count: usize, size: usize) -> io::Result<Vec<SpatialFrame>> {
    let mut frames = Vec::with_capacity(count);
    while frames.len() < count {
        let offset = frames.len();
        let batch = (count - offset).min(MAX_SPATIAL_BATCH);
        frames.extend(decode_spatial_batch(
            path,
            start + offset as f64 * 0.25,
            batch,
            size,
        )?);
        eprintln!(
            "Decoded {}/{} samples: {}",
            frames.len(),
            count,
            path.display()
        );
    }
    Ok(frames)
}

fn timed(frames: &[SpatialFrame], origin: f64) -> Vec<TimedFrame<'_>> {
    frames
        .iter()
        .enumerate()
        .map(|(i, frame)| TimedFrame {
            seconds: origin + i as f64 * 0.25,
            frame,
        })
        .collect()
}

fn print_report(label: &str, report: &ExcerptSearch, elapsed: f64) {
    println!(
        "{label}: seconds={elapsed:.6} pages={} eligible={} selected={} anchors={} proposals={} verified={} suppressed_keys={} hits={} multilag_checks={}",
        report.pages,
        report.candidate_offsets,
        report.selected_offsets,
        report.anchor_comparisons,
        report.frame_proposals,
        report.verified_sequences,
        report.suppressed_posting_keys,
        report.matches.len(),
        report.multilag_checks
    );
    for hit in &report.matches {
        let model = hit.anchor.geometry.transform;
        let profile = if hit.sequence.accepted {
            "strict"
        } else {
            "experimental_multilag"
        };
        println!(
            "{label}_hit: query={:.3}..{:.3} target={:.3}..{:.3} start_index={} scale={:.5} rotation_deg={:.3} offset={:.3} inliers={} motion_agreements={} verification={profile}",
            hit.query_start_seconds,
            hit.query_last_sample_seconds,
            hit.target_start_seconds,
            hit.target_last_sample_seconds,
            hit.target_start_index,
            model.scale(),
            model.rotation_radians().to_degrees(),
            hit.sequence.offset_seconds,
            hit.anchor.geometry.inliers.len(),
            hit.sequence.agreeing_transitions
        );
        if let Some(lags) = &hit.experimental_motion_lags {
            for lag in lags {
                println!(
                    "  hit_lag_ms={} agreeing={}/{} contradictory={}",
                    lag.lag_samples * 250,
                    lag.agreeing(),
                    lag.checks.len(),
                    lag.contradictory()
                );
            }
        }
    }
}

fn print_diagnostic(label: &str, query_time: f64, target_time: f64, d: &FrameDiagnostic) {
    println!(
        "{label}: query={query_time:.3} target={target_time:.3} profile={:?} features={}/{} correspondences={} geometry={} inliers={} pixel={:?} overlap={}/{} tiles={}/{} accepted={}",
        d.profile,
        d.left_features,
        d.right_features,
        d.correspondences,
        d.geometry.is_some(),
        d.geometry.as_ref().map_or(0, |g| g.inliers.len()),
        d.pixels.as_ref().and_then(|p| p.correlation),
        d.pixels.as_ref().map_or(0, |p| p.overlapping),
        d.pixels.as_ref().map_or(0, |p| p.sampled),
        d.pixels.as_ref().map_or(0, |p| p.agreeing_tiles),
        d.pixels.as_ref().map_or(0, |p| p.informative_tiles),
        d.pixels.as_ref().is_some_and(|p| p.accepted)
    );
}

fn sequence_check(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    model: Similarity,
) -> io::Result<SequenceCheck> {
    let aligned: Vec<_> = query
        .iter()
        .zip(target)
        .map(|(l, r)| AlignedPair {
            left_seconds: l.seconds,
            right_seconds: r.seconds,
            left: l.frame,
            right: r.frame,
        })
        .collect();
    verify_aligned_sequence(&aligned, model)
}

fn print_motion_lags(
    query: &[TimedFrame<'_>],
    target: &[TimedFrame<'_>],
    model: Similarity,
) -> io::Result<()> {
    let pairs: Vec<_> = query
        .iter()
        .zip(target)
        .map(|(l, r)| AlignedPair {
            left_seconds: l.seconds,
            right_seconds: r.seconds,
            left: l.frame,
            right: r.frame,
        })
        .collect();
    let result = diagnose_motion_lags(&pairs, model)?;
    println!(
        "  multi_lag_research_candidate={} strict_accepted={}",
        result.corroborated, result.strict.accepted
    );
    for lag in &result.lags {
        let correlations: Vec<_> = lag
            .checks
            .iter()
            .map(|t| t.correlation.map(|c| (c * 1000.0).round() as i32))
            .collect();
        println!(
            "  lag_ms={} agreeing={}/{} contradictory={} corr_x1000={correlations:?}",
            lag.lag_samples * 250,
            lag.agreeing(),
            lag.checks.len(),
            lag.contradictory()
        );
    }
    Ok(())
}

fn print_sequence(label: &str, check: &SequenceCheck) {
    let frames = check.frames.iter().filter(|f| f.accepted).count();
    let informative = check.transitions.iter().filter(|t| t.informative).count();
    let min_pixel = check
        .frames
        .iter()
        .filter_map(|f| f.correlation)
        .reduce(f64::min);
    println!(
        "{label}: offset={:.3} frames={}/{} motion={}/{} informative={} contradictory={} min_pixel={min_pixel:?} accepted={}",
        check.offset_seconds,
        frames,
        check.frames.len(),
        check.agreeing_transitions,
        check.transitions.len(),
        informative,
        check.contradictory_transitions,
        check.accepted
    );
    let frame_pixels: Vec<_> = check
        .frames
        .iter()
        .map(|f| f.correlation.map(|c| (c * 1000.0).round() as i32))
        .collect();
    let motion_pixels: Vec<_> = check
        .transitions
        .iter()
        .map(|t| t.correlation.map(|c| (c * 1000.0).round() as i32))
        .collect();
    let failed_frames: Vec<_> = check
        .frames
        .iter()
        .enumerate()
        .filter_map(|(i, f)| (!f.accepted).then_some(i))
        .collect();
    let failed_motion: Vec<_> = check
        .transitions
        .iter()
        .enumerate()
        .filter_map(|(i, t)| t.contradictory.then_some(i))
        .collect();
    let neutral_motion: Vec<_> = check
        .transitions
        .iter()
        .enumerate()
        .filter_map(|(i, t)| (t.informative && !t.accepted && !t.contradictory).then_some(i))
        .collect();
    let motion_tiles: Vec<_> = check
        .transitions
        .iter()
        .map(|t| (t.agreeing_tiles, t.informative_tiles))
        .collect();
    println!(
        "  motion_tiles_agreeing_informative={motion_tiles:?} neutral_motion={neutral_motion:?}"
    );
    println!(
        "  frame_corr_x1000={frame_pixels:?} motion_corr_x1000={motion_pixels:?} failed_frames={failed_frames:?} contradictory_transitions={failed_motion:?}"
    );
}

#[derive(Debug)]
struct SequenceCandidate {
    start: usize,
    anchor: usize,
    profile: uncopy_core::spatial_features::comparison::FrameProfile,
    model: Similarity,
    check: SequenceCheck,
}

impl SequenceCandidate {
    fn score(&self) -> (bool, usize, usize, std::cmp::Reverse<usize>) {
        (
            self.check.accepted,
            self.check.agreeing_transitions,
            self.check.frames.iter().filter(|f| f.accepted).count(),
            std::cmp::Reverse(self.check.contradictory_transitions),
        )
    }
}

fn diagnose(query: &[TimedFrame<'_>], target: &[TimedFrame<'_>]) -> io::Result<()> {
    let identity = Similarity {
        a: 1.0,
        b: 0.0,
        tx: 0.0,
        ty: 0.0,
    };
    print_sequence(
        "sequence_self_control",
        &sequence_check(query, query, identity)?,
    );
    print_motion_lags(query, query, identity)?;
    let mut candidates: Vec<SequenceCandidate> = Vec::new();
    let mut checked = 0;
    let mut all_frames_pass = 0;
    let mut accepted_sequences = 0;
    for index in [0, query.len() / 2, query.len() - 1] {
        let anchor = &query[index];
        for d in diagnose_frames(anchor.frame, anchor.frame)? {
            print_diagnostic("self_control", anchor.seconds, anchor.seconds, &d);
        }
        let mut rows = [Vec::new(), Vec::new()];
        for (position, sample) in target.iter().enumerate() {
            for (i, d) in diagnose_frames(anchor.frame, sample.frame)?
                .into_iter()
                .enumerate()
            {
                if let Some(start) = position.checked_sub(index)
                    && start <= target.len() - query.len()
                    && d.pixels.as_ref().is_some_and(|p| p.accepted)
                    && let Some(geometry) = &d.geometry
                {
                    let model = geometry.transform;
                    let check = sequence_check(query, &target[start..start + query.len()], model)?;
                    checked += 1;
                    all_frames_pass += usize::from(check.frames.iter().all(|f| f.accepted));
                    accepted_sequences += usize::from(check.accepted);
                    let candidate = SequenceCandidate {
                        start,
                        anchor: index,
                        profile: d.profile,
                        model,
                        check,
                    };
                    // Retain one best diagnostic per offset; no verdicts change.
                    if let Some(previous) = candidates.iter_mut().find(|c| c.start == start) {
                        if candidate.score() > previous.score() {
                            *previous = candidate;
                        }
                    } else {
                        candidates.push(candidate);
                    }
                }
                rows[i].push((sample.seconds, d));
            }
        }
        for mut profile in rows {
            let enough = profile
                .iter()
                .filter(|(_, d)| d.correspondences >= 6)
                .count();
            let geometry = profile.iter().filter(|(_, d)| d.geometry.is_some()).count();
            let accepted = profile
                .iter()
                .filter(|(_, d)| d.pixels.as_ref().is_some_and(|p| p.accepted))
                .count();
            println!(
                "diagnostic_summary: query={:.3} profile={:?} tested={} six_correspondences={} geometry={} pixel_accepted={}",
                anchor.seconds,
                profile[0].1.profile,
                profile.len(),
                enough,
                geometry,
                accepted
            );
            // Rank by progress through the unchanged cascade, then by
            // correspondence count. This is diagnostic, not retrieval.
            profile.sort_by(|a, b| {
                let score = |d: &FrameDiagnostic| {
                    (
                        d.pixels.as_ref().is_some_and(|p| p.accepted),
                        d.geometry.is_some(),
                        d.geometry.as_ref().map_or(0, |g| g.inliers.len()),
                        d.correspondences,
                    )
                };
                score(&b.1).cmp(&score(&a.1)).then(a.0.total_cmp(&b.0))
            });
            for (time, d) in profile.iter().take(5) {
                print_diagnostic("best_anchor", anchor.seconds, *time, d);
            }
        }
    }
    println!(
        "sequence_diagnostic_summary: proposals_checked={checked} all_frames_pass={all_frames_pass} accepted={accepted_sequences} distinct_starts={}",
        candidates.len()
    );
    candidates.sort_by_key(|c| (std::cmp::Reverse(c.score()), c.start));
    for candidate in candidates.iter().take(8) {
        println!(
            "sequence_candidate: target_start={:.3} anchor={} profile={:?} scale={:.5} rotation_deg={:.3} tx={:.3} ty={:.3}",
            target[candidate.start].seconds,
            candidate.anchor,
            candidate.profile,
            candidate.model.scale(),
            candidate.model.rotation_radians().to_degrees(),
            candidate.model.tx,
            candidate.model.ty
        );
        print_sequence("sequence_check", &candidate.check);
        print_motion_lags(
            query,
            &target[candidate.start..candidate.start + query.len()],
            candidate.model,
        )?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut diagnostics = false;
    let mut multilag = false;
    if args.len() < 8 {
        return Err("expected eight positional arguments".into());
    }
    for flag in &args[8..] {
        if flag == "--diagnose" && !diagnostics {
            diagnostics = true;
        } else if flag == "--multilag" && !multilag {
            multilag = true;
        } else {
            return Err("unknown or duplicate flag; use --diagnose and/or --multilag".into());
        }
    }
    if multilag && args[3].to_string_lossy().parse::<usize>()? < 12 {
        return Err("--multilag requires at least 12 query samples".into());
    }
    let query_start: f64 = args[2].to_string_lossy().parse()?;
    let query_count: usize = args[3].to_string_lossy().parse()?;
    let target_start: f64 = args[4].to_string_lossy().parse()?;
    let target_count: usize = args[5].to_string_lossy().parse()?;
    let size: usize = args[6].to_string_lossy().parse()?;
    let limit: usize = args[7].to_string_lossy().parse()?;
    if !query_start.is_finite()
        || query_start < 0.0
        || !target_start.is_finite()
        || target_start < 0.0
        || !(5..=MAX_ALIGNED_PAIRS).contains(&query_count)
        || !(query_count..=MAX_PAGED_TARGET_SAMPLES).contains(&target_count)
        || !SPATIAL_FRAME_SIZES.contains(&size)
        || !(1..=256).contains(&limit)
        || (diagnostics && target_count > 256)
    {
        return Err("invalid benchmark arguments; use query samples 5..32, target samples query..8192, size 64/96/128, rank limit 1..256".into());
    }
    println!(
        "spatial_search_bench version={} size={size} query_samples={query_count} target_samples={target_count} ranked_limit={limit}",
        env!("CARGO_PKG_VERSION")
    );
    println!("scheduled 4 Hz samples, not measured PTS; full-query normal-rate containment only");
    println!("window_origins: query={query_start:.3} target={target_start:.3}");
    let start = Instant::now();
    let query = load(Path::new(&args[0]), query_start, query_count, size)?;
    let target = load(Path::new(&args[1]), target_start, target_count, size)?;
    println!(
        "decode_seconds={:.6} raster_bytes={}",
        start.elapsed().as_secs_f64(),
        query
            .iter()
            .chain(&target)
            .map(|f| f.pixels().len())
            .sum::<usize>()
    );
    println!(
        "raster_dimensions: query={}x{} target={}x{}",
        query[0].width(),
        query[0].height(),
        target[0].width(),
        target[0].height()
    );
    let left = timed(&query, query_start);
    let right = timed(&target, target_start);
    let start = Instant::now();
    let reference = discover_paged_excerpts(&left, &right)?;
    print_report("exhaustive", &reference, start.elapsed().as_secs_f64());
    let start = Instant::now();
    let ranked = discover_ranked_excerpts(&left, &right, limit)?;
    print_report("ranked", &ranked, start.elapsed().as_secs_f64());
    let reference_starts: std::collections::BTreeSet<_> = reference
        .matches
        .iter()
        .map(|m| m.target_start_index)
        .collect();
    let ranked_starts: std::collections::BTreeSet<_> = ranked
        .matches
        .iter()
        .map(|m| m.target_start_index)
        .collect();
    println!(
        "exact_evidence_equal={}",
        reference.matches == ranked.matches
    );
    println!(
        "missed_starts={:?}",
        reference_starts
            .difference(&ranked_starts)
            .collect::<Vec<_>>()
    );
    println!(
        "added_starts={:?}",
        ranked_starts
            .difference(&reference_starts)
            .collect::<Vec<_>>()
    );
    if multilag {
        let start = Instant::now();
        let multi = discover_multilag_excerpts(&left, &right, None)?;
        print_report("multilag_exhaustive", &multi, start.elapsed().as_secs_f64());
        let start = Instant::now();
        let multi_ranked = discover_multilag_excerpts(&left, &right, Some(limit))?;
        print_report(
            "multilag_ranked",
            &multi_ranked,
            start.elapsed().as_secs_f64(),
        );
        let starts = |report: &ExcerptSearch| {
            report
                .matches
                .iter()
                .map(|hit| hit.target_start_index)
                .collect::<std::collections::BTreeSet<_>>()
        };
        let a = starts(&multi);
        let b = starts(&multi_ranked);
        println!(
            "multilag_exact_evidence_equal={}",
            multi.matches == multi_ranked.matches
        );
        println!(
            "multilag_missed_starts={:?}",
            a.difference(&b).collect::<Vec<_>>()
        );
        println!(
            "multilag_added_starts={:?}",
            b.difference(&a).collect::<Vec<_>>()
        );
        println!(
            "multilag_preserves_strict_evidence={}",
            reference
                .matches
                .iter()
                .all(|hit| multi.matches.contains(hit))
        );
        println!(
            "multilag_new_starts={:?}",
            a.difference(&reference_starts).collect::<Vec<_>>()
        );
    }
    if diagnostics {
        // Keep this deliberately bounded. Use a smaller search window to
        // investigate a known relationship; do not dump media or features.
        diagnose(&left, &right)?;
    }
    Ok(())
}
