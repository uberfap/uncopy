use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};

// Keep normal stdout/stderr separation while mirroring visual scan output
// into an optional native text log. The macros are visible to submodules.
macro_rules! println {
    () => { crate::logging::line(false, format_args!("")) };
    ($($arg:tt)*) => { crate::logging::line(false, format_args!($($arg)*)) };
}
macro_rules! eprintln {
    () => { crate::logging::line(true, format_args!("")) };
    ($($arg:tt)*) => { crate::logging::line(true, format_args!($($arg)*)) };
}
mod logging;
mod pair_boundaries;
mod pair_native_edge;
mod pair_pcm_edge;
mod pair_preview;
mod pair_report;
mod phase_library;
mod progress;
mod quality_map;
mod reporting;
use uncopy_core::{
    CacheValidation, DecodeOptions, DecodePlan, ExcerptOptions, ExcerptSampling, FileSelection,
    HardwareAcceleration, ScanExecution, ScanMetrics, ScanProgress, ScanReport, SpatialMatch,
    TimelineSide, scan,
};

#[derive(Parser)]
#[command(name = "uncopy", version, about = "Find duplicate media files")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Preview unified evidence for two files; no deletion advice (beta).
    AnalyzePair(pair_preview::PairArgs),
    /// Inspect native detail and repeated frames over a video interval (seconds).
    Quality {
        path: PathBuf,
        #[arg(long, default_value_t = 0.0)]
        start: f64,
        #[arg(long)]
        end: f64,
    },
    /// Map local edge definition over manually aligned video spans; no deletion verdict.
    QualityMap(quality_map::Args),
    /// Find overlapping video intervals, including short rotated excerpts.
    FindExcerpts {
        /// Internal desktop worker: wait for process-tree containment before scanning.
        #[arg(long, hide = true, requires_all = ["progress_json", "json_report"])]
        desktop_worker: bool,
        /// Control the target visual sampling rate across the scan.
        #[arg(long, value_enum, default_value = "adaptive")]
        sampling: SamplingArg,
        /// Recover some visual excerpts hidden by saturated bands (experimental, short queries first).
        #[arg(long)]
        saturation_replay: bool,
        /// Independently search normalized luminance (experimental).
        #[arg(long)]
        photometric_search: bool,
        /// Independently search fixed-rate reverse playback (experimental).
        #[arg(long)]
        reverse_search: bool,
        /// Fit fixed non-orthogonal rotations independently (experimental).
        #[arg(long)]
        rotation_search: bool,
        /// Find translated overlaps and fixed-scale insets (experimental).
        #[arg(long)]
        local_search: bool,
        /// Preferred local target files per shard (default 16; 0 uses only the sample cap).
        #[arg(long, requires = "local_search")]
        local_shard_files: Option<usize>,
        /// Search moderate asymmetric crops (slower, experimental).
        #[arg(long)]
        crop_search: bool,
        /// Search bounded localized visual differences (experimental).
        #[arg(long)]
        overlay_search: bool,
        /// Search constant playback speed changes (experimental).
        #[arg(long)]
        rate_search: bool,
        /// Reuse versioned fingerprints in this local cache directory.
        #[arg(long, value_name = "DIR")]
        cache_dir: Option<PathBuf>,
        /// Trust unchanged file metadata to skip source hashing and probing.
        #[arg(long, requires = "cache_dir")]
        fast_cache: bool,
        #[command(flatten)]
        execution: ExecutionArgs,
        #[command(flatten)]
        output: OutputArgs,
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,
    },
    /// Map shared, reordered and unmatched ranges between edited videos.
    CompareTimelines {
        /// Adaptive targets 8 Hz for short edits inside longer videos.
        #[arg(long, value_enum, default_value = "adaptive")]
        sampling: SamplingArg,
        /// Search moderate asymmetric crops (slower, experimental).
        #[arg(long)]
        crop_search: bool,
        /// Search bounded localized visual differences (experimental).
        #[arg(long)]
        overlay_search: bool,
        /// Search constant playback speed changes (experimental).
        #[arg(long)]
        rate_search: bool,
        /// Reuse versioned fingerprints in this local cache directory.
        #[arg(long, value_name = "DIR")]
        cache_dir: Option<PathBuf>,
        /// Trust unchanged file metadata to skip source hashing and probing.
        #[arg(long, requires = "cache_dir")]
        fast_cache: bool,
        #[command(flatten)]
        execution: ExecutionArgs,
        /// Also summarize coverage against all directly matched library peers.
        #[arg(long)]
        library_summary: bool,
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,
    },
    /// Find likely full-length video re-encodes using sampled frames.
    SimilarVideos {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Find shared acoustic intervals independently of visual evidence (experimental).
    FindAudio {
        /// Write independent audio evidence to a new JSON file.
        #[arg(long, value_name = "FILE")]
        json_report: Option<PathBuf>,
        /// Reuse content-addressed acoustic fingerprints in this directory.
        #[arg(long, value_name = "DIR")]
        cache_dir: Option<PathBuf>,
        /// Trust matching file metadata for cached fingerprints; may miss source edits.
        #[arg(long, requires = "cache_dir")]
        fast_cache: bool,
        /// Concurrent audio decode/load workers (0 = automatic, 1 to 8).
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u16).range(0..=8))]
        workers: u16,
        /// Concurrent verification workers (1 to 8, default serial).
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u16).range(1..=8))]
        verify_workers: u16,
        /// Experimental sparse-signal verification (may add false positives).
        #[arg(long)]
        signal_aware: bool,
        /// Suppress near-duplicate intervals without joining separate matches.
        #[arg(long)]
        consolidate: bool,
        /// Minimum reported interval duration in seconds (not a retrieval threshold).
        #[arg(long, default_value_t = 0.0)]
        min_duration: f64,
        /// Experimental bounded recovery of frequent landmark postings.
        #[arg(long)]
        recover_frequent_keys: bool,
        /// Also look up the second spectral peak in the existing index (bounded; experimental).
        #[arg(long)]
        secondary_anchors: bool,
        /// Disable acoustic stage progress on stderr.
        #[arg(long)]
        no_progress: bool,
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,
    },
    /// Search a small explicit file list for short clips; bounded opt-in native phase survey.
    FindPhaseExcerpts(phase_library::Options),
    /// Search a bounded target window for a short clip at native frame phases (experimental).
    ProbePhase {
        /// Short query file (2 to 8 seconds of native video, at most 255 frames).
        query: PathBuf,
        /// Search the first 64 seconds from the given target start.
        target: PathBuf,
        #[arg(long, default_value_t = 0.0)]
        target_start: f64,
    },
    /// Diagnose a known acoustic offset in two short inputs (experimental).
    ProbeAudio {
        left: PathBuf,
        right: PathBuf,
        /// Right decoded-audio time minus left time, in seconds.
        #[arg(long, allow_hyphen_values = true)]
        offset: f64,
    },
    /// Recheck a known same-time mono PCM edge in bounded decoded samples (experimental).
    ProbePcmEdge {
        left: PathBuf,
        right: PathBuf,
        /// Estimated boundary in decoded PCM seconds, from 0.25 to 29.75.
        #[arg(long)]
        at: f64,
    },
    /// Compare normalized audio in the first audio track of two files (requires ffmpeg).
    CompareAudio { left: PathBuf, right: PathBuf },
    /// Find exact matches in local folders or among explicitly named files.
    Scan {
        /// Include every regular file in scanned directories.
        #[arg(long)]
        all_files: bool,
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,
    },
}

#[derive(Args)]
struct OutputArgs {
    /// Print direct pair summaries instead of individual intervals.
    #[arg(long)]
    summary: bool,
    /// Write all evidence to a new UTF-8 JSON file (never overwrite).
    #[arg(long, value_name = "FILE")]
    json_report: Option<PathBuf>,
    /// Experimental high-resolution evidence for the top-ranked alignment of each direct pair.
    #[arg(long, requires = "json_report", value_name = "FILE")]
    detail_report: Option<PathBuf>,
}

#[derive(Args, Clone)]
struct ExecutionArgs {
    /// Concurrent file workers (default: up to four logical CPUs).
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..=32))]
    jobs: Option<u16>,
    /// Independent visual decode workers (default: same as --jobs).
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=32))]
    decode_jobs: Option<u8>,
    /// Experimental additional software workers alongside CUDA planar.
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=31))]
    software_decode_jobs: u8,
    /// Independent input thread count for the software lane.
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=8))]
    software_decode_threads: Option<u8>,
    /// Experimental additional Intel Quick Sync workers alongside CUDA planar.
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=31))]
    qsv_decode_jobs: u8,
    /// Relative per-worker CUDA, software, QSV throughput (three integers, 1..=1000).
    #[arg(long, value_name = "CUDA,SOFTWARE,QSV", value_parser = parse_lane_weights)]
    decode_lane_weights: Option<[u16; 3]>,
    /// Experimental software input-thread budget (auto or 1..256).
    /// Sets up to four workers with up to four decoder threads each.
    #[arg(
        long,
        value_name = "auto|N",
        value_parser = parse_decode_budget,
        conflicts_with_all = ["decode_jobs", "decoder_threads"]
    )]
    decode_cpu_budget: Option<u16>,
    /// Experimental resumable software windows, strict cache and supported CFR media only.
    #[arg(long, value_parser = clap::value_parser!(u32).range(5..=120))]
    checkpoint_seconds: Option<u32>,
    /// Verify multiple pending windows per full-source hash (default 1; bounded memory).
    #[arg(long, requires = "checkpoint_seconds", value_parser = clap::value_parser!(u8).range(1..=8))]
    checkpoint_batch_windows: Option<u8>,
    /// Opt in to sequential decoding below this duration or for unsupported timelines.
    #[arg(long, requires = "checkpoint_seconds", value_parser = clap::value_parser!(u32).range(1..=21600))]
    checkpoint_auto_min_seconds: Option<u32>,
    /// Experimental continuous checkpoint decoder session (software only).
    #[arg(long, requires = "checkpoint_seconds")]
    checkpoint_continuous: bool,
    /// Disable live progress on stderr; retain final performance statistics.
    #[arg(long)]
    no_progress: bool,
    /// Also emit versioned machine-readable progress records on stderr.
    #[arg(long, conflicts_with = "no_progress")]
    progress_json: bool,
    /// Mirror progress, results and diagnostics to a new UTF-8 text log.
    #[arg(long, value_name = "FILE")]
    log_file: Option<PathBuf>,
    /// Experimental combined scale and color conversion; separate cache identity.
    #[arg(long)]
    scale_first: bool,
    /// Experimental input decoder threads per file worker (1..=8).
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=8))]
    decoder_threads: u8,
    /// Experimental streaming of full-frame grids (crop search still spools).
    #[arg(long)]
    stream_grids: bool,
    /// Experimental FFmpeg hardware acceleration request (not guaranteed).
    #[arg(long, value_enum, default_value = "software")]
    hwaccel: HardwareArg,
    /// Retain a safely paired prefix of incomplete decodes (never cache it).
    #[arg(long)]
    recover_partial: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum HardwareArg {
    Software,
    Auto,
    D3d11va,
    Qsv,
    Cuda,
    /// Experimental CUDA timestamp selection and planar host transfer.
    CudaPlanar,
    /// Restart a file in software only if CUDA runs out of decoder surfaces.
    CudaFallback,
    /// Experimental CUDA scaling and small-frame transfer.
    CudaThumbnail,
    /// Experimental selection before GPU resizing and download.
    CudaThumbnailSelected,
    Vaapi,
}

impl From<HardwareArg> for HardwareAcceleration {
    fn from(value: HardwareArg) -> Self {
        match value {
            HardwareArg::Software => Self::Software,
            HardwareArg::Auto => Self::Auto,
            HardwareArg::D3d11va => Self::D3d11va,
            HardwareArg::Qsv => Self::Qsv,
            HardwareArg::Cuda => Self::Cuda,
            HardwareArg::CudaPlanar => Self::CudaPlanar,
            HardwareArg::CudaFallback => Self::CudaFallback,
            HardwareArg::CudaThumbnail => Self::CudaThumbnail,
            HardwareArg::CudaThumbnailSelected => Self::CudaThumbnailSelected,
            HardwareArg::Vaapi => Self::Vaapi,
        }
    }
}

// Resolve once at parse time. A host allocation change must not let
// progress, cache keys and actual decoder launches disagree mid-scan.
fn parse_decode_budget(value: &str) -> Result<u16, String> {
    if value == "auto" {
        return Ok(std::thread::available_parallelism().map_or(1, |n| n.get().min(256) as u16));
    }
    value
        .parse::<u16>()
        .ok()
        .filter(|n| (1..=256).contains(n))
        .ok_or_else(|| "expected auto or a budget from 1 through 256".to_string())
}

fn parse_lane_weights(value: &str) -> Result<[u16; 3], String> {
    let invalid = || "expected three comma-separated lane weights in 1..=1000".to_string();
    let weights: Vec<_> = value
        .split(',')
        .map(|part| {
            part.parse::<u16>()
                .ok()
                .filter(|n| (1..=1000).contains(n))
                .ok_or_else(invalid)
        })
        .collect::<Result<_, _>>()?;
    weights.try_into().map_err(|_| invalid())
}

impl ExecutionArgs {
    fn validate_checkpoint(&self, cached: bool, fast: bool, crop: bool) -> bool {
        if self.decode_cpu_budget.is_some() && !matches!(self.hwaccel, HardwareArg::Software) {
            eprintln!("uncopy: --decode-cpu-budget requires software decoding");
            return false;
        }
        if let Err(error) = self.plan().lanes(self.jobs(), cached, !fast, crop) {
            eprintln!("uncopy: {error}");
            return false;
        }
        true
    }

    fn start_log(&self) -> bool {
        if let Some(path) = &self.log_file
            && let Err(error) = logging::start(path)
        {
            eprintln!(
                "uncopy: could not create log {}: {error}",
                progress::display_path(path)
            );
            return false;
        }
        true
    }

    fn decoder(&self) -> DecodeOptions {
        let options = DecodeOptions {
            scale_first: self.scale_first,
            hardware: self.hwaccel.into(),
            recover_partial: self.recover_partial,
            decoder_threads: self.decoder_threads,
            stream_grids: self.stream_grids,
            decode_jobs: self.decode_jobs,
            checkpoint_seconds: self.checkpoint_seconds,
            checkpoint_batch_windows: self.checkpoint_batch_windows,
            checkpoint_auto_min_seconds: self.checkpoint_auto_min_seconds,
            checkpoint_continuous: self.checkpoint_continuous,
        };
        match self.decode_cpu_budget {
            Some(budget) => options.with_software_budget(budget),
            None => options,
        }
    }

    fn plan(&self) -> DecodePlan {
        DecodePlan {
            primary: self.decoder(),
            software_jobs: self.software_decode_jobs,
            software_threads: self.software_decode_threads,
            qsv_jobs: self.qsv_decode_jobs,
            lane_weights: self.decode_lane_weights,
        }
    }

    fn jobs(&self) -> usize {
        self.jobs
            .map(usize::from)
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(4)))
    }

    fn run<T>(&self, scan: impl FnOnce(ScanExecution<'_>) -> T) -> T {
        if self.no_progress {
            return scan(ScanExecution {
                jobs: self.jobs(),
                progress: None,
            });
        }
        let jobs = self.jobs();
        let decode_jobs = self.decoder().effective_decode_jobs(jobs)
            + usize::from(self.software_decode_jobs)
            + usize::from(self.qsv_decode_jobs);
        progress::run(jobs, decode_jobs, self.progress_json, scan)
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum SamplingArg {
    Adaptive,
    Standard,
    Dense,
    /// Experimental sub-second full/excerpt detection at 8 Hz.
    Micro,
}

impl From<SamplingArg> for ExcerptSampling {
    fn from(value: SamplingArg) -> Self {
        match value {
            SamplingArg::Adaptive => Self::Adaptive,
            SamplingArg::Standard => Self::Standard,
            SamplingArg::Dense => Self::Dense,
            SamplingArg::Micro => Self::Micro,
        }
    }
}

fn main() -> ExitCode {
    let status = match Cli::parse().command {
        Command::AnalyzePair(args) => pair_preview::run(args),
        Command::QualityMap(args) => quality_map::run(args),
        Command::Quality { path, start, end } => {
            match uncopy_core::inspect_quality(&path, start, end) {
                Ok(q) => {
                    println!(
                        "Displayed: {}×{} · {} native samples",
                        q.width, q.height, q.sampled_frames
                    );
                    println!(
                        "Edge sharpness: {:.2} · excess 8 px boundary contrast: {:.2}",
                        q.sharpness, q.block_edges
                    );
                    if let Some((w, h)) = q.detail_grid() {
                        println!(
                            "Possible integer upscale from {w}×{h} (resampling signature only)"
                        );
                    } else {
                        println!("No consistent integer upscale signature");
                    }
                    println!(
                        "Identical adjacent thumbnails: {}/{} (includes static footage)",
                        q.repeated, q.transitions
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("uncopy: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::FindExcerpts {
            desktop_worker,
            paths,
            sampling,
            saturation_replay,
            photometric_search,
            reverse_search,
            rotation_search,
            local_search,
            local_shard_files,
            crop_search,
            overlay_search,
            rate_search,
            cache_dir,
            fast_cache,
            execution,
            output,
        } => {
            if desktop_worker && !progress::wait_for_worker_start() {
                return ExitCode::FAILURE;
            }
            find_excerpts(
                paths,
                ExcerptOptions {
                    sampling: sampling.into(),
                    crop_search,
                    overlay_search,
                    rate_search,
                },
                cache_dir,
                fast_cache,
                execution,
                output,
                (
                    uncopy_core::VisualExperiments {
                        photometric: photometric_search,
                        reverse: reverse_search,
                        rotation: rotation_search,
                        local: local_search,
                        local_shard_files,
                    },
                    saturation_replay,
                ),
            )
        }
        Command::CompareTimelines {
            paths,
            sampling,
            crop_search,
            overlay_search,
            rate_search,
            cache_dir,
            fast_cache,
            execution,
            library_summary,
        } => compare_timelines(
            paths,
            ExcerptOptions {
                sampling: sampling.into(),
                crop_search,
                overlay_search,
                rate_search,
            },
            library_summary,
            cache_dir,
            fast_cache,
            execution,
        ),
        Command::SimilarVideos { paths } => {
            let report = uncopy_core::scan_videos(paths);
            for pair in &report.matches {
                println!(
                    "{:?} and {:?}: {} matching video samples",
                    pair.left,
                    pair.right,
                    pair.matched_positions.len()
                );
                for (left, right) in &pair.matched_positions {
                    println!("  {left:.2}s <-> {right:.2}s");
                }
            }
            if report.matches.is_empty() {
                println!("No likely visual matches found.");
            }
            for issue in &report.issues {
                eprintln!("uncopy: {:?}: {}", issue.path, issue.error);
            }
            if report.issues.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Command::Scan { paths, all_files } => scan_paths(paths, all_files),
        Command::FindAudio {
            paths,
            json_report,
            cache_dir,
            fast_cache,
            workers,
            verify_workers,
            signal_aware,
            consolidate,
            min_duration,
            recover_frequent_keys,
            secondary_anchors,
            no_progress,
        } => {
            if let Err(error) = reporting::preflight_outputs([json_report.as_deref()]) {
                eprintln!("uncopy: {error}");
                return ExitCode::FAILURE;
            }
            let validation = if fast_cache {
                CacheValidation::Fast
            } else {
                CacheValidation::Strict
            };
            if !min_duration.is_finite() || min_duration < 0.0 {
                eprintln!("uncopy: minimum duration must be finite and nonnegative");
                return ExitCode::FAILURE;
            }
            let mut last_stage = None;
            let mut last_update = std::time::Instant::now();
            let report = uncopy_core::scan_audio_intervals_with_secondary_anchors(
                paths,
                uncopy_core::AudioSearchOptions {
                    cache_dir: cache_dir.as_deref(),
                    workers: usize::from(workers),
                    validation,
                    verification_workers: usize::from(verify_workers),
                    signal_aware,
                    consolidate,
                    min_duration_seconds: min_duration,
                    recover_frequent_keys,
                },
                secondary_anchors,
                |event| {
                    if no_progress {
                        return;
                    }
                    let stage_changed = last_stage != Some(event.stage);
                    let finished = event.total > 0 && event.completed == event.total;
                    if stage_changed || finished || last_update.elapsed().as_secs() >= 2 {
                        last_stage = Some(event.stage);
                        last_update = std::time::Instant::now();
                        let eta = if event.completed > 0 && event.completed < event.total {
                            let seconds = event.elapsed.as_secs_f64()
                                * (event.total - event.completed) as f64
                                / event.completed as f64;
                            format!(" | file-based ETA ~{seconds:.1}s")
                        } else {
                            String::new()
                        };
                        eprintln!(
                            "uncopy: audio {:?} {}/{} files | {:.1}s elapsed{}",
                            event.stage,
                            event.completed,
                            event.total,
                            event.elapsed.as_secs_f64(),
                            eta
                        );
                    }
                },
            );
            if let Some(s) = &report.secondary_anchors {
                println!(
                    "Secondary acoustic anchors: {} postings visited, {} extra offsets verified, budget exhausted: {}",
                    s.posting_visits, s.verified_hypotheses, s.budget_exhausted
                );
            }
            println!(
                "Audio matching: signal-aware {}, recover frequent keys {}, consolidate {}, minimum duration {:.3}s; {} recovered lookups, {} short and {} redundant reports filtered",
                report.signal_aware,
                report.recover_frequent_keys,
                report.consolidate,
                report.min_duration_seconds,
                report.recovered_lookups,
                report.filtered_short_matches,
                report.redundant_matches
            );
            for m in &report.matches {
                println!("{:?} and {:?}: shared audio candidate", m.left, m.right);
                println!(
                    "  Decoded audio: {:.3}s <-> {:.3}s, {:.3}s duration; {}/{} matching windows; {} offset votes",
                    m.left_start_seconds,
                    m.right_start_seconds,
                    m.duration_seconds,
                    m.matching_frames,
                    m.compared_frames,
                    m.landmark_votes
                );
            }
            for issue in &report.issues {
                eprintln!("uncopy: {:?}: {}", issue.path, issue.error);
            }
            println!(
                "{} audio interval candidates; {} decoded files; {} fingerprint windows; {} indexed landmarks",
                report.matches.len(),
                report.decoded_files,
                report.fingerprint_frames,
                report.indexed_landmarks
            );
            println!(
                "Suppressed: {} frequent-key lookups, {} excess offset votes, {} offset hypotheses",
                report.suppressed_lookups, report.suppressed_offsets, report.suppressed_hypotheses
            );
            println!(
                "Audio stages (ms, {} workers): discovery {}, decode {}, index {}, search {} (verification {})",
                report.decode_workers,
                report.discovery_ms,
                report.decode_ms,
                report.index_ms,
                report.search_ms,
                report.verification_ms
            );
            println!(
                "Vector payload capacity: {} fingerprint bytes, {} index bytes, {} lookup bytes; peak query offsets {}; verified hypotheses {}",
                report.fingerprint_capacity_bytes,
                report.index_capacity_bytes,
                report.lookup_capacity_bytes,
                report.peak_query_offsets,
                report.verified_hypotheses
            );
            println!(
                "Audio cache: {} hits, {} misses, {} writes, {} warnings, {} decode attempts; {} source hashes ({} bytes)",
                report.cache.hits,
                report.cache.misses,
                report.cache.writes,
                report.cache.warnings,
                report.cache.decode_attempts,
                report.cache.source_hashes,
                report.cache.source_bytes_hashed
            );
            println!(
                "Audio cache validation: {:?}; {} inventory hits, {} inventory writes",
                report.cache.validation, report.cache.inventory_hits, report.cache.inventory_writes
            );
            println!(
                "Audio cache setup {}ms; summed worker {}us, inventory {}us, fingerprints {}us, hashing {}us; verification workers {}",
                report.cache_setup_ms,
                report.cache.worker_us,
                report.cache.inventory_read_us,
                report.cache.fingerprint_read_us,
                report.cache.source_hash_us,
                report.verification_workers
            );
            if fast_cache {
                println!(
                    "Fast cache trusts file metadata; use strict validation to verify source bytes."
                );
            }
            println!(
                "Audio evidence only; times relative to decoded audio, not video PTS. No deletion recommendation."
            );
            if let Some(path) = json_report
                && let Err(error) = reporting::export_audio(&path, &report)
            {
                eprintln!("uncopy: audio report export failed: {error}");
                return ExitCode::FAILURE;
            }
            if report.issues.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Command::FindPhaseExcerpts(args) => phase_library::run(args),
        Command::ProbePhase {
            query,
            target,
            target_start,
        } => {
            use uncopy_core::spatial_features::phase_probe::probe;
            match probe(&query, &target, target_start) {
                Ok(result) => {
                    let hits: Vec<_> = result.hits.iter().map(phase_library::hit).collect();
                    println!(
                        "{}",
                        serde_json::json!({"format": "uncopy.phase-probe", "schema_version": 1,
                        "status": result.status, "query_frames": result.query_frames,
                        "target_samples": result.target_samples, "target_start_seconds": target_start,
                        "checked_hypotheses": result.checked_hypotheses, "sampled_hits": hits,
                        "scope": "identity grayscale samples only; no continuous coverage, audio or deletion verdict"})
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("uncopy: phase probe failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::ProbePcmEdge { left, right, at } => {
            use uncopy_core::pcm_edge::{PcmEdgeOutcome, probe_aligned_pcm_edge};
            match probe_aligned_pcm_edge(&left, &right, at) {
                Ok(probe) => {
                    let result = match probe.outcome {
                        PcmEdgeOutcome::Difference {
                            first_different_sample,
                        } => serde_json::json!({
                            "status": "sample_difference_observed",
                            "first_different_sample": first_different_sample,
                        }),
                        PcmEdgeOutcome::NoDifference {
                            end_sample_exclusive,
                        } => serde_json::json!({
                            "status": "no_difference_in_window",
                            "end_sample_exclusive": end_sample_exclusive,
                        }),
                        PcmEdgeOutcome::Inconclusive(reason) => serde_json::json!({
                            "status": "inconclusive",
                            "reason": reason,
                        }),
                    };
                    println!(
                        "{}",
                        serde_json::json!({
                            "format": "uncopy.pcm-edge",
                            "schema_version": 1,
                            "timeline": "zero_based_decoded_sample_ordinal",
                            "left_stream_index": probe.left_stream,
                            "right_stream_index": probe.right_stream,
                            "sample_rate": probe.sample_rate,
                            "start_sample": probe.start_sample,
                            "result": result,
                        })
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("uncopy: PCM edge probe failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::ProbeAudio {
            left,
            right,
            offset,
        } => match uncopy_core::probe_audio_alignment(&left, &right, offset) {
            Ok(probes) => {
                use std::fmt::Write as _;
                let mut json = String::from("[");
                for (i, p) in probes.iter().enumerate() {
                    if i != 0 {
                        json.push(',');
                    }
                    let rank = p
                        .pair_rank
                        .map_or_else(|| "null".to_owned(), |v| v.to_string());
                    write!(
                        json,
                        "{{\"offset_frames\":{},\"offset_seconds\":{},\"overlapping_frames\":{},\"left_informative\":{},\"right_informative\":{},\"jointly_informative\":{},\"agreeing_frames\":{},\"landmark_votes\":{},\"pair_rank\":{},\"runs\":[",
                        p.offset_frames,
                        p.offset_seconds,
                        p.overlapping_frames,
                        p.left_informative,
                        p.right_informative,
                        p.jointly_informative,
                        p.agreeing_frames,
                        p.landmark_votes,
                        rank
                    )
                    .expect("writing to a String cannot fail");
                    for (j, m) in p.verified_runs.iter().enumerate() {
                        if j != 0 {
                            json.push(',');
                        }
                        write!(
                            json,
                            "{{\"left_start_seconds\":{},\"right_start_seconds\":{},\"duration_seconds\":{},\"matching_frames\":{},\"compared_frames\":{}}}",
                            m.left_start_seconds,
                            m.right_start_seconds,
                            m.duration_seconds,
                            m.matching_frames,
                            m.compared_frames
                        )
                        .expect("writing to a String cannot fail");
                    }
                    json.push_str("]}");
                }
                json.push(']');
                println!("{json}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("uncopy: acoustic probe failed: {error}");
                ExitCode::FAILURE
            }
        },
        Command::CompareAudio { left, right } => match uncopy_core::compare_audio(&left, &right) {
            Ok(true) => {
                println!("Normalized audio matches.");
                ExitCode::SUCCESS
            }
            Ok(false) => {
                println!("Normalized audio differs.");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("uncopy: {error}");
                ExitCode::FAILURE
            }
        },
    };
    if let Err(error) = logging::finish() {
        let _ = writeln!(io::stderr().lock(), "uncopy: output write failed: {error}");
        return ExitCode::FAILURE;
    }
    status
}

fn scan_paths(paths: Vec<PathBuf>, all_files: bool) -> ExitCode {
    let report = scan(
        paths,
        if all_files {
            FileSelection::All
        } else {
            FileSelection::Media
        },
    );
    for issue in &report.issues {
        eprintln!("uncopy: {:?}: {}", issue.path, issue.error);
    }

    match write_matches(&report, io::stdout().lock()) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
        Err(error) => {
            eprintln!("uncopy: could not write results: {error}");
            return ExitCode::FAILURE;
        }
    }

    if report.issues.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn write_matches(report: &ScanReport, mut output: impl Write) -> io::Result<()> {
    for group in &report.groups {
        writeln!(
            output,
            "{} matching paths ({} bytes each)",
            group.paths.len(),
            group.size_bytes
        )?;
        if let Some(count) = group.distinct_files
            && count < group.paths.len()
        {
            writeln!(output, "  Hard links present ({count} distinct files)")?;
        }
        for path in &group.paths {
            writeln!(output, "  {path:?}")?;
        }
    }
    if report.groups.is_empty() && report.issues.is_empty() {
        writeln!(output, "No exact matches found.")?;
    }
    Ok(())
}

fn find_excerpts(
    paths: Vec<PathBuf>,
    options: ExcerptOptions,
    cache_dir: Option<PathBuf>,
    fast_cache: bool,
    execution: ExecutionArgs,
    output: OutputArgs,
    (experiments, saturation_replay): (uncopy_core::VisualExperiments, bool),
) -> ExitCode {
    if !execution.validate_checkpoint(cache_dir.is_some(), fast_cache, options.crop_search) {
        return ExitCode::FAILURE;
    }
    if let Err(error) = reporting::preflight_outputs([
        output.json_report.as_deref(),
        output.detail_report.as_deref(),
        execution.log_file.as_deref(),
    ]) {
        eprintln!("uncopy: {error}");
        return ExitCode::FAILURE;
    }
    if !execution.start_log() {
        return ExitCode::FAILURE;
    }
    let validation = if fast_cache {
        CacheValidation::Fast
    } else {
        CacheValidation::Strict
    };
    let plan = execution.plan();
    let (report, replay) = execution.run(|execution| {
        if saturation_replay {
            let (report, replay) = uncopy_core::scan_excerpts_with_saturation_replay(
                paths,
                options,
                cache_dir.as_deref(),
                validation,
                execution,
                plan,
                experiments,
            );
            (report, Some(replay))
        } else {
            (
                uncopy_core::scan_excerpts_with_plan(
                    paths,
                    options,
                    cache_dir.as_deref(),
                    validation,
                    execution,
                    plan,
                    experiments,
                ),
                None,
            )
        }
    });
    println!("Target visual sampling: {} Hz", report.sampling_hz);
    if output.summary {
        reporting::summary(&report);
    } else {
        print_intervals(&report);
    }
    if report.matches.is_empty() {
        println!("No ordinary visual intervals found.");
    }
    if let Some(photo) = &report.photometric {
        println!(
            "{} independent photometric candidates; {}/{} samples at {} Hz; reduced cadence: {}; budget skipped: {}; {} suppressed lookups",
            photo.matches.len(),
            photo.samples,
            photo.source_samples,
            photo.sampling_hz,
            photo.reduced_cadence,
            photo.skipped_budget,
            photo.suppressed_lookups
        );
        for p in &photo.matches {
            let m = &p.alignment;
            println!(
                "  {:?} and {:?}: {:.3}-{:.3}s / {:.3}-{:.3}s; {:?}; normalized error {:.2}, original RGB error {:.2}",
                m.left,
                m.right,
                m.left_interval.start_seconds,
                m.left_interval.end_seconds,
                m.right_interval.start_seconds,
                m.right_interval.end_seconds,
                m.transform,
                m.mean_rgb_error,
                p.original_mean_rgb_error
            );
        }
        println!(
            "Photometric evidence is separate from ordinary matches, coverage and detail export."
        );
    }
    if let Some(reverse) = &report.reverse {
        println!(
            "{} independent reverse-playback candidates; {} skipped queries; {} suppressed lookups; {} suppressed votes; {} suppressed hypotheses",
            reverse.matches.len(),
            reverse.skipped_queries,
            reverse.suppressed_lookups,
            reverse.suppressed_votes,
            reverse.suppressed_hypotheses
        );
        for m in &reverse.matches {
            println!(
                "  {:?} and {:?}: {:.3}-{:.3}s / {:.3}-{:.3}s; {:?}; right = -left {:+.3}s; RGB error {:.2}",
                m.left,
                m.right,
                m.left_interval.start_seconds,
                m.left_interval.end_seconds,
                m.right_interval.start_seconds,
                m.right_interval.end_seconds,
                m.transform,
                m.temporal.offset_seconds,
                m.mean_rgb_error
            );
        }
        println!("Reverse evidence is separate from ordinary matches, coverage and detail export.");
    }
    if let Some(r) = &report.rotation {
        println!(
            "{} independent rotation candidates, budget skipped {}, suppressed lookups {}, votes {}, fits {}",
            r.matches.len(),
            r.skipped_budget,
            r.suppressed_lookups,
            r.suppressed_votes,
            r.suppressed_fits
        );
        for hit in &r.matches {
            let m = &hit.alignment;
            println!(
                "  {:?} {:.3}-{:.3}s to {:?} {:.3}-{:.3}s, {} degrees clockwise, estimated aspect {:.3}, warped RGB error {:.2}",
                m.left,
                m.left_interval.start_seconds,
                m.left_interval.end_seconds,
                m.right,
                m.right_interval.start_seconds,
                m.right_interval.end_seconds,
                hit.clockwise_degrees,
                hit.estimated_aspect,
                m.mean_rgb_error
            );
            println!(
                "  {}. Ambiguous: {}",
                reporting::review_text(m),
                m.ambiguous
            );
        }
    }
    if let Some(r) = &report.local {
        println!(
            "{} independent local-region candidates, budget skipped {}, suppressed lookups {}, votes {}, fits {}",
            r.matches.len(),
            r.skipped_budget,
            r.suppressed_lookups,
            r.suppressed_votes,
            r.suppressed_fits
        );
        for m in &r.matches {
            println!(
                "  {:?} {:.3}-{:.3}s {:?} to {:?} {:.3}-{:.3}s {:?}, regional RGB error {:.2}",
                m.left,
                m.left_interval.start_seconds,
                m.left_interval.end_seconds,
                m.left_region,
                m.right,
                m.right_interval.start_seconds,
                m.right_interval.end_seconds,
                m.right_region,
                m.mean_rgb_error
            );
            println!(
                "  {}. Ambiguous: {}",
                reporting::review_text(m),
                m.ambiguous
            );
        }
    }
    let status = report_excerpt_diagnostics(&report, replay.as_ref());
    let report_digest = if let Some(path) = output.json_report {
        match reporting::export(&path, &report, replay.as_ref()) {
            Ok(digest) => {
                println!("JSON evidence written to {}", progress::display_path(&path));
                Some(digest)
            }
            Err(error) => {
                eprintln!(
                    "uncopy: could not export {}: {error}",
                    progress::display_path(&path)
                );
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    if let Some(path) = output.detail_report {
        let Some(digest) = report_digest.as_deref() else {
            eprintln!("uncopy: detail verification requires an evidence report");
            return ExitCode::FAILURE;
        };
        match reporting::detail_export(&path, &report, execution.jobs().min(8), digest) {
            Ok(true) => println!(
                "Detail evidence written to {}",
                progress::display_path(&path)
            ),
            Ok(false) => {
                eprintln!("uncopy: detail verification incomplete; partial measurements exported.");
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!("uncopy: detail export failed: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    status
}

fn print_intervals(report: &uncopy_core::ExcerptReport) {
    for pair in &report.matches {
        println!(
            "{} and {}: {:?}",
            progress::display_path(&pair.left),
            progress::display_path(&pair.right),
            pair.relationship
        );
        println!("  Transform left to right: {:?}", pair.transform);
        if report.partial_videos.contains_key(&pair.left)
            || report.partial_videos.contains_key(&pair.right)
        {
            println!("  Incomplete source decode: evidence applies only to recovered samples.");
        }
        println!(
            "  Time map: right = {:.4} * left {:+.3}s",
            pair.temporal.rate, pair.temporal.offset_seconds
        );
        if pair.temporal.rate != 1.0 {
            println!(
                "  Left playback speed relative to right: {:.3}x (estimated)",
                pair.temporal.rate
            );
            println!(
                "  Maximum aligned timestamp residual: {:.3}s",
                pair.max_time_residual_seconds()
            );
        }
        if pair.spatial_match != SpatialMatch::FullFrame {
            let mode = match pair.spatial_match {
                SpatialMatch::FullFrame => unreachable!(),
                SpatialMatch::BlackBorder => "Black-border normalization",
                SpatialMatch::Crop => "Crop hypothesis",
            };
            println!("  {mode} (displayed coordinates before transform):");
            for (label, region) in [("Left", pair.left_region), ("Right", pair.right_region)] {
                println!(
                    "    {label}: x={} y={} w={} h={} on 64x64 grid ({:.1}% area)",
                    region.x,
                    region.y,
                    region.width,
                    region.height,
                    region.area_fraction() * 100.0
                );
            }
            println!("  Excluded regions were not compared; verify before discarding.");
        }
        println!(
            "  Left: {:.2}-{:.2}s ({:.1}% coverage)",
            pair.left_interval.start_seconds,
            pair.left_interval.end_seconds,
            pair.left_interval.coverage * 100.0
        );
        println!(
            "  Right: {:.2}-{:.2}s ({:.1}% coverage)",
            pair.right_interval.start_seconds,
            pair.right_interval.end_seconds,
            pair.right_interval.coverage * 100.0
        );
        println!("  Mean RGB error: {:.2}/255", pair.mean_rgb_error);
        println!("  {}", reporting::motion_text(pair));
        println!("  {}", reporting::review_text(pair));
        if let Some(evidence) = pair.overlay {
            println!(
                "  Localized visual differences: {:.1}% of matched rectangle retained; retained RGB error {:.2}/255",
                evidence.retained_fraction() * 100.0,
                evidence.retained_mean_rgb_error
            );
            println!("  Differing tiles (right region after alignment; X = difference):");
            for y in 0..4 {
                let row: String = (0..4)
                    .map(|x| {
                        if evidence.differing_tiles & (1 << (y * 4 + x)) != 0 {
                            'X'
                        } else {
                            '.'
                        }
                    })
                    .collect();
                println!("    {row}");
            }
            println!("  Localized differences are not proof of an overlay or safe deletion.");
        }
        if pair.ambiguous {
            println!("  Ambiguous: overlapping alternative alignment(s)");
        }
        let count = pair.aligned_positions.len();
        println!(
            "  {count} aligned samples ({} Hz evidence; approximate boundaries):",
            pair.sampling_hz
        );
        // Preserve the first and last evidence point even for long intervals.
        for i in 0..count.min(8) {
            let index = i * (count - 1) / (count.min(8) - 1).max(1);
            let (left, right) = pair.aligned_positions[index];
            println!("    {left:.2}s <-> {right:.2}s");
        }
    }
}

fn report_excerpt_diagnostics(
    report: &uncopy_core::ExcerptReport,
    replay: Option<&uncopy_core::SaturationReplayReport>,
) -> ExitCode {
    print_metrics(
        &report.metrics,
        report.video_durations.len() - report.partial_videos.len(),
        report.matches.len(),
    );
    reporting::show_fallbacks(report);
    if !report.timeline_recovered.is_empty() {
        println!(
            "Timeline-preserving decodes: {} (including cache hits)",
            report.timeline_recovered.len()
        );
        for path in &report.timeline_recovered {
            println!("  {}", progress::display_path(path));
        }
    }
    if !report.partial_videos.is_empty() {
        println!(
            "Partial decodes: {} (additional incomplete inputs; not cached; scan is incomplete)",
            report.partial_videos.len()
        );
    }
    if let Some(cache) = &report.cache {
        println!(
            "Fingerprint cache: {} hits, {} misses, {} decode attempts, {} writes, {} bypassed",
            cache.hits, cache.misses, cache.decode_attempts, cache.writes, cache.bypassed
        );
        println!(
            "  {:?} validation: {} inventory hits, {} source hashes, {} bytes hashed, {} duration probes, {} inventory writes",
            cache.validation,
            cache.inventory_hits,
            cache.source_hashes,
            cache.source_bytes_hashed,
            cache.duration_probes,
            cache.inventory_writes
        );
        if report.metrics.decoder.checkpoint_seconds.is_some() {
            if report.metrics.decoder.checkpoint_auto_min_seconds.is_some() {
                println!(
                    "  Sequential checkpoint admissions: {} files",
                    cache.checkpoint_sequential.len()
                );
            }
            println!(
                "  Checkpoint verification batches: {}",
                cache.segment_verification_batches
            );
            println!(
                "  Raw checkpoints: {} reused windows, {} decoded windows, {} writes, {} logical bytes committed ({} uncompressed), {} bytes reread for borders",
                cache.segment_hits,
                cache.segment_decodes,
                cache.segment_writes,
                cache.segment_bytes,
                cache.segment_unpacked_bytes,
                cache.segment_replay_bytes
            );
        }
        if cache.validation == CacheValidation::Fast {
            println!(
                "  Fast cache trusts file metadata; use strict validation to verify source bytes."
            );
        }
        if let Some(reason) = &cache.bypass_reason {
            println!("  Cache bypass: {reason}");
        }
        for issue in &cache.warnings {
            eprintln!("uncopy: cache warning: {:?}: {}", issue.path, issue.error);
        }
    }
    if let Some(replay) = replay {
        println!(
            "Saturation replay: {} extra matches from {} attempted pairs ({} longer-query pairs, {} already matched, {} redundant alignments ignored; {} partial-band-loss short clips, {} partial-band-loss longer clips)",
            replay.added_matches,
            replay.attempted_pairs,
            replay.attempted_long_pairs,
            replay.replayed_existing_pairs,
            replay.redundant_matches,
            replay.partial_band_short_clips,
            replay.partial_band_long_clips
        );
        if replay.histogram_probes != 0 {
            println!(
                "  Histogram-bounded replay: {} previously budget-skipped longer pairs attempted from {} charged probes",
                replay.attempted_histogram_pairs, replay.histogram_probes
            );
        }
        if replay.attempted_exact_anchor_pairs != 0 {
            println!(
                "  Exact-anchor replay: {} remaining pairs attempted with exact frame anchors ({} short queries; not a complete near-match search)",
                replay.attempted_exact_anchor_pairs, replay.attempted_short_exact_anchor_pairs
            );
        }
        if replay.attempted_texture_anchor_pairs != 0 {
            println!(
                "  Texture-anchor replay: {} previously exact-searched pairs reconsidered ({} truncated; not exhaustive)",
                replay.attempted_texture_anchor_pairs, replay.truncated_texture_anchor_pairs
            );
        }
        if replay.rejected_fine_motion_runs != 0 {
            println!(
                "  Replay withheld {} candidate runs with inconsistent signed fine motion (inconclusive)",
                replay.rejected_fine_motion_runs
            );
        }
        if replay.unresolved {
            eprintln!(
                "uncopy: saturation replay is not exhaustive ({} target-limited, {} baseline-record-limited, {} budget/query-limited, {} truncated pairs; {} size-limited longer queries); remaining matches are unknown",
                replay.skipped_target_pairs,
                replay.skipped_existing_pairs,
                replay.skipped_budget_pairs,
                replay.truncated_pairs,
                replay.skipped_long_queries
            );
        }
    }
    if report.suppressed_lookups > 0 {
        eprintln!(
            "uncopy: {} common fingerprint lookups suppressed; matches may be incomplete",
            report.suppressed_lookups
        );
    }
    if report.multiscale_motion_rescues() > 0 {
        println!(
            "  {} fixed-rate RGB candidate runs passed the half-second and one-second temporal fallback",
            report.multiscale_motion_rescues()
        );
    }
    if report.withheld_fine_motion_runs() > 0 {
        eprintln!(
            "uncopy: {} qualified RGB runs withheld for inconsistent signed temporal motion; visual evidence may be incomplete",
            report.withheld_fine_motion_runs()
        );
    }
    if report.withheld_crop_boundary_runs > 0 {
        eprintln!(
            "uncopy: {} crop runs withheld after narrow-window endpoint recheck; coverage may be incomplete",
            report.withheld_crop_boundary_runs
        );
    }
    if let Some(crop) = &report.crop_adaptive {
        println!(
            "  Sparse crop search: {} new alignments, {} geometry probes, {} verified candidates",
            crop.added_matches, crop.geometry_probes, crop.attempted_candidates
        );
        if crop.unresolved {
            eprintln!(
                "uncopy: sparse crop search is non-exhaustive; missing alignments remain unconfirmed (budget limited: {})",
                crop.budget_limited
            );
        }
    }
    if report.suppressed_rate_groups > 0 {
        eprintln!(
            "uncopy: {} candidate search units exceeded limits; matches may be incomplete",
            report.suppressed_rate_groups
        );
    }
    println!("Visual evidence only; audio and subtitle tracks have not been compared.");
    for issue in &report.issues {
        eprintln!("uncopy: {:?}: {}", issue.path, issue.error);
    }
    if report.issues.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn compare_timelines(
    paths: Vec<PathBuf>,
    options: ExcerptOptions,
    library_summary: bool,
    cache_dir: Option<PathBuf>,
    fast_cache: bool,
    execution: ExecutionArgs,
) -> ExitCode {
    if !execution.validate_checkpoint(cache_dir.is_some(), fast_cache, options.crop_search) {
        return ExitCode::FAILURE;
    }
    if !execution.start_log() {
        return ExitCode::FAILURE;
    }
    let validation = if fast_cache {
        CacheValidation::Fast
    } else {
        CacheValidation::Strict
    };
    let mut options = options;
    if options.sampling == ExcerptSampling::Adaptive {
        options.sampling = ExcerptSampling::Dense;
    }
    let plan = execution.plan();
    let evidence = execution.run(|execution| {
        uncopy_core::scan_excerpts_with_plan(
            paths,
            options,
            cache_dir.as_deref(),
            validation,
            execution,
            plan,
            uncopy_core::VisualExperiments::default(),
        )
    });
    let started = std::time::Instant::now();
    if !execution.no_progress {
        eprintln!("uncopy: reconstructing timelines");
    }
    let pairs = uncopy_core::build_timelines(&evidence);
    let elapsed = started.elapsed();
    let mut report = uncopy_core::TimelineReport { evidence, pairs };
    report
        .evidence
        .metrics
        .stages
        .push(uncopy_core::StageTiming {
            stage: "Reconstruct timelines",
            elapsed,
        });
    report.evidence.metrics.elapsed += elapsed;
    println!("Target visual sampling: {} Hz", report.evidence.sampling_hz);
    for pair in &report.pairs {
        println!(
            "{:?} and {:?}: {:?}",
            pair.left.path, pair.right.path, pair.order
        );
        if report.evidence.partial_videos.contains_key(&pair.left.path)
            || report
                .evidence
                .partial_videos
                .contains_key(&pair.right.path)
        {
            println!("  Incomplete source decode: unmatched spans may include unread footage.");
        }
        if pair.has_ambiguity {
            println!("  Ambiguous correspondence(s) retained");
        }
        write_timeline_side("Left", &pair.left);
        write_timeline_side("Right", &pair.right);
        println!("  Verified interval candidates:");
        for &i in &pair.match_indices {
            let m = &report.evidence.matches[i];
            println!(
                "    #{}: left {:.3}-{:.3}s <-> right {:.3}-{:.3}s; {:?}; right = {:.4} * left {:+.3}s; {} samples{}",
                i + 1,
                m.left_interval.start_seconds,
                m.left_interval.end_seconds,
                m.right_interval.start_seconds,
                m.right_interval.end_seconds,
                m.transform,
                m.temporal.rate,
                m.temporal.offset_seconds,
                m.aligned_positions.len(),
                if m.ambiguous { " (ambiguous)" } else { "" },
            );
            if m.spatial_match != SpatialMatch::FullFrame {
                println!(
                    "      {:?}: left {:?}; right {:?}; excluded regions not compared",
                    m.spatial_match, m.left_region, m.right_region
                );
            }
            if let Some(overlay) = m.overlay {
                println!(
                    "      Localized differences: {:.1}% of matched rectangle retained; differing tile mask 0x{:04x}",
                    overlay.retained_fraction() * 100.0,
                    overlay.differing_tiles,
                );
            }
        }
    }
    if library_summary {
        println!("Library-wide direct evidence (not transitive):");
        for side in uncopy_core::build_library_timelines(&report.evidence) {
            println!("  {:?}", side.path);
            write_timeline_side("Across peers", &side);
        }
    }
    if report.pairs.is_empty() {
        println!(
            "No pairwise timeline maps; fewer than two decoded inputs or no shared intervals detected."
        );
    }
    println!(
        "Coverage is the union of approximate interval extents, not a count of verified frames."
    );
    println!(
        "Unmatched means no match detected, not proven unique. No edit history or deletion safety is inferred."
    );
    report_excerpt_diagnostics(&report.evidence, None)
}

fn write_timeline_side(label: &str, side: &TimelineSide) {
    println!(
        "  {label}: {:.3}s total; {:.3}s matched ({:.1}%); {:.3}s unmatched; {:.3}s ambiguous; {:.3}s unambiguous full-frame evidence",
        side.duration_seconds,
        side.matched_seconds(),
        side.matched_fraction() * 100.0,
        side.unmatched_seconds(),
        side.ambiguous_seconds(),
        side.unambiguous_full_frame_seconds(),
    );
    for span in &side.spans {
        let ids = span
            .match_indices
            .iter()
            .map(|&i| format!("#{}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "    {:.3}-{:.3}s: {:?}{}{}",
            span.start_seconds,
            span.end_seconds,
            span.status,
            if ids.is_empty() { "" } else { " " },
            ids,
        );
    }
}

fn print_metrics(metrics: &ScanMetrics, decoded: usize, matches: usize) {
    println!(
        "Scan statistics: {} workers, {} discovered, {} successfully analyzed, {} interval matches",
        metrics.jobs, metrics.discovered_files, decoded, matches
    );
    println!("  Decode worker limit: {}", metrics.decode_jobs);
    if metrics.decode_lanes.len() > 1 {
        for lane in &metrics.decode_lanes {
            println!(
                "    Requested {} lane: {} workers, {} input threads each",
                lane.options.hardware.profile(),
                lane.jobs,
                lane.options.effective_decoder_threads()
            );
        }
    }
    if let Some([cuda, software, qsv]) = metrics.decode_lane_weights {
        println!("  Relative lane weights: CUDA {cuda}, software {software}, QSV {qsv}");
    }
    println!("  Decoder profile: {:?}", metrics.decoder);
    for stage in &metrics.stages {
        println!("  {}: {:.3}s", stage.stage, stage.elapsed.as_secs_f64());
    }
    for pass in &metrics.matching {
        println!(
            "  {} Hz matching: index {:.3}s, parallel query/verify {:.3}s; {} informative query samples, {} retrieval RGB comparisons, {} verified offset candidates, {} suppressed lookups",
            pass.sampling_hz,
            pass.index_time.as_secs_f64(),
            pass.query_time.as_secs_f64(),
            pass.query_samples,
            pass.rgb_comparisons,
            pass.offset_candidates,
            pass.suppressed_lookups
        );
        println!(
            "    {} unique postings reached; {} individual lower-bound rejections",
            pass.posting_candidates, pass.lower_bound_rejections
        );
        println!(
            "    Worker elapsed sums: retrieve {:.3}s; verify {:.3}s; coalesce {:.3}s; longest clip {:.3}s",
            pass.retrieve_worker_time.as_secs_f64(),
            pass.verify_worker_time.as_secs_f64(),
            pass.coalesce_worker_time.as_secs_f64(),
            pass.max_clip_worker_time.as_secs_f64()
        );
        println!(
            "    Buffers: {:.2} MiB estimated postings; {:.2} MiB views",
            pass.index_bytes as f64 / (1024.0 * 1024.0),
            pass.view_bytes as f64 / (1024.0 * 1024.0)
        );
    }
    println!(
        "  Total scan wall time: {:.3}s",
        metrics.elapsed.as_secs_f64()
    );
    println!(
        "  Source duration: {:.1}s; cumulative positive timestamp advance: {:.1}s; {} FFmpeg decoder processes; {} sampled frames observed",
        metrics.source_video_seconds,
        metrics.decoded_video_seconds,
        metrics.decoder_processes,
        metrics.decoded_samples
    );
    println!(
        "  Decode worker time: {:.3}s process, {:.3}s fingerprint construction (overlapping workers)",
        metrics.decoder_worker_time.as_secs_f64(),
        metrics.fingerprint_worker_time.as_secs_f64()
    );
    println!(
        "  Fingerprint buffers: {} samples, {:.2} MiB (estimated; excludes index, FFmpeg and other memory)",
        metrics.fingerprint_samples,
        metrics.fingerprint_bytes as f64 / (1024.0 * 1024.0)
    );
}
