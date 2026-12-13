//! Compare bounded approximate offset retrieval against exhaustive search
//! on identical decoded real-video windows. No files are modified.
use std::{io, path::Path, time::Instant};
use uncopy_core::spatial_features::{
    MAX_SPATIAL_BATCH, SPATIAL_FRAME_SIZES, SpatialFrame, decode_spatial_batch,
    discovery::{
        ExcerptSearch, MAX_PAGED_TARGET_SAMPLES, TimedFrame, discover_paged_excerpts,
        discover_ranked_excerpts,
    },
    temporal::MAX_ALIGNED_PAIRS,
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
        "{label}: seconds={elapsed:.6} pages={} eligible={} selected={} anchors={} proposals={} verified={} suppressed_keys={} hits={}",
        report.pages,
        report.candidate_offsets,
        report.selected_offsets,
        report.anchor_comparisons,
        report.frame_proposals,
        report.verified_sequences,
        report.suppressed_posting_keys,
        report.matches.len()
    );
    for hit in &report.matches {
        let model = hit.anchor.geometry.transform;
        println!(
            "{label}_hit: query={:.3}..{:.3} target={:.3}..{:.3} start_index={} scale={:.5} rotation_deg={:.3} offset={:.3} inliers={} motion_agreements={}",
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
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 8 {
        return Err("usage: spatial_search_bench QUERY TARGET QUERY_START QUERY_SAMPLES TARGET_START TARGET_SAMPLES SIZE RANKED_LIMIT".into());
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
    {
        return Err("invalid benchmark arguments; use query samples 5..32, target samples query..8192, size 64/96/128, rank limit 1..256".into());
    }
    println!(
        "spatial_search_bench version={} size={size} query_samples={query_count} target_samples={target_count} ranked_limit={limit}",
        env!("CARGO_PKG_VERSION")
    );
    println!("scheduled 4 Hz samples, not measured PTS; full-query normal-rate containment only");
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
    Ok(())
}
