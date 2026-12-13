//! Structured spatial observations. Model coordinates refer to the decoded
//! aspect-preserving grayscale raster profile, not full-resolution pixels.
use serde_json::{Value, json};
use std::io;
use uncopy_core::{
    analysis::Analysis,
    spatial_features::{
        correspondence::Similarity,
        library_verification::{NativeTime, Outcome, Verdict},
        pair_search::{Profile, Request},
        timestamps::SimilarityRefinement,
    },
};

fn request(r: Request) -> Value {
    json!({
        "profile": match r.profile {
            Profile::PostingBaseline => "posting_baseline",
            Profile::SequenceDense => "sequence_dense",
        },
        "query_start_seconds": r.query_start,
        "query_samples": r.query_samples,
        "target_start_seconds": r.target_start,
        "target_samples": r.target_samples,
        "raster_long_edge": r.raster_size,
        "attempt_limit": r.attempts,
        "target_frame_limit": r.target_frames,
        "scheduled_hz": 4,
    })
}

fn time(t: &NativeTime) -> Value {
    json!({"pts": t.pts, "time_base_num": t.time_base_num, "time_base_den": t.time_base_den})
}

fn model(m: Similarity) -> Value {
    json!({"a": m.a, "b": m.b, "tx": m.tx, "ty": m.ty})
}

fn assignment(r: &SimilarityRefinement, count: usize, target_count: usize) -> io::Result<Value> {
    if r.paired_target_indices.len() != count
        || r.paired_target_indices.iter().any(|&i| i >= target_count)
        || r.paired_target_indices.windows(2).any(|w| w[0] >= w[1])
    {
        return Err(io::Error::other("invalid native target assignment"));
    }
    Ok(json!({
        "offset_seconds": r.offset_seconds,
        "paired_target_indices": r.paired_target_indices,
        "max_time_error_seconds": r.max_time_error_seconds,
        "mean_pixel_correlation": r.mean_pixel_correlation,
        "sequence": {
            "accepted": r.sequence.accepted,
            "offset_seconds": r.sequence.offset_seconds,
            "sampled_span_seconds": r.sequence.sampled_span_seconds,
            "agreeing_transitions": r.sequence.agreeing_transitions,
            "contradictory_transitions": r.sequence.contradictory_transitions,
            "frames": r.sequence.frames.iter().map(|p| json!({
                "sampled": p.sampled,
                "overlapping": p.overlapping,
                "informative_tiles": p.informative_tiles,
                "agreeing_tiles": p.agreeing_tiles,
                "correlation": p.correlation,
                "accepted": p.accepted,
            })).collect::<Vec<_>>(),
            "transitions": r.sequence.transitions.iter().map(|p| json!({
                "overlapping": p.overlapping,
                "informative_tiles": p.informative_tiles,
                "agreeing_tiles": p.agreeing_tiles,
                "correlation": p.correlation,
                "informative": p.informative,
                "contradictory": p.contradictory,
                "accepted": p.accepted,
            })).collect::<Vec<_>>(),
        },
    }))
}

pub(super) fn document(report: &Analysis) -> io::Result<Value> {
    let Some(result) = report.spatial() else {
        return Ok(json!({"status": "not_requested"}));
    };
    let requested = report.spatial_request().map(request);
    let spatial = match result {
        Err(error) => {
            return Ok(json!({
                "status": "unavailable",
                "request": requested,
                "error": error.to_string(),
            }));
        }
        Ok(value) => value,
    };
    let count = spatial.query_times.len();
    let mut attempts = Vec::new();
    if spatial.attempts.len() != spatial.shortlist.candidates.len() {
        return Err(io::Error::other("inconsistent spatial attempt count"));
    }
    for (index, attempt) in spatial.attempts.iter().enumerate() {
        let c = &attempt.candidate;
        if c != &spatial.shortlist.candidates[index] {
            return Err(io::Error::other("inconsistent spatial candidate order"));
        }
        let outcome = match &attempt.outcome {
            Outcome::Unavailable(error) => {
                json!({"status": "unavailable", "error": error.to_string()})
            }
            Outcome::DecodeFailed(error) => {
                json!({"status": "decode_failed", "error": error.to_string()})
            }
            Outcome::RefinementFailed(error) => {
                json!({"status": "refinement_failed", "error": error.to_string()})
            }
            Outcome::BudgetSkipped => json!({"status": "budget_skipped"}),
            Outcome::Checked(window) => {
                let n = window.target_times.len();
                let r = &window.refinement;
                let best = r
                    .best
                    .as_ref()
                    .map(|hit| {
                        Ok::<_, io::Error>(json!({
                            "model": model(hit.model),
                            "strict_passing_alignments": hit.strict_passing_alignments,
                            "assignment": assignment(&hit.refinement, count, n)?,
                        }))
                    })
                    .transpose()?;
                let diagnostics = r.models.iter().map(|m| {
                    let p = &m.report;
                    Ok::<_, io::Error>(json!({
                        "model": model(m.model),
                        "distinct_alignments": p.distinct_alignments,
                        "max_passing_prefix": p.max_passing_prefix,
                        "pixel_passing_alignments": p.pixel_passing_alignments,
                        "invalid_timing_alignments": p.invalid_timing_alignments,
                        "strict_passing_alignments": p.strict_passing_alignments,
                        "best": p.best.as_ref().map(|hit| assignment(hit, count, n)).transpose()?,
                        "best_rejected": p.best_rejected.as_ref().map(|hit| assignment(hit, count, n)).transpose()?,
                    }))
                }).collect::<io::Result<Vec<_>>>()?;
                json!({
                    "status": match window.verdict() {
                        Verdict::Verified => "verified",
                        Verdict::Rejected => "rejected",
                        Verdict::Unaligned => "unaligned",
                    },
                    "seek_seconds": window.seek_seconds,
                    "target_times": window.target_times.iter().map(time).collect::<Vec<_>>(),
                    "best": best,
                    "tested_models": r.tested_models,
                    "strict_passing_models": r.strict_passing_models,
                    "budget_proposals_skipped": r.budget_proposals_skipped,
                    "dense_tested_models": r.dense_tested_models,
                    "pooled_tested_models": r.pooled_tested_models,
                    "models": diagnostics,
                })
            }
        };
        attempts.push(json!({
            "index": index,
            "candidate": {
                "page_key": blake3::Hash::from_bytes(c.page_key.to_bytes()).to_hex().to_string(),
                "page_start_index": c.page_start_index,
                "target_seconds": c.target_seconds,
                "approximate_offset_seconds": c.approximate_offset_seconds,
                "consistency_score": c.consistency_score,
                "descriptor_score": c.descriptor_score,
                "coarse_score": c.coarse_score,
                "file_rank": c.file_rank,
            },
            "outcome": outcome,
        }));
    }
    Ok(json!({
        "status": if spatial.stats.failed > 0 || spatial.stats.skipped > 0 { "incomplete" } else { "reported_profile" },
        "request": requested,
        "query_side": "left",
        "target_side": "right",
        "time_origin": "normalized_ffmpeg_filter_pts",
        "continuous_coverage": false,
        "query_times": spatial.query_times.iter().map(time).collect::<Vec<_>>(),
        "retrieval": {
            "eligible_starts": spatial.shortlist.eligible_starts,
            "supported_starts": spatial.shortlist.supported_starts,
            "omitted_per_file": spatial.shortlist.omitted_per_file,
            "omitted_global": spatial.shortlist.omitted_global,
            "suppressed_buckets": spatial.shortlist.suppressed_buckets,
        },
        "stats": {
            "verified": spatial.stats.verified,
            "rejected": spatial.stats.rejected,
            "unaligned": spatial.stats.unaligned,
            "failed": spatial.stats.failed,
            "skipped": spatial.stats.skipped,
        },
        "attempts": attempts,
    }))
}
