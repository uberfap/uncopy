//! Read-only duplicate detection and media comparison for local libraries.
//!
//! Use [`scan_exact`] for byte-identical files, [`scan_videos`] for similar
//! full-length videos and [`scan_excerpts`] for shared visual intervals.
//! [`build_timelines`] reconstructs edit maps from existing interval evidence.
//! The optional [`verify_detail`] and [`inspect_quality`] APIs provide
//! additional review diagnostics.
//!
//! # Example
//!
//! ```no_run
//! use uncopy_core::scan_exact;
//!
//! let report = scan_exact(["./Videos", "./Backups"]);
//! for group in report.groups {
//!     println!("{} matching paths", group.paths.len());
//! }
//! ```
//!
//! # Requirements and limitations
//!
//! Exact matching needs no external programs. Video matching requires FFmpeg
//! and ffprobe on PATH. Audio and quality analysis use FFmpeg. Results are
//! approximate evidence, not calibrated probabilities or deletion advice.
//! The pre-1.0 API and experimental formats may change.

mod audio;
mod audio_search;
mod exact;
mod media_process;

pub use audio::compare_audio;
pub use audio_search::{
    AudioCacheStats, AudioIntervalMatch, AudioOffsetProbe, AudioProgress, AudioSearchOptions,
    AudioSearchReport, AudioStage, SecondaryAnchorStats, probe_audio_alignment,
    scan_audio_intervals, scan_audio_intervals_cached, scan_audio_intervals_with_progress,
    scan_audio_intervals_with_secondary_anchors, scan_audio_intervals_with_validation,
    scan_audio_intervals_with_workers,
};

pub use exact::{DuplicateGroup, FileSelection, ScanIssue, ScanReport, scan, scan_exact};

mod video;
pub use video::{VideoReport, VisualMatch, scan_videos};

mod spatial;
pub use spatial::VisualRegion;

mod excerpts;
pub use excerpts::{
    AdaptiveCropStats, AlignmentReview, CacheValidation, DecodeLane, DecodeOptions, DecodePlan,
    ExcerptOptions, ExcerptReport, ExcerptSampling, FingerprintCacheStats, HardwareAcceleration,
    IntervalMatch, LocalReport, MatchingStats, MotionEvidence, MotionScaleEvidence,
    OverlayEvidence, PartialDecode, PhotometricMatch, PhotometricReport, ProgressObserver,
    ReverseReport, RotationMatch, RotationReport, SaturationReplayReport, ScanExecution,
    ScanMetrics, ScanProgress, SpatialMatch, StageTiming, TemporalAlignment, VisualExperiments,
    VisualInterval, VisualRelationship, VisualTransform, scan_excerpts, scan_excerpts_cached,
    scan_excerpts_cached_with_validation, scan_excerpts_with_decoder, scan_excerpts_with_execution,
    scan_excerpts_with_experiments, scan_excerpts_with_options, scan_excerpts_with_photometric,
    scan_excerpts_with_plan, scan_excerpts_with_sampling, scan_excerpts_with_saturation_replay,
};

mod timelines;
pub use timelines::{
    TimelineOrder, TimelinePair, TimelineReport, TimelineSide, TimelineSpan, TimelineStatus,
    build_library_timelines, build_timelines, scan_timelines, scan_timelines_cached,
    scan_timelines_cached_with_validation, scan_timelines_with_options,
};

mod quality;
pub use quality::{
    DetailComparison, DetailCorrection, DetailMap, DetailPatch, DetailSample, DetailSource,
    DetailVerdict, QualityReport, compare_detail, compare_detail_map, inspect_quality,
};

mod detail;
pub use detail::{
    Corroboration, DetailCacheStats, DetailEvidence, DetailFrameCache,
    DetailSample as VerificationSample, DetailTrial, Geometry, LocalMotionEvidence,
    MotionMeasurement, MotionTransition, ReviewHint, SpatialEvidence, review_hint, verify_detail,
    verify_detail_cached, verify_local_motion,
};

/// Independent frame-level spatial feature research API.
pub mod spatial_features;

/// Conservative, modality-specific coverage aggregation for unified analysis.
pub mod coverage;

/// Additive, read-only pair evidence assembled from existing matcher reports.
pub mod pair_analysis;
pub mod pcm_edge;

/// Read-only, content-bound metadata inventory; not track matching evidence.
pub mod tracks;

/// Conservative directional track-inventory comparison.
pub mod track_analysis;

/// Explicit, read-only orchestration of the independent pair analysis stages.
pub mod analysis;

/// Explicit per-stream decoded audio evidence (no downmix or resampling).
pub mod audio_tracks;
