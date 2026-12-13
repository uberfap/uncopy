//! Human-readable preview of the additive pair analysis API.
//! Text output is not a machine-readable evidence format.
use crate::progress::display_path;
use clap::Args;
use std::{io, path::PathBuf, process::ExitCode};
use uncopy_core::{
    ExcerptOptions, ExcerptSampling,
    analysis::{self, Analysis, Options},
    audio_tracks,
    coverage::Coverage,
    pair_analysis::Scope,
};

#[derive(Args)]
pub(super) struct PairArgs {
    left: PathBuf,
    right: PathBuf,
    /// Also search ordinary visual intervals.
    #[arg(long)]
    visual: bool,
    /// Also search acoustic intervals (not all individual tracks).
    #[arg(long)]
    audio: bool,
    /// Also enumerate media tracks.
    #[arg(long)]
    tracks: bool,
    /// Compare complete decoded audio streams (1–16 per file).
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..=16))]
    audio_tracks: Option<u16>,
    /// Write a new versioned unified JSON report; never overwrite.
    #[arg(long, value_name = "FILE")]
    json_report: Option<PathBuf>,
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

fn preview(report: &Analysis) -> io::Result<bool> {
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
    println!("Visual evidence: {} record(s)", pair.visual_evidence.len());
    for hit in &pair.visual_evidence {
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
    let result = analysis::analyze(
        &args.left,
        &args.right,
        Options {
            visual: args.visual.then_some(ExcerptOptions {
                sampling: ExcerptSampling::Dense,
                ..ExcerptOptions::default()
            }),
            audio: args.audio,
            tracks: args.tracks,
            audio_track_limit: args.audio_tracks.map(usize::from),
            ..Options::default()
        },
    )
    .and_then(|report| {
        if let Some(path) = &args.json_report {
            crate::pair_report::export(path, &report)?;
        }
        preview(&report)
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
