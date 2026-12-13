//! Refine an approximate identity alignment using actual native PTS.
use std::path::Path;
use uncopy_core::spatial_features::timestamps::{
    decode_dense_spatial_batch, decode_timestamped_spatial_batch, refine_native_identity,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 7 {
        return Err(
            "usage: spatial_pts_refine QUERY TARGET QUERY_START APPROX_OFFSET QUERY_COUNT TARGET_NATIVE_COUNT SIZE".into(),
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
