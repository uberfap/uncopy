//! Bounded pairwise retrieval followed by independent native-frame verification.
use std::{path::Path, time::Instant};
use uncopy_core::spatial_features::{
    MAX_SPATIAL_BATCH, SPATIAL_FRAME_SIZES, SpatialFrame, decode_spatial_batch,
    discovery::{
        MAX_PAGED_TARGET_SAMPLES, OffsetRetrieval, TimedFrame, audit_sampled_offsets_with_profile,
        propose_sampled_offsets_with_profile,
    },
    native_refinement::refine_native_auto,
    timestamps::{MAX_NATIVE_FRAMES, decode_dense_spatial_batch, decode_timestamped_spatial_batch},
};

fn load(path: &Path, start: f64, count: usize, size: usize) -> std::io::Result<Vec<SpatialFrame>> {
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
        println!("scheduled_decode={}/{}", frames.len(), count);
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() < 10 {
        return Err("usage: spatial_discover_refine QUERY TARGET QUERY_START QUERY_COUNT TARGET_START TARGET_COUNT SIZE PER_PAGE PROPOSALS DENSE_COUNT [--audit EXPECTED_OFFSET] [--hybrid]".into());
    }
    let mut expected = None;
    let mut profile = OffsetRetrieval::Descriptor;
    let mut flags = args[10..].iter();
    while let Some(flag) = flags.next() {
        if flag == "--audit" && expected.is_none() {
            expected = Some(
                flags
                    .next()
                    .ok_or("missing audit offset")?
                    .to_string_lossy()
                    .parse::<f64>()?,
            );
        } else if flag == "--hybrid" && profile == OffsetRetrieval::Descriptor {
            profile = OffsetRetrieval::Hybrid;
        } else {
            return Err("unknown or duplicate discovery option".into());
        }
    }
    let audit = expected.is_some();
    let query = Path::new(&args[0]);
    let target = Path::new(&args[1]);
    let qs: f64 = args[2].to_string_lossy().parse()?;
    let qc: usize = args[3].to_string_lossy().parse()?;
    let ts: f64 = args[4].to_string_lossy().parse()?;
    let tc: usize = args[5].to_string_lossy().parse()?;
    let size: usize = args[6].to_string_lossy().parse()?;
    let per_page: usize = args[7].to_string_lossy().parse()?;
    let limit: usize = args[8].to_string_lossy().parse()?;
    let dense: usize = args[9].to_string_lossy().parse()?;
    if !qs.is_finite()
        || qs < 0.0
        || !ts.is_finite()
        || ts < 0.0
        || !(5..=32).contains(&qc)
        || !(qc..=MAX_PAGED_TARGET_SAMPLES).contains(&tc)
        || !SPATIAL_FRAME_SIZES.contains(&size)
        || !(1..=256).contains(&per_page)
        || !(1..=32).contains(&limit)
        || !(1..=MAX_NATIVE_FRAMES).contains(&dense)
    {
        return Err("invalid discovery arguments".into());
    }
    println!(
        "size={size} query_start={qs} query_count={qc} target_start={ts} target_count={tc} per_page={per_page} refinement_budget={limit} dense_count={dense}"
    );
    println!("retrieval_profile={profile:?}");
    let watched = if let Some(expected) = expected {
        let center = (qs + expected - ts) * 4.0;
        if !center.is_finite() || center < 0.0 || center > (tc - qc) as f64 {
            return Err("audited offset outside search range".into());
        }
        let center = center.round() as usize;
        (center.saturating_sub(4)..=(center + 4).min(tc - qc)).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let started = Instant::now();
    let left = load(query, qs, qc, size)?;
    let right = load(target, ts, tc, size)?;
    println!(
        "scheduled_decode_seconds={:.6}",
        started.elapsed().as_secs_f64()
    );
    let started = Instant::now();
    let l = timed(&left, qs);
    let r = timed(&right, ts);
    let mut proposals = propose_sampled_offsets_with_profile(
        &l,
        &r,
        per_page,
        if audit { 256 } else { limit },
        profile,
    )?;
    println!(
        "retrieval_seconds={:.6} pages={} eligible={} selected={} anchors={} suppressed_keys={} eligible_proposals={} retained={} coarse_added={}",
        started.elapsed().as_secs_f64(),
        proposals.pages,
        proposals.eligible_offsets,
        proposals.selected_offsets,
        proposals.anchor_comparisons,
        proposals.suppressed_posting_keys,
        proposals.eligible_proposals,
        proposals.proposals.len().min(limit),
        proposals.coarse_added_offsets
    );
    if audit {
        for item in audit_sampled_offsets_with_profile(&l, &r, per_page, &watched, profile)? {
            let rank = proposals
                .proposals
                .iter()
                .position(|p| p.target_start_index == item.target_start_index)
                .map(|i| i + 1);
            println!(
                "audit_start={} scheduled_offset={:.6} index_selected={} page_rank={:?} coarse_rank={:?} profile_selected={} spatial_proposal={} global_rank={rank:?} shortlisted={}",
                item.target_start_index,
                ts + item.target_start_index as f64 * 0.25 - qs,
                item.selected_by_index,
                item.page_rank,
                item.coarse_rank,
                item.selected_by_profile,
                item.proposal.is_some(),
                rank.is_some_and(|r| r <= limit)
            );
            if let Some(p) = item.proposal {
                println!(
                    "  audit_frames={}/{} mean_passing_corr={:.9} scale={:.6} rotation_deg={:.6}",
                    p.passing_frames,
                    qc,
                    p.mean_passing_correlation,
                    p.anchor.geometry.transform.scale(),
                    p.anchor.geometry.transform.rotation_radians().to_degrees()
                );
            }
        }
        println!("audit_rank_note=None means not among top 256 selected spatial proposals");
    }
    proposals.proposals.truncate(limit);
    drop(left);
    drop(right);
    let native_query = decode_timestamped_spatial_batch(query, qs, qc, size)?;
    let started = Instant::now();
    let mut hits = 0;
    let mut errors = 0;
    for (i, proposal) in proposals.proposals.iter().enumerate() {
        let offset = proposal.approximate_offset_seconds;
        println!(
            "proposal={i} scheduled_offset={offset:.6} passing_frames={}/{} mean_passing_corr={:.9}",
            proposal.passing_frames, qc, proposal.mean_passing_correlation
        );
        let seek = (native_query[0].seconds() + offset - 0.125).max(0.0);
        let native_target = match decode_dense_spatial_batch(target, seek, dense, size) {
            Ok(frames) => frames,
            Err(error) => {
                errors += 1;
                println!("proposal={i} decode_error={error}");
                continue;
            }
        };
        let report = refine_native_auto(&native_query, &native_target, offset)?;
        if let Some(hit) = report.best {
            hits += 1;
            let evidence = hit.refinement;
            println!(
                "verified_proposal={i} offset={:.9} scale={:.6} rotation_deg={:.6} tx={:.6} ty={:.6} mean_pixel_corr={:.9} timing_error_ms={:.6} motion={}/{} contradictory={} strict_passing_models={} strict_passing_alignments={}",
                evidence.offset_seconds,
                hit.model.scale(),
                hit.model.rotation_radians().to_degrees(),
                hit.model.tx,
                hit.model.ty,
                evidence.mean_pixel_correlation,
                evidence.max_time_error_seconds * 1000.0,
                evidence.sequence.agreeing_transitions,
                evidence.sequence.transitions.len(),
                evidence.sequence.contradictory_transitions,
                report.strict_passing_models,
                hit.strict_passing_alignments
            );
        } else {
            println!(
                "proposal={i} strict_native_match=false models_tested={}",
                report.tested_models
            );
        }
    }
    println!(
        "refinement_seconds={:.6} verified_proposals={hits} decode_errors={errors}",
        started.elapsed().as_secs_f64()
    );
    if errors > 0 {
        return Err("one or more candidate windows could not be decoded".into());
    }
    Ok(())
}
