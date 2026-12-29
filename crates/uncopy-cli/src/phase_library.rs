use clap::Args;
use serde_json::{Value, json};
use std::{path::PathBuf, process::ExitCode};
use uncopy_core::spatial_features::phase_probe::{
    Hit,
    library::{Role, discover},
};

#[derive(Args)]
pub(super) struct Options {
    /// Maximum scheduled comparisons, 0 to plan only (hard cap 64).
    #[arg(long, default_value_t = 8)]
    max_pairs: usize,
    /// Two to 32 explicit source files. Directories are not expanded.
    #[arg(required = true, value_name = "FILE", num_args = 2..=32)]
    files: Vec<PathBuf>,
}

pub(super) fn hit(h: &Hit) -> Value {
    json!({
        "offset_seconds": h.offset_seconds, "held_out_pairs": h.aligned_pts.len(),
        "aligned_pts": h.aligned_pts, "query_time_base": h.query_time_base,
        "target_time_base": h.target_time_base,
        "sampled_span_seconds": h.sampled_span_seconds, "agreeing_transitions": h.agreeing_transitions,
        "max_pts_error_seconds": h.max_pts_error_seconds
    })
}

pub(super) fn run(args: Options) -> ExitCode {
    let survey = match discover(&args.files, args.max_pairs) {
        Ok(survey) => survey,
        Err(e) => {
            eprintln!("uncopy: phase library failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    let w = survey.work;
    let sources: Vec<_> = survey.sources.iter().map(|s| json!({
        "path":s.path, "duration_hint_seconds":s.duration_hint,
        "role":match s.role {
            Role::ShortQuery => "short_query", Role::LongTarget => "long_target",
            Role::OutsideProfile => "outside_profile", Role::UnknownDuration => "unknown_duration"
        },
        "revalidated_blake3":s.digest, "retained_frames":s.frames,
        "target_tail_outside_window":s.role==Role::LongTarget && s.duration_hint.is_some_and(|d| d>64.0),
        "issue":s.preparation_error,
    })).collect();
    let pairs: Vec<_> = survey
        .pairs
        .iter()
        .map(|p| {
            json!({
                "query_index":p.sources[0],"target_index":p.sources[1],"status":p.status,
                "checked_hypotheses":p.result.as_ref().map(|r| r.checked_hypotheses),
                "sampled_hits":p.result.as_ref().map(|r|r.hits.iter().map(hit).collect::<Vec<_>>())
            })
        })
        .collect();
    println!(
        "{}",
        json!({
            "format":"uncopy.phase-library","schema_version":1,
            "profile":"Short queries vs long targets, first 64 seconds only. No absence, uniqueness, complete coverage, audio, or deletion conclusion.",
            "max_pairs":args.max_pairs,"eligible_pairs":pairs.len(),
            "budget_skipped_pairs":pairs.len().saturating_sub(args.max_pairs),
            "sources": sources, "pairs":pairs,
            "work":{ "metadata_probes":w.metadata_probes,"hash_attempts":w.hash_attempts,
                "completed_full_hash_bytes":w.completed_hash_bytes,"query_decode_attempts":w.query_decode_attempts,
                "target_decode_attempts":w.target_decode_attempts,"checked_pairs":w.checked_pairs,
                "checked_hypotheses":w.checked_hypotheses }
        })
    );
    if survey.sources.iter().any(|s| s.preparation_error.is_some()) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
