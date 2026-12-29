//! Human-readable preview of the additive pair analysis API.
//! Text output is not a machine-readable evidence format.
use crate::progress::display_path;
use clap::Args;
use std::{
    io,
    path::PathBuf,
    process::ExitCode,
    sync::Mutex,
    time::{Duration, Instant},
};
use uncopy_core::{
    DecodeOptions, ExcerptOptions, ExcerptSampling, ScanProgress,
    analysis::{self, Analysis, Options, Progress, SpatialOptions},
    audio_tracks,
    coverage::Coverage,
    pair_analysis::Scope,
    spatial_features::pair_search::{Profile, Request},
};

#[derive(Args)]
pub(super) struct PairArgs {
    left: PathBuf,
    right: PathBuf,
    /// Also search ordinary visual intervals.
    #[arg(long)]
    visual: bool,
    /// Probe trailing native frames for up to two eligible ordinary visual matches.
    #[arg(long, requires_all = ["visual", "json_report"])]
    probe_visual_edges: bool,
    /// Reuse ordinary visual fingerprints (strict validation).
    #[arg(long, requires = "visual", value_name = "DIR")]
    visual_cache: Option<PathBuf>,
    /// Concurrent visual file workers (default 1; at most two files).
    #[arg(long, requires = "visual", value_parser = clap::value_parser!(u16).range(1..=32))]
    jobs: Option<u16>,
    /// Experimental hardware acceleration for ordinary visual decoding only.
    #[arg(long, requires = "visual", value_enum)]
    hwaccel: Option<crate::HardwareArg>,
    /// Experimental scale-before-conversion visual decoder profile.
    #[arg(long, requires = "visual")]
    scale_first: bool,
    /// Experimental input decoder threads per visual worker (1..=8).
    #[arg(long, requires = "visual", value_parser = clap::value_parser!(u8).range(1..=8))]
    decoder_threads: Option<u8>,
    /// Independent visual decode workers (default: same as --jobs).
    #[arg(long, requires = "visual", value_parser = clap::value_parser!(u8).range(1..=32))]
    decode_jobs: Option<u8>,
    /// Stream ordinary visual grids where borders permit.
    #[arg(long, requires = "visual")]
    stream_grids: bool,
    /// Retain safely paired partial visual decodes.
    #[arg(long, requires = "visual")]
    recover_partial: bool,
    /// Also search acoustic intervals (not all individual tracks).
    #[arg(long)]
    audio: bool,
    /// Probe bounded native PCM trailing edges for up to two eligible acoustic matches.
    #[arg(long, requires_all = ["audio", "json_report"])]
    probe_audio_edges: bool,
    /// Reuse acoustic interval fingerprints (strict validation).
    #[arg(long, requires = "audio", value_name = "DIR")]
    audio_cache: Option<PathBuf>,
    /// Concurrent acoustic file workers (default 1).
    #[arg(long, requires = "audio", value_parser = clap::value_parser!(u16).range(1..=8))]
    audio_workers: Option<u16>,
    /// Also enumerate media tracks.
    #[arg(long)]
    tracks: bool,
    /// Compare complete decoded audio streams (1–16 per file).
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..=16))]
    audio_tracks: Option<u16>,
    /// Write a new versioned unified JSON report; never overwrite.
    #[arg(long, value_name = "FILE")]
    json_report: Option<PathBuf>,
    /// Print all visual records, including lower-priority alternatives.
    #[arg(long, requires = "visual")]
    all_alignments: bool,
    /// Opt in to bounded spatial research using a private cache directory.
    #[arg(long, requires = "spatial_target_samples", value_name = "DIR")]
    spatial_cache: Option<PathBuf>,
    /// Number of 4 Hz scheduled samples to search in the right file.
    #[arg(long, requires = "spatial_cache", value_parser = clap::value_parser!(u16).range(5..=4096))]
    spatial_target_samples: Option<u16>,
    /// Number of 4 Hz query samples in the left file (default 20).
    #[arg(long, requires = "spatial_cache", value_parser = clap::value_parser!(u16).range(5..=32))]
    spatial_query_samples: Option<u16>,
    /// Maximum consecutive native target frames per candidate (default 256).
    #[arg(long, requires = "spatial_cache", value_parser = clap::value_parser!(u16).range(5..=256))]
    spatial_target_frames: Option<u16>,
    /// Start of the left query window (seconds, default 0).
    #[arg(long, requires = "spatial_cache")]
    spatial_query_start: Option<f64>,
    /// Start of the right target window (seconds, default 0).
    #[arg(long, requires = "spatial_cache")]
    spatial_target_start: Option<f64>,
}

fn coverage(label: &str, scope: Scope, value: &Coverage) {
    println!("  {label} scope: {scope:?}");
    if scope == Scope::NotAnalyzed {
        return;
    }
    println!(
        "    observed extent: {:.3}s; ambiguous: {:.3}s",
        value.observed_seconds(),
        value.ambiguous_seconds()
    );
    match value.unconfirmed_seconds() {
        Some(seconds) => println!("    unconfirmed extent: {seconds:.3}s"),
        None => println!("    total extent unknown"),
    }
}

fn probe_result(label: &str, result: Option<&io::Result<uncopy_core::tracks::Inventory>>) -> bool {
    match result {
        None => {
            println!("{label} track inventory: not requested");
            true
        }
        Some(Ok(inventory)) => {
            println!("{label} track inventory:");
            for stream in inventory.streams() {
                println!(
                    "  stream #{}: {:?}, codec {}, attached picture {}",
                    stream.index,
                    stream.kind,
                    stream.codec.as_deref().unwrap_or("unknown"),
                    stream.attached_picture
                );
            }
            true
        }
        Some(Err(error)) => {
            eprintln!("uncopy: {label} track inventory unavailable: {error}");
            false
        }
    }
}

fn preview(
    report: &Analysis,
    all_alignments: bool,
    native_edges: Option<&crate::pair_native_edge::Check>,
    pcm_edges: Option<&crate::pair_pcm_edge::Check>,
) -> io::Result<bool> {
    let pair = report.pair()?;
    println!(
        "Pair: {} and {}",
        display_path(pair.left.path),
        display_path(pair.right.path)
    );
    println!("Byte evidence: {:?}", pair.bytes);
    let mut complete = true;
    for (label, side) in [("Left", &pair.left), ("Right", &pair.right)] {
        println!("{label} coverage:");
        coverage("Visual", side.visual_scope, &side.visual);
        coverage("Acoustic", side.audio_scope, &side.audio);
        complete &= side.visual_scope != Scope::Incomplete;
        complete &= side.audio_scope != Scope::Incomplete;
    }
    if let Some([left, right]) = native_edges.and_then(|edge| edge.capped_coverage.as_ref()) {
        println!("Probe-capped visual coverage (estimates, not verified continuous coverage):");
        coverage("Left visual", pair.left.visual_scope, left);
        coverage("Right visual", pair.right.visual_scope, right);
    }
    if let Some([left, right]) = pcm_edges.and_then(|edge| edge.capped_coverage.as_ref()) {
        println!(
            "Probe-capped acoustic coverage (decoded-ordinal estimates, not verified continuous coverage):"
        );
        coverage("Left acoustic", pair.left.audio_scope, left);
        coverage("Right acoustic", pair.right.audio_scope, right);
    }
    let review = pair.visual_review();
    println!(
        "Visual evidence: {} record(s); {} priority, {} competing, {} unranked",
        pair.visual_evidence.len(),
        review.priority.len(),
        review.competing.len(),
        review.unranked.len()
    );
    let lookup: std::collections::BTreeMap<_, _> = pair
        .visual_evidence
        .iter()
        .map(|hit| (hit.index, hit))
        .collect();
    let limit = if all_alignments { usize::MAX } else { 20 };
    for index in review
        .priority
        .iter()
        .chain(&review.competing)
        .chain(&review.unranked)
        .take(limit)
    {
        let hit = lookup[index];
        let m = hit.record;
        println!(
            "  record #{} (original direction, swapped={}): {:.3}–{:.3}s -> {:.3}–{:.3}s; {:?}, {:?}, rate {:.6}",
            hit.index,
            hit.swapped,
            m.left_interval.start_seconds,
            m.left_interval.end_seconds,
            m.right_interval.start_seconds,
            m.right_interval.end_seconds,
            m.transform,
            m.spatial_match,
            m.temporal.rate
        );
        let [left, right] = crate::pair_boundaries::extents(m, hit.swapped);
        if let (Some(left), Some(right)) = (left, right) {
            println!(
                "    Sampled timestamps: left {:.3}–{:.3}s, right {:.3}–{:.3}s; trailing estimate without samples: {:.3}s / {:.3}s.",
                left.first,
                left.last,
                right.first,
                right.last,
                left.unsampled_trailing,
                right.unsampled_trailing,
            );
        }
    }
    if !pair.visual_evidence.is_empty() {
        println!("  Visual intervals are estimates, not verified continuous coverage.");
    }
    if pair.visual_evidence.len() > limit {
        println!(
            "  {} additional records retained; use --all-alignments or inspect JSON. Ranking is not confidence.",
            pair.visual_evidence.len() - limit
        );
    }
    println!("Acoustic evidence: {} record(s)", pair.audio_evidence.len());
    for hit in &pair.audio_evidence {
        let m = hit.record;
        println!(
            "  record #{} (original direction, swapped={}): {:.3}s -> {:.3}s, {:.3}s duration",
            hit.index, hit.swapped, m.left_start_seconds, m.right_start_seconds, m.duration_seconds
        );
    }
    complete &= probe_result("Left", report.left_tracks());
    complete &= probe_result("Right", report.right_tracks());
    match report.track_comparison() {
        Ok(Some(comparison)) => {
            for (label, findings) in [("Left", comparison.left), ("Right", comparison.right)] {
                println!("{label} directional track findings:");
                for entry in findings {
                    println!("  stream #{}: {:?}", entry.stream.index, entry.finding);
                }
            }
        }
        Ok(None) => {}
        Err(error) => {
            eprintln!("uncopy: track comparison unavailable: {error}");
            complete = false;
        }
    }
    match report.audio_tracks() {
        None => println!("Decoded audio track comparison: not requested"),
        Some(Err(error)) => {
            eprintln!("uncopy: decoded audio track comparison unavailable: {error}");
            complete = false;
        }
        Some(Ok(audio)) => {
            println!("Decoded audio track comparison:");
            for (label, tracks, findings) in [
                ("Left", &audio.left, audio.left_findings()),
                ("Right", &audio.right, audio.right_findings()),
            ] {
                for (track, entry) in tracks.iter().zip(findings) {
                    println!("  {label} stream #{}: {:?}", entry.index, entry.finding);
                    if !matches!(track.outcome, audio_tracks::Outcome::Decoded(_)) {
                        println!("    decode status: {:?}", track.outcome);
                        complete = false;
                    }
                }
            }
        }
    }
    match report.spatial() {
        None => println!("Experimental spatial search: not requested"),
        Some(Err(error)) => {
            eprintln!("uncopy: spatial search unavailable: {error}");
            complete = false;
        }
        Some(Ok(spatial)) => {
            println!(
                "Experimental spatial search: {} verified, {} rejected, {} unaligned, {} failed, {} skipped",
                spatial.stats.verified,
                spatial.stats.rejected,
                spatial.stats.unaligned,
                spatial.stats.failed,
                spatial.stats.skipped
            );
            complete &= spatial.stats.failed == 0 && spatial.stats.skipped == 0;
            println!("  Native sampled evidence only; not continuous coverage.");
            if spatial.stats.unaligned > 0 {
                println!(
                    "  Unaligned candidates may have insufficient native frame extent; inspect target timestamps in JSON."
                );
            }
        }
    }
    if let Some(visual) = report.visual() {
        crate::reporting::show_fallbacks(visual);
    }
    for issues in [
        report.exact().map(|r| r.issues.as_slice()),
        report.visual().map(|r| r.issues.as_slice()),
        report.audio().map(|r| r.issues.as_slice()),
    ]
    .into_iter()
    .flatten()
    {
        for issue in issues {
            eprintln!("uncopy: {}: {}", display_path(&issue.path), issue.error);
            complete = false;
        }
    }
    println!(
        "Unconfirmed material is not proven unique. Sample equality does not prove timing or metadata retention. No deletion advice."
    );
    Ok(complete)
}

pub(super) fn run(args: PairArgs) -> ExitCode {
    if let Err(error) = crate::reporting::preflight_outputs([args.json_report.as_deref()]) {
        eprintln!("uncopy: {error}");
        return ExitCode::FAILURE;
    }
    let spatial = args.spatial_cache.as_deref().map(|cache| SpatialOptions {
        cache,
        request: Request {
            query_start: args.spatial_query_start.unwrap_or(0.0),
            query_samples: usize::from(args.spatial_query_samples.unwrap_or(20)),
            target_start: args.spatial_target_start.unwrap_or(0.0),
            target_samples: usize::from(args.spatial_target_samples.unwrap_or(0)),
            raster_size: 64,
            attempts: 4,
            target_frames: usize::from(args.spatial_target_frames.unwrap_or(256)),
            profile: Profile::SequenceDense,
        },
    });
    if let Some(config) = spatial
        && (!config.request.query_start.is_finite()
            || !config.request.target_start.is_finite()
            || config.request.query_start < 0.0
            || config.request.target_start < 0.0
            || config.request.target_samples < config.request.query_samples
            || config.request.target_frames < config.request.query_samples)
    {
        eprintln!("uncopy: invalid spatial window");
        return ExitCode::FAILURE;
    }
    let started = Instant::now();
    let last = Mutex::new(started);
    let observer = |event| {
        let mut last = last.lock().unwrap();
        let message = match event {
            Progress::Stage(name) => Some(name.to_owned()),
            Progress::Visual(ScanProgress::StageStarted { stage, .. }) => {
                Some(format!("Visual: {stage}"))
            }
            Progress::Visual(ScanProgress::VideoProgress {
                seconds, duration, ..
            }) if last.elapsed() >= Duration::from_secs(2) => {
                Some(format!("Visual decode: {seconds:.1}/{duration:.1}s"))
            }
            Progress::Visual(ScanProgress::MatchProgress {
                phase,
                completed,
                total,
                ..
            }) if last.elapsed() >= Duration::from_secs(2) => {
                Some(format!("Visual {phase}: {completed}/{total}"))
            }
            Progress::Audio(event)
                if event.completed == 0
                    || event.completed == event.total
                    || last.elapsed() >= Duration::from_secs(2) =>
            {
                Some(format!(
                    "Acoustic {:?}: {}/{}",
                    event.stage, event.completed, event.total
                ))
            }
            _ => None,
        };
        if let Some(message) = message {
            eprintln!(
                "uncopy: [{:.1}s] {message}",
                started.elapsed().as_secs_f64()
            );
            *last = Instant::now();
        }
    };
    let result = analysis::analyze_with_progress(
        &args.left,
        &args.right,
        Options {
            visual: args.visual.then_some(ExcerptOptions {
                sampling: ExcerptSampling::Dense,
                ..ExcerptOptions::default()
            }),
            visual_cache: args.visual_cache.as_deref(),
            visual_decoder: DecodeOptions {
                hardware: args.hwaccel.unwrap_or(crate::HardwareArg::Software).into(),
                scale_first: args.scale_first,
                recover_partial: args.recover_partial,
                decoder_threads: args.decoder_threads.unwrap_or(1),
                stream_grids: args.stream_grids,
                decode_jobs: args.decode_jobs,
                checkpoint_seconds: None,
                checkpoint_batch_windows: None,
                checkpoint_auto_min_seconds: None,
                checkpoint_continuous: false,
            },
            visual_jobs: usize::from(args.jobs.unwrap_or(1)),
            audio: args.audio,
            audio_cache: args.audio_cache.as_deref(),
            audio_workers: usize::from(args.audio_workers.unwrap_or(1)),
            tracks: args.tracks,
            audio_track_limit: args.audio_tracks.map(usize::from),
            spatial,
            ..Options::default()
        },
        &observer,
    )
    .and_then(|report| {
        let native_edges = if args.probe_visual_edges {
            eprintln!("uncopy: probe bounded native visual edges");
            Some(crate::pair_native_edge::check(&report)?)
        } else {
            None
        };
        let pcm_edges = if args.probe_audio_edges {
            eprintln!("uncopy: probe bounded native PCM acoustic edges");
            Some(crate::pair_pcm_edge::check(&report)?)
        } else {
            None
        };
        if let Some(path) = &args.json_report {
            eprintln!(
                "uncopy: [{:.1}s] Export unified JSON",
                started.elapsed().as_secs_f64()
            );
            crate::pair_report::export(path, &report, native_edges.as_ref(), pcm_edges.as_ref())?;
        }
        eprintln!(
            "uncopy: [{:.1}s] Summarize evidence",
            started.elapsed().as_secs_f64()
        );
        preview(
            &report,
            args.all_alignments,
            native_edges.as_ref(),
            pcm_edges.as_ref(),
        )
    });
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("uncopy: {error}");
            ExitCode::FAILURE
        }
    }
}
