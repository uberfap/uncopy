//! Refine an approximate alignment using actual native PTS.
use std::path::Path;
use uncopy_core::spatial_features::{
    correspondence::Similarity,
    native_refinement::refine_native_auto,
    timestamps::{
        decode_dense_spatial_batch, decode_timestamped_spatial_batch, refine_native_identity,
        refine_native_similarity,
    },
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let auto = args.len() == 8 && args[7] == "--auto";
    if args.len() != 7 && !auto && (args.len() != 12 || args[7] != "--similarity") {
        return Err(
            "usage: spatial_pts_refine QUERY TARGET QUERY_START APPROX_OFFSET QUERY_COUNT TARGET_NATIVE_COUNT SIZE [--auto | --similarity A B TX TY]".into(),
        );
    }
    let start: f64 = args[2].to_string_lossy().parse()?;
    let offset: f64 = args[3].to_string_lossy().parse()?;
    let count: usize = args[4].to_string_lossy().parse()?;
    let dense: usize = args[5].to_string_lossy().parse()?;
    let size: usize = args[6].to_string_lossy().parse()?;
    if !(5..=32).contains(&count) || !offset.is_finite() {
        return Err("invalid query count or approximate offset".into());
    }
    let left = decode_timestamped_spatial_batch(Path::new(&args[0]), start, count, size)?;
    let target_seek = (left[0].seconds() + offset - 0.125).max(0.0);
    let right = decode_dense_spatial_batch(Path::new(&args[1]), target_seek, dense, size)?;
    println!(
        "query_native_span={:.9}..{:.9} target_native_span={:.9}..{:.9} approximate_offset={offset:.9}",
        left[0].seconds(),
        left[count - 1].seconds(),
        right[0].seconds(),
        right[dense - 1].seconds()
    );
    if right[dense - 1].seconds() < left[count - 1].seconds() + offset + 0.125 {
        println!("warning: target native window may not cover full refinement range");
    }
    if auto {
        let started = std::time::Instant::now();
        let report = refine_native_auto(&left, &right, offset)?;
        println!(
            "auto_refinement: seconds={:.6} eligible_anchors={} compared_anchors={} pixel_proposals={} similar_skipped={} budget_skipped={} models_tested={} strict_passing_models={} consensus_candidates={} polished_models={}",
            started.elapsed().as_secs_f64(),
            report.eligible_anchor_pairs,
            report.compared_anchor_pairs,
            report.pixel_passing_proposals,
            report.similar_proposals_skipped,
            report.budget_proposals_skipped,
            report.tested_models,
            report.strict_passing_models,
            report.consensus_candidates,
            report.polished_models
        );
        let Some(hit) = report.best else {
            println!("auto_refinement_found=false");
            return Ok(());
        };
        println!(
            "auto_refinement_found=true offset={:.9} max_time_error_ms={:.6} mean_pixel_corr={:.9} strict_accepted={} frame_pass={}/{} motion={}/{} contradictory={} strict_passing_alignments={}",
            hit.refinement.offset_seconds,
            hit.refinement.max_time_error_seconds * 1000.0,
            hit.refinement.mean_pixel_correlation,
            hit.refinement.sequence.accepted,
            hit.refinement
                .sequence
                .frames
                .iter()
                .filter(|f| f.accepted)
                .count(),
            count,
            hit.refinement.sequence.agreeing_transitions,
            hit.refinement.sequence.transitions.len(),
            hit.refinement.sequence.contradictory_transitions,
            hit.strict_passing_alignments
        );
        println!(
            "model: a={:.9} b={:.9} tx={:.9} ty={:.9} scale={:.6} rotation_deg={:.6} profile={:?}",
            hit.model.a,
            hit.model.b,
            hit.model.tx,
            hit.model.ty,
            hit.model.scale(),
            hit.model.rotation_radians().to_degrees(),
            hit.anchor.as_ref().map(|anchor| anchor.profile)
        );
        for (i, &j) in hit.refinement.paired_target_indices.iter().enumerate() {
            println!(
                "pair={i} query_time={:.9} target_time={:.9} observed_offset={:.9} corr={:?}",
                left[i].seconds(),
                right[j].seconds(),
                right[j].seconds() - left[i].seconds(),
                hit.refinement.sequence.frames[i].correlation
            );
        }
        return Ok(());
    }
    if args.len() == 12 {
        let model = Similarity {
            a: args[8].to_string_lossy().parse()?,
            b: args[9].to_string_lossy().parse()?,
            tx: args[10].to_string_lossy().parse()?,
            ty: args[11].to_string_lossy().parse()?,
        };
        let report = refine_native_similarity(&left, &right, offset, model)?;
        println!(
            "similarity_refinement: distinct_alignments={} pixel_passing={} strict_passing={}",
            report.distinct_alignments,
            report.pixel_passing_alignments,
            report.strict_passing_alignments
        );
        let Some(result) = report.best else {
            println!("similarity_refinement_found=false");
            return Ok(());
        };
        println!(
            "similarity_refinement_found=true offset={:.9} max_time_error_ms={:.6} mean_pixel_corr={:.9} strict_accepted={} frame_pass={}/{} motion={}/{} contradictory={}",
            result.offset_seconds,
            result.max_time_error_seconds * 1000.0,
            result.mean_pixel_correlation,
            result.sequence.accepted,
            result.sequence.frames.iter().filter(|f| f.accepted).count(),
            count,
            result.sequence.agreeing_transitions,
            result.sequence.transitions.len(),
            result.sequence.contradictory_transitions
        );
        for (i, &j) in result.paired_target_indices.iter().enumerate() {
            println!(
                "pair={i} query_time={:.9} target_time={:.9} observed_offset={:.9} corr={:?}",
                left[i].seconds(),
                right[j].seconds(),
                right[j].seconds() - left[i].seconds(),
                result.sequence.frames[i].correlation
            );
        }
        return Ok(());
    }
    let Some(result) = refine_native_identity(&left, &right, offset)? else {
        println!("refinement_found=false (no unique supported local alignment)");
        return Ok(());
    };
    println!(
        "refinement_found=true offset={:.9} supporting_queries={} exact_pairs={}/{} max_time_error_ms={:.6} strict_accepted={} frame_pass={}/{} motion={}/{} contradictory={}",
        result.offset_seconds,
        result.supporting_queries,
        result.exact_pairs,
        count,
        result.max_time_error_seconds * 1000.0,
        result.sequence.accepted,
        result.sequence.frames.iter().filter(|f| f.accepted).count(),
        count,
        result.sequence.agreeing_transitions,
        result.sequence.transitions.len(),
        result.sequence.contradictory_transitions
    );
    for (i, &j) in result.paired_target_indices.iter().enumerate() {
        println!(
            "pair={i} query_time={:.9} target_time={:.9} observed_offset={:.9} corr={:?}",
            left[i].seconds(),
            right[j].seconds(),
            right[j].seconds() - left[i].seconds(),
            result.sequence.frames[i].correlation
        );
    }
    Ok(())
}
