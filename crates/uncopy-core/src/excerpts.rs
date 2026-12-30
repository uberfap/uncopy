//! Indexed visual interval discovery. All times are relative to the first
//! decoded video frame, and orientations refer to displayed (autorotated) pixels.
use crate::{
    ScanIssue, ScanReport,
    exact::discover,
    spatial::{BorderDetector, GRID_BYTES, VisualRegion, thumbnail},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

mod cache;
mod crops;
mod decoder;
mod descriptor;
mod execution;
mod grids;
mod local;
mod matching;
mod overlays;
mod photometric;
mod rates;
mod resume;
mod reverse;
mod review;
mod rotation;
mod simd;
pub use cache::{CacheValidation, FingerprintCacheStats};
pub(crate) use cache::{ContentIdentity, content_identity, content_snapshot};
pub use crops::AdaptiveCropStats;
use decoder::DecodeContext;
pub use decoder::{DecodeLane, DecodeOptions, DecodePlan, HardwareAcceleration, PartialDecode};
use descriptor::Blocks;
pub use descriptor::{MotionEvidence, MotionScaleEvidence};
pub use execution::{
    DecodeLaneWork, ProgressObserver, ScanExecution, ScanMetrics, ScanProgress, StageTiming,
};
use execution::{Stage, parallel_map};
pub use local::LocalReport;
pub use matching::{MatchingStats, SaturationReplayReport};
pub use overlays::OverlayEvidence;
pub use photometric::{PhotometricMatch, PhotometricReport};
pub use reverse::ReverseReport;
pub use review::AlignmentReview;
pub use rotation::{RotationMatch, RotationReport};
use simd::distance;

const SIDE: usize = 16;
const BYTES: usize = SIDE * SIDE * 3;
const STANDARD_HZ: u32 = 4;
const DENSE_HZ: u32 = 8;
const SHORT_CLIP_SECONDS: f64 = 4.0;
const MAX_DISTANCE: u32 = 16 * BYTES as u32;
const MAX_POSTINGS: usize = 1024;
type Frame = [u8; BYTES];
type Posting = (usize, usize);
type Vote = (usize, VisualTransform, i64);

/// Apply this transformation to the left file's displayed image to align
/// it with the right file. Reflections are not rotations.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum VisualTransform {
    Identity,
    Rotate90Clockwise,
    Rotate180,
    Rotate270Clockwise,
    ReflectHorizontal,
    ReflectVertical,
    /// Reflect across the top-left to bottom-right diagonal (transpose).
    ReflectMainDiagonal,
    /// Reflect across the top-right to bottom-left diagonal.
    ReflectAntiDiagonal,
}

impl VisualTransform {
    const ALL: [Self; 8] = [
        Self::Identity,
        Self::Rotate90Clockwise,
        Self::Rotate180,
        Self::Rotate270Clockwise,
        Self::ReflectHorizontal,
        Self::ReflectVertical,
        Self::ReflectMainDiagonal,
        Self::ReflectAntiDiagonal,
    ];

    fn inverse(self) -> Self {
        match self {
            Self::Rotate90Clockwise => Self::Rotate270Clockwise,
            Self::Rotate270Clockwise => Self::Rotate90Clockwise,
            other => other,
        }
    }

    fn apply(self, frame: &Frame) -> Frame {
        if self == Self::Identity {
            return *frame;
        }
        let mut result = [0; BYTES];
        for y in 0..SIDE {
            for x in 0..SIDE {
                let (sx, sy) = match self {
                    Self::Identity => (x, y),
                    Self::Rotate90Clockwise => (y, SIDE - 1 - x),
                    Self::Rotate180 => (SIDE - 1 - x, SIDE - 1 - y),
                    Self::Rotate270Clockwise => (SIDE - 1 - y, x),
                    Self::ReflectHorizontal => (SIDE - 1 - x, y),
                    Self::ReflectVertical => (x, SIDE - 1 - y),
                    Self::ReflectMainDiagonal => (y, x),
                    Self::ReflectAntiDiagonal => (SIDE - 1 - y, SIDE - 1 - x),
                };
                let from = (sy * SIDE + sx) * 3;
                let to = (y * SIDE + x) * 3;
                result[to..to + 3].copy_from_slice(&frame[from..from + 3]);
            }
        }
        result
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualInterval {
    pub start_seconds: f64,
    pub end_seconds: f64,
    /// Fraction of the container duration, not a confidence score.
    pub coverage: f64,
}

/// Visual evidence only. None of these relationships authorize deletion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VisualRelationship {
    FullLengthVisualCandidate,
    LeftExcerpt,
    RightExcerpt,
    SharedMaterial,
}

/// How the spatial comparison was constructed. This is separate from the
/// temporal relationship and never establishes that excluded pixels are safe to lose.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpatialMatch {
    FullFrame,
    BlackBorder,
    Crop,
}

/// Maps a decoded timestamp in the left file to a timestamp in the right:
/// right_seconds = rate * left_seconds + offset_seconds.
/// The rate is a ratio of timeline durations, not a frame-rate ratio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TemporalAlignment {
    pub rate: f64,
    pub offset_seconds: f64,
}

impl TemporalAlignment {
    pub fn right_time(self, left_seconds: f64) -> f64 {
        self.rate * left_seconds + self.offset_seconds
    }

    fn inverse(self) -> Self {
        Self {
            rate: self.rate.recip(),
            offset_seconds: -self.offset_seconds / self.rate,
        }
    }
}

#[cfg_attr(test, derive(PartialEq))]
#[derive(Debug)]
pub struct IntervalMatch {
    pub left: PathBuf,
    pub right: PathBuf,
    pub transform: VisualTransform,
    pub relationship: VisualRelationship,
    pub temporal: TemporalAlignment,
    /// Rate of the verification pass that produced this interval.
    pub sampling_hz: u32,
    /// Displayed-frame regions used before orientation and temporal matching.
    pub left_region: VisualRegion,
    pub right_region: VisualRegion,
    pub spatial_match: SpatialMatch,
    /// Mean absolute RGB-channel difference of the aligned thumbnails (0–255).
    /// A matching error measurement, not a calibrated probability.
    pub mean_rgb_error: f64,
    pub motion: MotionEvidence,
    pub review: AlignmentReview,
    /// Localized differences, if an overlay-tolerant match was retained.
    pub overlay: Option<OverlayEvidence>,
    pub left_interval: VisualInterval,
    pub right_interval: VisualInterval,
    /// Matched decoded presentation timestamps, relative to each first frame.
    pub aligned_positions: Vec<(f64, f64)>,
    /// Another retained alignment overlaps at least one of these intervals.
    pub ambiguous: bool,
}

impl IntervalMatch {
    /// Largest absolute discrepancy between the fitted time map and the
    /// actual aligned timestamps. This is sampling evidence, not confidence.
    pub fn max_time_residual_seconds(&self) -> f64 {
        self.aligned_positions
            .iter()
            .map(|&(left, right)| (self.temporal.right_time(left) - right).abs())
            .fold(0.0, f64::max)
    }
}

/// Target sample cadence. Both files need comparable temporal density, so a
/// scan uses one shared rate, not a higher rate only for its shortest files.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExcerptSampling {
    /// Select 8 Hz when any successfully probed file is shorter than 4 s.
    #[default]
    Adaptive,
    /// Target 4 Hz for all files, reducing index size and verification cost.
    Standard,
    /// Target 8 Hz for all files, including short intervals in longer files.
    Dense,
    /// Dense sampling with experimental, stricter sub-second verification.
    Micro,
}

impl ExcerptSampling {
    fn rate(self, shortest: f64) -> u32 {
        match self {
            Self::Adaptive if shortest < SHORT_CLIP_SECONDS => DENSE_HZ,
            Self::Adaptive | Self::Standard => STANDARD_HZ,
            Self::Dense | Self::Micro => DENSE_HZ,
        }
    }
}

/// Optional expensive spatial search. Disabled by default.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExcerptOptions {
    pub sampling: ExcerptSampling,
    pub crop_search: bool,
    /// Search for matching footage with bounded localized differences.
    pub overlay_search: bool,
    /// Search constant playback-rate changes, using actual decoded PTS.
    pub rate_search: bool,
}

#[derive(Debug, Default)]
pub struct ExcerptReport {
    /// Maximum target samples per second; dense scans also check at 4 Hz.
    pub sampling_hz: u32,
    pub metrics: ScanMetrics,
    pub matches: Vec<IntervalMatch>,
    /// Independent normalized-luminance evidence, not ordinary RGB matches.
    pub photometric: Option<PhotometricReport>,
    /// Independent reverse-playback evidence; not ordinary forward matches.
    pub reverse: Option<ReverseReport>,
    pub rotation: Option<RotationReport>,
    pub local: Option<LocalReport>,
    pub crop_adaptive: Option<AdaptiveCropStats>,
    /// Container durations of complete decodes and explicitly recovered
    /// prefixes, including files with no matching intervals.
    pub video_durations: BTreeMap<PathBuf, f64>,
    /// Historical content identities only for complete inputs validated by
    /// the strict fingerprint cache path. Missing means unknown, not equal.
    pub source_blake3: BTreeMap<PathBuf, String>,
    /// Incomplete inputs with a safely paired prefix. Also reported as scan issues.
    pub partial_videos: BTreeMap<PathBuf, PartialDecode>,
    /// Complete inputs decoded using the graph-reinitialization retry (including cache hits).
    pub timeline_recovered: Vec<PathBuf>,
    /// Inputs whose retained samples all came from a software restart after
    /// NVDEC surface exhaustion. These fingerprints are never cached.
    pub software_fallbacks: Vec<PathBuf>,
    /// Requested profile per dispatched source in a mixed scan, including failures.
    pub decoder_assignments: BTreeMap<PathBuf, DecodeOptions>,
    /// Sources conservatively restricted to software by the mixed-lane screen.
    pub decoder_software_only: BTreeMap<PathBuf, &'static str>,
    /// Present only when a persistent cache was requested.
    pub cache: Option<FingerprintCacheStats>,
    pub issues: Vec<ScanIssue>,
    /// Lookups omitted because their fingerprint band was too common.
    /// A nonzero value means discovery may have missed candidates.
    pub suppressed_lookups: usize,
    /// Local rate-vote groups or crop geometries truncated by a candidate budget.
    pub suppressed_rate_groups: usize,
    /// Legacy fixed-crop runs withheld after final geometry verification.
    pub withheld_crop_motion_runs: usize,
    /// Legacy fixed-crop runs retained by the multiscale signed-motion fallback.
    pub crop_multiscale_motion_rescues: usize,
    /// Fixed crop intervals whose endpoint alignment was tightened at the final offset.
    pub refined_crop_boundaries: usize,
    /// Candidate fixed-crop intervals withheld because a narrow-window edge recheck failed.
    pub withheld_crop_boundary_runs: usize,
}

impl ExcerptReport {
    /// Ordinary-qualified forward or fixed-crop RGB runs withheld for inconsistent signed
    /// fine temporal change. Such candidates are inconclusive, not proof of
    /// absence. Like ordinary posting suppression this is scan-wide.
    pub fn withheld_fine_motion_runs(&self) -> usize {
        self.metrics
            .matching
            .iter()
            .fold(self.withheld_crop_motion_runs, |sum, pass| {
                sum.saturating_add(pass.rejected_fine_motion_runs)
            })
    }

    /// Forward or fixed-crop runs accepted by the independent half/one-second signed
    /// motion fallback after adjacent changes were inconsistent.
    pub fn multiscale_motion_rescues(&self) -> usize {
        self.metrics
            .matching
            .iter()
            .fold(self.crop_multiscale_motion_rescues, |sum, pass| {
                sum.saturating_add(pass.multiscale_motion_rescues)
            })
    }
}

struct Sample {
    time: f64,
    frame: Frame,
}

struct Clip {
    path: PathBuf,
    duration: f64,
    region: VisualRegion,
    is_crop: bool,
    samples: Vec<Sample>,
}

// Borrow decoded thumbnails so a second cadence does not decode media again
// or allocate a second copy of the RGB data.
struct ClipView<'a> {
    path: &'a Path,
    duration: f64,
    region: VisualRegion,
    is_crop: bool,
    samples: Vec<&'a Sample>,
    informative: Vec<bool>,
    blocks: Vec<Blocks>,
}

impl<'a> ClipView<'a> {
    fn new(clip: &'a Clip, sampling_hz: u32, decoded_hz: u32) -> Self {
        let samples: Vec<&Sample> = if sampling_hz == decoded_hz {
            clip.samples.iter().collect()
        } else {
            let mut last_bucket = -1.0;
            clip.samples
                .iter()
                .filter(|s| {
                    let bucket = (s.time * f64::from(sampling_hz)).floor();
                    if bucket <= last_bucket {
                        return false;
                    }
                    last_bucket = bucket;
                    true
                })
                .collect()
        };
        Self {
            path: &clip.path,
            duration: clip.duration,
            region: clip.region,
            is_crop: clip.is_crop,
            informative: samples.iter().map(|s| informative(&s.frame)).collect(),
            blocks: samples.iter().map(|s| Blocks::new(&s.frame)).collect(),
            samples,
        }
    }
}

pub(crate) fn probe_duration(path: &Path) -> io::Result<f64> {
    let duration_output = crate::media_process::capture(
        Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-show_entries",
                "format=duration",
                "-of",
                "default=nw=1:nk=1",
            ])
            .arg(path),
        4096,
    )?;
    String::from_utf8_lossy(&duration_output.stdout)
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|d| d.is_finite() && *d > 0.0 && duration_output.status.success())
        .ok_or_else(|| io::Error::other("could not probe positive container duration"))
}

struct Decoded {
    software_fallback: bool,
    timeline_recovered: bool,
    partial: Option<PartialDecode>,
    clips: Vec<Clip>,
    crop_source: Option<crops::CropSource>,
}

fn decode(
    path: PathBuf,
    duration: f64,
    sampling_hz: u32,
    crop_search: bool,
    context: &DecodeContext<'_, '_>,
) -> io::Result<Decoded> {
    decode_attempt(
        path,
        duration,
        sampling_hz,
        crop_search,
        context,
        false,
        None,
    )
}

fn decode_attempt(
    path: PathBuf,
    duration: f64,
    sampling_hz: u32,
    crop_search: bool,
    context: &DecodeContext<'_, '_>,
    preserve_timeline: bool,
    fixed_origin: Option<decoder::FixedOrigin>,
) -> io::Result<Decoded> {
    // Select the first decoded frame in each PTS bucket.
    // Unlike the fps filter, select does not synthesize duplicate frames.
    // FFmpeg applies display metadata once, before the filter graph.
    // Convert to RGB before resizing to avoid orientation-dependent chroma
    // resampling in subsampled YUV formats.
    use std::sync::atomic::{AtomicU64, Ordering};
    // Crop search revisits the grids after building the full-frame index.
    let named = crop_search.then(tempfile::NamedTempFile::new).transpose()?;
    let spool = match &named {
        Some(file) => Some(file.reopen()?),
        None if context.options.stream_grids && fixed_origin.is_none() => None,
        None => Some(tempfile::tempfile()?),
    };
    let stdout = match &spool {
        Some(file) => Stdio::from(file.try_clone()?),
        None => Stdio::piped(),
    };
    let streamed_bytes = AtomicU64::new(0);
    let mut command = Command::new("ffmpeg");
    command.args([
        "-hide_banner",
        "-nostdin",
        "-nostats",
        "-v",
        "info",
        "-xerror",
        "-filter_threads",
        "1",
    ]);
    command.args([
        "-threads",
        &context.options.effective_decoder_threads().to_string(),
    ]);
    context.options.configure(&mut command);
    let mut filter = context.options.filter(sampling_hz, preserve_timeline);
    if context.options.hardware == HardwareAcceleration::Qsv
        && let Some(surface) = decoder::qsv_surface(&path)?
    {
        command.args(["-hwaccel_output_format", "qsv"]);
        filter = context
            .options
            .qsv_filter(sampling_hz, preserve_timeline, surface);
    }
    if context.options.hardware == HardwareAcceleration::CudaPlanar {
        let surface = decoder::cuda_planar_surface(&path)?;
        filter = context
            .options
            .planar_filter(sampling_hz, preserve_timeline, surface);
    }
    if let Some(origin) = fixed_origin {
        filter = format!("setpts=PTS-({}),{filter}", origin.tick);
    }
    let process_timer = context.stage.decoder_timer();
    let mut child = command
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(&path)
        .args([
            "-map",
            "0:V:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &filter,
            "-fps_mode",
            "passthrough",
            "-threads",
            "1",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()?;
    context.stage.video_attempt(&path, duration);
    let stderr = child.stderr.take().unwrap();
    let (status, stream, grids) = std::thread::scope(|scope| {
        // Independent readers and the OS pipe supply backpressure. Neither
        // reader ever waits on the other, even if FFmpeg emits a long burst.
        let raw = child
            .stdout
            .take()
            .map(|pipe| scope.spawn(|| grids::drain(pipe, &streamed_bytes, context.stage)));
        let reader = scope.spawn(|| {
            decoder::collect_timestamps_with_origin(
                BufReader::new(stderr),
                preserve_timeline && fixed_origin.is_none(),
                fixed_origin,
                |seconds, samples| {
                    context
                        .stage
                        .video_progress(&path, duration, seconds, samples)
                },
            )
        });
        // Only actual raw frame output extends the deadline. A decoder
        // emitting warnings or repeated status messages is not making progress.
        let status = crate::media_process::wait_with_idle(
            &mut child,
            crate::media_process::DECODE_IDLE,
            || match &spool {
                Some(file) => Ok(file.metadata()?.len()),
                None => Ok(streamed_bytes.load(Ordering::Relaxed)),
            },
        );
        let collected = reader
            .join()
            .map_err(|_| io::Error::other("timestamp reader stopped"))?;
        let output = raw.map(|handle| {
            handle
                .join()
                .map_err(|_| io::Error::other("grid reader stopped"))?
        });
        Ok::<_, io::Error>((status?, collected?, output.transpose()?))
    })?;
    drop(process_timer);
    let (grids, bytes) = match grids {
        Some(output) => (output, streamed_bytes.into_inner()),
        None => {
            let file = spool.expect("direct output requires a spool");
            let bytes = file.metadata()?.len();
            (grids::Grids::Replay(file), bytes)
        }
    };
    context.stage.record_spool(grids.spool_bytes()?);
    // Timeout failures are not eligible for recovery or cache writes.
    let mut times = stream.times;
    let mut diagnostics = stream.diagnostics;
    if stream.surface_exhausted && !status.success() {
        if context.options.hardware == HardwareAcceleration::CudaFallback {
            // Discard the whole hardware spool, even when it has a usable
            // prefix. The fresh software run owns its own timeline retry.
            drop(grids);
            drop(named);
            drop(times);
            let software = DecodeContext {
                options: DecodeOptions {
                    hardware: HardwareAcceleration::Software,
                    ..context.options
                },
                stage: context.stage,
            };
            let mut restarted = decode(path, duration, sampling_hz, crop_search, &software)
                .map_err(|error| {
                    io::Error::other(format!(
                        "CUDA: {}; software restart failed: {error}",
                        decoder::SURFACE_ERROR
                    ))
                })?;
            restarted.software_fallback = true;
            return Ok(restarted);
        }
        if !diagnostics.contains(decoder::SURFACE_ERROR) {
            diagnostics = format!("{}\n{diagnostics}", decoder::SURFACE_ERROR);
        }
    }
    // A restarted showinfo frame counter is evidence of a filter graph
    // restart. Retry on the FFmpeg playback timeline rather than guessing
    // an offset from the old prefix. Drop the first spool before retry.
    if !preserve_timeline && stream.reinitializations > 0 {
        drop(grids);
        drop(named);
        let origin = if context.options.hardware == HardwareAcceleration::CudaPlanar {
            Some(decoder::probe_fixed_origin(
                &path,
                duration,
                sampling_hz,
                context,
            )?)
        } else {
            None
        };
        return decode_attempt(
            path,
            duration,
            sampling_hz,
            crop_search,
            context,
            true,
            origin,
        );
    }
    let failure = (!status.success()).then(|| format!("FFmpeg {status}: {diagnostics}"));
    // The fixed-origin retry is deliberately complete-only. Validate raw
    // pairing and monotonicity before removing any reset-introduced grids.
    let partial = decoder::validate_samples(
        &mut times,
        bytes,
        failure,
        context.options.recover_partial && fixed_origin.is_none(),
    )?;
    let grids = if let Some(origin) = fixed_origin {
        if stream.fixed_slots.len() != times.len() {
            return Err(io::Error::other("fixed-origin timestamp count mismatch"));
        }
        let keep = decoder::fixed_keep_indices(&stream.fixed_slots, origin, sampling_hz)?;
        let grids::Grids::Replay(mut file) = grids else {
            return Err(io::Error::other("fixed-origin retry requires a raw spool"));
        };
        let _timer = context.stage.fingerprint_timer();
        let moved = grids::compact(&mut file, times.len(), &keep)?;
        context.stage.record_spool(moved);
        times = keep.into_iter().map(|index| times[index]).collect();
        grids::Grids::Replay(file)
    } else {
        grids
    };
    let spool = match grids {
        grids::Grids::Replay(file) => file,
        grids::Grids::Full(mut samples) => {
            let _fingerprint_timer = context.stage.fingerprint_timer();
            // Validation checked every slot, including any truncated tail.
            samples.truncate(times.len());
            samples.shrink_to_fit();
            for (sample, time) in samples.iter_mut().zip(times) {
                sample.time = time;
            }
            return Ok(Decoded {
                software_fallback: false,
                timeline_recovered: preserve_timeline && partial.is_none(),
                clips: vec![Clip {
                    path,
                    duration,
                    region: VisualRegion::FULL,
                    is_crop: false,
                    samples,
                }],
                crop_source: None,
                partial,
            });
        }
    };
    replay_grids(
        path,
        duration,
        crop_search,
        context,
        GridReplay {
            spool,
            named,
            times,
            partial,
            preserve_timeline,
        },
    )
}

// Replay the complete validated sequence, not independent per-window border
// hypotheses. Callers must establish timestamp/grid pairing before entry.
struct GridReplay {
    spool: std::fs::File,
    named: Option<tempfile::NamedTempFile>,
    times: Vec<f64>,
    partial: Option<PartialDecode>,
    preserve_timeline: bool,
}

fn replay_grids(
    path: PathBuf,
    duration: f64,
    crop_search: bool,
    context: &DecodeContext<'_, '_>,
    replay: GridReplay,
) -> io::Result<Decoded> {
    let GridReplay {
        spool,
        named,
        times,
        partial,
        preserve_timeline,
    } = replay;
    let _fingerprint_timer = context.stage.fingerprint_timer();
    // A 64x64 RGB grid is larger than BufReader's default capacity.
    // Read batches of grids instead of issuing a read for every sample.
    let mut reader = BufReader::with_capacity(GRID_BYTES * 64, spool);
    reader.seek(SeekFrom::Start(0))?;
    let mut detector = BorderDetector::new();
    let mut fringe = crop_search.then(crops::Fringe::new);
    let mut grid = [0; GRID_BYTES];
    let mut samples = Vec::with_capacity(times.len());
    for &time in &times {
        reader.read_exact(&mut grid)?;
        detector.observe(&grid);
        if let Some(fringe) = &mut fringe {
            fringe.observe(&grid);
        }
        samples.push(Sample {
            time,
            frame: thumbnail(&grid, VisualRegion::FULL),
        });
    }
    // Always retain the original spatial evidence. Only reread the
    // temporary samples if a stable border hypothesis survived.
    let mut clips = vec![Clip {
        path: path.clone(),
        duration,
        region: VisualRegion::FULL,
        is_crop: false,
        samples,
    }];
    let mut inset = None;
    if let Some(region) = detector.region() {
        inset = fringe.and_then(|f| f.inset(region)).map(|region| Clip {
            path: path.clone(),
            duration,
            region,
            is_crop: true,
            samples: Vec::with_capacity(times.len()),
        });
        reader.seek(SeekFrom::Start(0))?;
        let mut samples = Vec::with_capacity(times.len());
        for &time in &times {
            reader.read_exact(&mut grid)?;
            if let Some(c) = &mut inset {
                c.samples.push(Sample {
                    time,
                    frame: thumbnail(&grid, c.region),
                });
            }
            samples.push(Sample {
                time,
                frame: thumbnail(&grid, region),
            });
        }
        clips.push(Clip {
            path: path.clone(),
            duration,
            region,
            is_crop: false,
            samples,
        });
    }
    drop(reader);
    let crop_source = named.map(|file| crops::CropSource {
        path,
        duration,
        times,
        raw: file.into_temp_path(),
        inset,
    });
    Ok(Decoded {
        software_fallback: false,
        timeline_recovered: preserve_timeline && partial.is_none(),
        clips,
        crop_source,
        partial,
    })
}

fn informative(frame: &Frame) -> bool {
    // A flat saturated image must not pass just because its channels differ.
    (0..3)
        .map(|channel| {
            let values = frame.iter().skip(channel).step_by(3);
            u32::from(values.clone().max().unwrap() - values.min().unwrap())
        })
        .sum::<u32>()
        >= 96
}

// Four independent bands of relative coarse-cell brightness comparisons.
// A band hit is only a retrieval hint; RGB distance and timing verify it.
fn keys(frame: &Frame) -> [u16; 4] {
    let mut cells = [0_u32; 16];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let i = (y * SIDE + x) * 3;
            cells[(y / 4) * 4 + x / 4] +=
                2 * u32::from(frame[i]) + 5 * u32::from(frame[i + 1]) + u32::from(frame[i + 2]);
        }
    }
    std::array::from_fn(|band| {
        let mut key = (band as u16) << 12;
        for bit in 0..12 {
            let a = (bit * 7 + band * 3) % 16;
            let b = (a + 1 + (bit * 5 + band * 2) % 15) % 16;
            if cells[a] > cells[b] {
                key |= 1 << bit;
            }
        }
        key
    })
}

fn video_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" | "mpg" | "mpeg" | "ts" | "mts"
            )
        })
}

/// Discover pairwise visual intervals across files and directories.
///
/// Uses one probe and one sequential decode per file. Candidate offsets are
/// retrieved from an in-memory local fingerprint index, then verified with
/// RGB thumbnails. Adaptive sampling uses a nominal 125 or 250 ms interval;
/// timestamps are real decoded PTS, but the interval boundaries are approximate.
/// Low-information frames and very common fingerprint bands are suppressed.
/// Stable black-border regions are considered alongside the full frame.
/// Crop, overlay and constant-rate searches are opt-in. No audio, subtitle or deletion claims are made.
pub fn scan_excerpts(roots: impl IntoIterator<Item = impl AsRef<Path>>) -> ExcerptReport {
    scan_excerpts_with_sampling(roots, ExcerptSampling::Adaptive)
}

/// Discover visual intervals with an explicit sampling policy.
pub fn scan_excerpts_with_sampling(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    sampling: ExcerptSampling,
) -> ExcerptReport {
    scan_excerpts_with_options(
        roots,
        ExcerptOptions {
            sampling,
            ..Default::default()
        },
    )
}

/// Discover intervals with explicit sampling and optional spatial crop search.
pub fn scan_excerpts_with_options(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
) -> ExcerptReport {
    scan_excerpts_with_execution(
        roots,
        options,
        None,
        CacheValidation::Strict,
        ScanExecution::default(),
    )
}

/// Reuse content-addressed fingerprints from a persistent directory.
/// Cache failures are reported separately and fall back to ordinary decoding.
/// Arbitrary crop search needs larger raw grids and bypasses this cache.
pub fn scan_excerpts_cached(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
    cache_dir: impl AsRef<Path>,
) -> ExcerptReport {
    scan_excerpts_cached_with_validation(roots, options, cache_dir, CacheValidation::Strict)
}

/// Select strict content validation or opt-in metadata-only reuse.
pub fn scan_excerpts_cached_with_validation(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
    cache_dir: impl AsRef<Path>,
    validation: CacheValidation,
) -> ExcerptReport {
    scan_excerpts_with_execution(
        roots,
        options,
        Some(cache_dir.as_ref()),
        validation,
        ScanExecution::default(),
    )
}

/// Discover intervals with bounded workers and optional structured progress.
pub fn scan_excerpts_with_execution(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
    cache_dir: Option<&Path>,
    validation: CacheValidation,
    execution: ScanExecution<'_>,
) -> ExcerptReport {
    scan_excerpts_with_decoder(
        roots,
        options,
        cache_dir,
        validation,
        execution,
        DecodeOptions::default(),
    )
}

/// Scan with an explicit, optionally experimental decoder profile.
pub fn scan_excerpts_with_decoder(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
    cache_dir: Option<&Path>,
    validation: CacheValidation,
    execution: ScanExecution<'_>,
    decoder: DecodeOptions,
) -> ExcerptReport {
    scan_excerpts_with_photometric(
        roots, options, cache_dir, validation, execution, decoder, false,
    )
}

/// Optionally add an independent, bounded normalized-luminance search.
/// Existing ordinary evidence and timeline/reviewer semantics are unchanged.
pub fn scan_excerpts_with_photometric(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
    cache_dir: Option<&Path>,
    validation: CacheValidation,
    execution: ScanExecution<'_>,
    decoder: DecodeOptions,
    photometric_search: bool,
) -> ExcerptReport {
    scan_excerpts_with_experiments(
        roots,
        options,
        cache_dir,
        validation,
        execution,
        decoder,
        VisualExperiments {
            photometric: photometric_search,
            ..Default::default()
        },
    )
}

/// Independent experimental passes, excluded from ordinary coverage and review.
#[derive(Clone, Copy, Debug, Default)]
pub struct VisualExperiments {
    pub photometric: bool,
    pub reverse: bool,
    pub rotation: bool,
    pub local: bool,
    /// Preferred target documents per local shard. None uses the default;
    /// zero disables the document cap while retaining the sample cap.
    pub local_shard_files: Option<usize>,
}

/// Run ordinary discovery and explicitly selected independent experiments.
pub fn scan_excerpts_with_experiments(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
    cache_dir: Option<&Path>,
    validation: CacheValidation,
    execution: ScanExecution<'_>,
    decoder: DecodeOptions,
    experiments: VisualExperiments,
) -> ExcerptReport {
    scan_excerpts_with_plan(
        roots,
        options,
        cache_dir,
        validation,
        execution,
        DecodePlan::single(decoder),
        experiments,
    )
}

/// Experimental explicit mixed-profile scan. Ordinary scans use a single plan.
pub fn scan_excerpts_with_plan(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
    cache_dir: Option<&Path>,
    validation: CacheValidation,
    execution: ScanExecution<'_>,
    plan: DecodePlan,
    experiments: VisualExperiments,
) -> ExcerptReport {
    scan_excerpts_with_optional_replay(
        roots,
        options,
        cache_dir,
        validation,
        execution,
        plan,
        (experiments, None),
    )
}

/// Opt in to bounded saturation replay using already decoded fingerprints.
/// Adds ordinary RGB evidence, including distinct alignments for baseline pairs.
/// Baseline verified evidence and ordinary matching counters are preserved;
/// derived ambiguity/ranks may change and replay work is reported separately.
pub fn scan_excerpts_with_saturation_replay(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
    cache_dir: Option<&Path>,
    validation: CacheValidation,
    execution: ScanExecution<'_>,
    plan: DecodePlan,
    experiments: VisualExperiments,
) -> (ExcerptReport, SaturationReplayReport) {
    let mut replay = SaturationReplayReport::default();
    let report = scan_excerpts_with_optional_replay(
        roots,
        options,
        cache_dir,
        validation,
        execution,
        plan,
        (experiments, Some(&mut replay)),
    );
    (report, replay)
}

fn scan_excerpts_with_optional_replay(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: ExcerptOptions,
    cache_dir: Option<&Path>,
    validation: CacheValidation,
    execution: ScanExecution<'_>,
    plan: DecodePlan,
    (experiments, replay): (VisualExperiments, Option<&mut SaturationReplayReport>),
) -> ExcerptReport {
    let started = std::time::Instant::now();
    let jobs = execution.jobs.clamp(1, 32);
    let decoder = plan.primary;
    let lanes = match plan.lanes(
        jobs,
        cache_dir.is_some(),
        validation == CacheValidation::Strict,
        options.crop_search,
    ) {
        Ok(lanes) => lanes,
        Err(error) => {
            return ExcerptReport {
                issues: vec![ScanIssue {
                    path: PathBuf::from("decoder settings"),
                    error: io::Error::other(error),
                }],
                ..Default::default()
            };
        }
    };
    let capacities: Vec<_> = lanes.iter().map(|lane| lane.jobs).collect();
    let lane_weights: Option<Vec<_>> = plan.lane_weights.map(|weights| {
        lanes
            .iter()
            .map(|lane| match lane.options.hardware {
                HardwareAcceleration::CudaPlanar => weights[0],
                HardwareAcceleration::Software => weights[1],
                HardwareAcceleration::Qsv => weights[2],
                _ => unreachable!("validated mixed lane"),
            })
            .collect()
    });
    let discovery_stage = Stage::new("Discovery", 0, execution.progress);
    let mut discovery = ScanReport::default();
    let paths = discover(roots, video_extension, &mut discovery);
    let mut report = ExcerptReport {
        issues: discovery.issues,
        ..Default::default()
    };
    report.metrics.jobs = jobs;
    report.metrics.decode_jobs = capacities.iter().sum();
    report.metrics.decode_lanes = lanes.clone();
    report.metrics.decode_lane_weights = plan.lane_weights;
    if lanes.len() > 1 {
        report.metrics.decode_lane_work = vec![DecodeLaneWork::default(); lanes.len()];
    }
    report.metrics.decoder = decoder;
    report.metrics.discovered_files = paths.len();
    report.metrics.stages.push(discovery_stage.finish());
    let inspection = Stage::new("Inspect/hash/probe", paths.len(), execution.progress);
    // Resolve each duration before choosing the common cadence. A dense short
    // query cannot recover fine-grained offsets from a sparsely sampled source.
    let cache = cache_dir.and_then(|dir| {
        let stats = report.cache.get_or_insert_with(|| FingerprintCacheStats {
            validation,
            ..Default::default()
        });
        if options.crop_search {
            stats.bypass_reason = Some("crop search requires raw analysis grids".into());
            return None;
        }
        match cache::Store::open_profiles(dir, lanes.iter().map(|lane| lane.options)) {
            Ok(stores) => Some(stores),
            Err(error) => {
                stats.warnings.push(ScanIssue {
                    path: dir.to_owned(),
                    error,
                });
                None
            }
        }
    });
    if (decoder.checkpoint_seconds.is_some() || lanes.len() > 1) && cache.is_none() {
        report.issues.push(ScanIssue {
            path: cache_dir.unwrap().to_owned(),
            error: io::Error::other(if lanes.len() > 1 {
                "mixed decoder stores could not be opened"
            } else {
                "resumable checkpoint store could not be opened"
            }),
        });
        return report;
    }
    let cache_requested = report.cache.is_some();
    let inspected = parallel_map(paths.into_iter().collect(), jobs, |path| {
        inspection.start(&path);
        let mut stats = FingerprintCacheStats {
            validation,
            ..Default::default()
        };
        let result = if let Some(store) = cache.as_ref().and_then(|stores| stores.first()) {
            store
                .inspect(&path, &mut stats)
                .map(|(identity, duration, reused)| (duration, Some((identity, reused))))
        } else {
            stats.duration_probes += 1;
            probe_duration(&path).map(|duration| (duration, None))
        };
        inspection.complete(&path);
        (path, result, stats)
    });
    let mut probed = Vec::new();
    let mut shortest = f64::INFINITY;
    for (path, result, stats) in inspected {
        if let Some(total) = &mut report.cache {
            total.merge(stats);
        }
        match result {
            Ok((duration, identity)) => {
                shortest = shortest.min(duration);
                probed.push((path, duration, identity));
            }
            Err(error) => report.issues.push(ScanIssue { path, error }),
        }
    }
    report.metrics.stages.push(inspection.finish());
    report.sampling_hz = if options.rate_search && options.sampling == ExcerptSampling::Adaptive {
        DENSE_HZ
    } else {
        options.sampling.rate(shortest)
    };
    report.metrics.source_video_seconds = probed.iter().map(|(_, duration, _)| duration).sum();
    let hz = report.sampling_hz;
    // Keep byte-identical content in the same worker group. That lets the
    // first path populate the cache before a second path attempts reuse.
    let mut groups: Vec<Vec<_>> = Vec::new();
    let mut by_hash = HashMap::new();
    for item in probed {
        let existing = item.2.as_ref().map(|(identity, _)| identity.hash_key());
        if let Some(key) = existing {
            let group = *by_hash.entry(key).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[group].push(item);
        } else {
            groups.push(vec![item]);
        }
    }
    execution::prioritize_decode_groups(&mut groups, |item| item.1);
    // Both hardware lanes initially share the narrow planar admission scope.
    // Resolve each distinct content group's admission before scheduling.
    // Strict content identities permit cached definitive metadata decisions.
    // Genuine probe errors remain scan issues; no cross-profile payload reuse.
    let software = lanes
        .iter()
        .position(|lane| lane.options.hardware == HardwareAcceleration::Software);
    let mut admitted = Vec::new();
    if lanes.len() == 1 {
        admitted.extend(groups.into_iter().map(|group| (group, None)));
    } else {
        let stage = Stage::new("Plan decode lanes", groups.len(), execution.progress);
        // Mixed mode requires a strict persistent cache and inspected identities.
        let store = &cache.as_ref().expect("mixed decoder stores")[0];
        let screened = parallel_map(groups, jobs, |group| {
            let (path, _, identity) = &group[0];
            stage.start(path);
            let mut stats = FingerprintCacheStats {
                validation,
                ..Default::default()
            };
            let mut probed = false;
            let (identity, _) = identity.expect("strict mixed source identity");
            let result = store.planar_admission(path, identity, &mut stats, &mut probed);
            stage.complete(path);
            (group, result, stats, probed)
        });
        for (group, result, stats, probed) in screened {
            report.metrics.decoder_admission_probes += usize::from(probed);
            if let Some(total) = &mut report.cache {
                total.merge(stats);
            }
            match result {
                Ok(true) => admitted.push((group, None)),
                Ok(false) => {
                    if let Some(lane) = software {
                        for (path, _, _) in &group {
                            report
                                .decoder_software_only
                                .insert(path.clone(), "unsupported_planar_metadata");
                        }
                        admitted.push((group, Some(lane)));
                    } else {
                        for (path, _, _) in group {
                            report.issues.push(ScanIssue {
                                path,
                                error: io::Error::new(
                                    io::ErrorKind::Unsupported,
                                    "mixed decoder admission requires a software lane for this source",
                                ),
                            });
                        }
                    }
                }
                Err(error) => {
                    for (path, _, _) in group {
                        report.issues.push(ScanIssue {
                            path,
                            error: io::Error::new(error.kind(), error.to_string()),
                        });
                    }
                }
            }
        }
        report.metrics.stages.push(stage.finish());
    }
    let count = admitted.iter().map(|(group, _)| group.len()).sum();
    let total_seconds = admitted
        .iter()
        .flat_map(|(group, _)| group.iter())
        .map(|item| item.1)
        .sum();
    let fingerprints = Stage::new("Load/decode fingerprints", count, execution.progress);
    fingerprints.video_plan(total_seconds);
    let mut decoded: Vec<_> = execution::parallel_lanes(
        admitted,
        &capacities,
        lane_weights.as_deref(),
        |(group, forced)| {
            (
                group.iter().map(|item| item.1).fold(0.0_f64, f64::max),
                *forced,
            )
        },
        |lane, (group, _)| {
            let context = DecodeContext {
                options: lanes[lane].options,
                stage: &fingerprints,
            };
            let store = cache.as_ref().map(|stores| &stores[lane]);
            group
                .into_iter()
                .map(|(path, duration, identity)| {
                    fingerprints.start(&path);
                    let mut stats = FingerprintCacheStats {
                        validation,
                        ..Default::default()
                    };
                    let strict_identity = identity
                        .as_ref()
                        .filter(|_| validation == CacheValidation::Strict)
                        .map(|(identity, _)| *identity);
                    let started = std::time::Instant::now();
                    let result = if let (Some(store), Some((identity, reused))) = (store, identity)
                    {
                        store.get_or_decode(
                            &path,
                            (identity, reused),
                            duration,
                            hz,
                            &mut stats,
                            &context,
                        )
                    } else {
                        if cache_requested {
                            stats.bypassed += 1;
                            stats.decode_attempts += 1;
                        }
                        decode(path.clone(), duration, hz, options.crop_search, &context)
                    };
                    let elapsed = started.elapsed().as_secs_f64();
                    fingerprints.video_complete(
                        &path,
                        duration,
                        result.as_ref().is_ok_and(|d| d.partial.is_none()),
                        result.as_ref().is_ok_and(|d| d.partial.is_some()),
                    );
                    fingerprints.complete(&path);
                    (
                        path,
                        duration,
                        result,
                        stats,
                        strict_identity,
                        lane,
                        elapsed,
                    )
                })
                .collect::<Vec<_>>()
        },
    )
    .into_iter()
    .flatten()
    .collect();
    // Matching depends on a stable insertion order, including posting caps.
    decoded.sort_by(|a, b| a.0.cmp(&b.0));
    let mut clips = Vec::new();
    let mut crop_sources = Vec::new();
    for (path, duration, result, stats, strict_identity, lane, elapsed) in decoded {
        if lanes.len() > 1 {
            report
                .decoder_assignments
                .insert(path.clone(), lanes[lane].options);
            let work = &mut report.metrics.decode_lane_work[lane];
            work.fresh_attempts += stats.decode_attempts;
            work.cache_hits += stats.hits;
            if stats.decode_attempts > 0
                && result
                    .as_ref()
                    .is_ok_and(|d| d.partial.is_none() && !d.software_fallback)
            {
                work.completed_sources += 1;
                work.completed_source_seconds += duration;
                work.completed_worker_seconds += elapsed;
            }
        }
        if let Some(total) = &mut report.cache {
            total.merge(stats);
        }
        match result {
            Ok(decoded) => {
                if decoded.software_fallback {
                    report.software_fallbacks.push(path.clone());
                }
                if decoded.timeline_recovered {
                    report.timeline_recovered.push(path.clone());
                }
                if decoded.partial.is_none()
                    && let Some(identity) = strict_identity
                {
                    report.source_blake3.insert(
                        path.clone(),
                        blake3::Hash::from_bytes(identity.hash_key())
                            .to_hex()
                            .to_string(),
                    );
                }
                if let Some(partial) = decoded.partial {
                    report.issues.push(ScanIssue {
                        path: path.clone(),
                        error: io::Error::other(format!(
                            "partial decode: retained {} samples ({:.3}-{:.3}s); {}",
                            partial.samples,
                            partial.first_seconds,
                            partial.last_seconds,
                            partial.reason
                        )),
                    });
                    report.partial_videos.insert(path.clone(), partial);
                }
                report.video_durations.insert(path, duration);
                clips.extend(decoded.clips);
                crop_sources.extend(decoded.crop_source);
            }
            Err(error) => report.issues.push(ScanIssue { path, error }),
        }
    }
    (
        report.metrics.decoded_video_seconds,
        report.metrics.decoder_processes,
        report.metrics.decoded_samples,
    ) = fingerprints.decode_work();
    (
        report.metrics.decoder_worker_time,
        report.metrics.fingerprint_worker_time,
    ) = fingerprints.decode_worker_times();
    report.metrics.grid_spool_bytes = fingerprints.spool_bytes();
    report.metrics.stages.push(fingerprints.finish());
    let buffers = clips
        .iter()
        .chain(crop_sources.iter().filter_map(|s| s.inset.as_ref()));
    report.metrics.fingerprint_samples = buffers.clone().map(|clip| clip.samples.len()).sum();
    report.metrics.fingerprint_bytes = buffers
        .map(|clip| clip.samples.capacity() * std::mem::size_of::<Sample>())
        .sum();

    // Dense sampling must not regress detection of lower-frame-rate media.
    // 4 Hz buckets are a subset of 8 Hz buckets, so both passes can reuse
    // the same decoded PTS and thumbnails without synthesizing frames.
    let decoded_hz = report.sampling_hz;
    let mut replay_triggers = replay.is_some().then(|| vec![0_u8; clips.len()]);
    for hz in [STANDARD_HZ, DENSE_HZ] {
        if hz > decoded_hz {
            continue;
        }
        let stage = Stage::new(
            if hz == STANDARD_HZ {
                "Match 4 Hz"
            } else {
                "Match 8 Hz"
            },
            clips.len(),
            execution.progress,
        );
        matching::search(
            &clips,
            matching::SearchPass {
                hz,
                decoded_hz,
                jobs,
                micro: options.sampling == ExcerptSampling::Micro && hz == DENSE_HZ,
                fine_motion_guard: true,
            },
            &mut report,
            &stage,
            replay_triggers.as_deref_mut(),
        );
        report.metrics.stages.push(stage.finish());
    }
    if options.overlay_search {
        for hz in [STANDARD_HZ, DENSE_HZ] {
            if hz > decoded_hz {
                continue;
            }
            let stage = Stage::new(
                if hz == STANDARD_HZ {
                    "Overlay 4 Hz"
                } else {
                    "Overlay 8 Hz"
                },
                clips.len(),
                execution.progress,
            );
            overlays::search(&clips, hz, decoded_hz, &mut report, &stage);
            report.metrics.stages.push(stage.finish());
        }
    }
    if options.rate_search {
        for hz in [STANDARD_HZ, DENSE_HZ] {
            if hz > decoded_hz {
                continue;
            }
            let stage = Stage::new(
                if hz == STANDARD_HZ {
                    "Rate 4 Hz"
                } else {
                    "Rate 8 Hz"
                },
                clips.len(),
                execution.progress,
            );
            rates::search(&clips, hz, decoded_hz, &mut report, &stage);
            report.metrics.stages.push(stage.finish());
        }
    }
    if options.crop_search {
        let mut additional = Vec::new();
        let mut half_steps = Vec::new();
        for hz in [STANDARD_HZ, DENSE_HZ] {
            if hz > decoded_hz {
                continue;
            }
            let stage = Stage::new(
                if hz == STANDARD_HZ {
                    "Crop 4 Hz"
                } else {
                    "Crop 8 Hz"
                },
                crop_sources.len(),
                execution.progress,
            );
            let found = crops::search(
                &crop_sources,
                &clips,
                hz,
                decoded_hz,
                options.rate_search,
                &mut report,
                &stage,
            );
            if hz == STANDARD_HZ {
                additional = found;
            } else {
                half_steps = found;
            }
            report.metrics.stages.push(stage.finish());
        }
        crops::append_missing(&mut report.matches, additional);
        crops::append_missing(&mut report.matches, half_steps);
        if options.rate_search && decoded_hz == DENSE_HZ {
            let stage = Stage::new("Crop mixed cadence", 0, execution.progress);
            crops::search_fractional(&crop_sources, &clips, &mut report);
            report.metrics.stages.push(stage.finish());
        }
        let stage = Stage::new(
            "Crop sparse geometry",
            crop_sources.len(),
            execution.progress,
        );
        let mut adaptive =
            crops::search_adaptive(&crop_sources, &clips, decoded_hz, &mut report, &stage);
        adaptive.unresolved |= report.withheld_crop_boundary_runs > 0;
        report.crop_adaptive = Some(adaptive);
        report.metrics.stages.push(stage.finish());
    }
    if experiments.photometric {
        report.photometric = Some(photometric::search(
            &clips,
            decoded_hz,
            jobs,
            execution.progress,
            &mut report.metrics,
        ));
    }
    if experiments.reverse {
        report.reverse = Some(reverse::search(
            &clips,
            decoded_hz,
            execution.progress,
            &mut report.metrics,
        ));
    }
    if experiments.rotation {
        report.rotation = Some(rotation::search(
            &clips,
            decoded_hz,
            execution.progress,
            &mut report.metrics,
        ));
    }
    if experiments.local {
        report.local = Some(local::search(
            &clips,
            decoded_hz,
            experiments.local_shard_files,
            execution.progress,
            &mut report.metrics,
        ));
    }
    let stage = Stage::new("Consolidate matches", 0, execution.progress);
    report.matches = coalesce(std::mem::take(&mut report.matches));
    report.metrics.stages.push(stage.finish());
    if let (Some(triggers), Some(replay)) = (replay_triggers, replay) {
        let stage = Stage::new("Replay saturated excerpts", 0, execution.progress);
        *replay = matching::recover_saturation(&clips, &triggers, &mut report);
        report.metrics.stages.push(stage.finish());
    }
    let stage = Stage::new("Rank alignment evidence", 0, execution.progress);
    review::rank(&mut report.matches);
    report.metrics.stages.push(stage.finish());
    report.metrics.elapsed = started.elapsed();
    report
}

// The same indexed retrieval and RGB filter is used for full-frame,
// border-normalized and crop candidates. A hit is never sufficient alone.
#[cfg(test)]
fn vote_sample(
    sample: &Sample,
    path: &Path,
    clips: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    step: f64,
    suppressed_lookups: &mut usize,
) -> BTreeSet<Vote> {
    vote_distances(sample, path, clips, index, step, suppressed_lookups)
        .into_keys()
        .collect()
}

// Keep the closest posting per query timestamp and offset. A repeated
// target frame cannot contribute several votes to the same bin.
fn vote_distances(
    sample: &Sample,
    path: &Path,
    clips: &[ClipView<'_>],
    index: &HashMap<u16, Vec<Posting>>,
    step: f64,
    suppressed_lookups: &mut usize,
) -> BTreeMap<Vote, u32> {
    let mut voted = BTreeMap::<Vote, u32>::new();
    if !informative(&sample.frame) {
        return voted;
    }
    for transform in VisualTransform::ALL {
        let frame = transform.apply(&sample.frame);
        let mut postings = HashSet::new();
        for key in keys(&frame) {
            if let Some(bucket) = index.get(&key) {
                if bucket.len() > MAX_POSTINGS {
                    *suppressed_lookups += 1;
                } else {
                    postings.extend(bucket.iter().copied());
                }
            }
        }
        for (other, pos) in postings {
            if path == clips[other].path {
                continue;
            }
            let target = &clips[other].samples[pos];
            let error = distance(&frame, &target.frame);
            if error <= MAX_DISTANCE {
                let bin = ((target.time - sample.time) / step).round() as i64;
                voted
                    .entry((other, transform, bin))
                    .and_modify(|v| *v = (*v).min(error))
                    .or_insert(error);
            }
        }
    }
    voted
}

fn verify(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    transform: VisualTransform,
    offset: f64,
    sampling_hz: u32,
) -> Vec<IntervalMatch> {
    verify_mode(
        left,
        right,
        transform,
        offset,
        sampling_hz,
        VerifyMode::Ordinary,
    )
}

#[derive(Clone, Copy)]
enum VerifyMode<'a> {
    Ordinary,
    Overlay,
    Micro,
    Forward {
        micro: bool,
        rejected: &'a std::cell::Cell<usize>,
        rescued: &'a std::cell::Cell<usize>,
    },
    Replay(&'a std::cell::Cell<usize>),
}

fn micro_pair(left: &ClipView<'_>, right: &ClipView<'_>) -> bool {
    left.duration.min(right.duration) <= 2.0
}

fn verify_mode(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    transform: VisualTransform,
    offset: f64,
    sampling_hz: u32,
    mode: VerifyMode<'_>,
) -> Vec<IntervalMatch> {
    verify_with_window(left, right, transform, offset, sampling_hz, mode, 1.0)
}

fn verify_with_window(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    transform: VisualTransform,
    offset: f64,
    sampling_hz: u32,
    mode: VerifyMode<'_>,
    window_fraction: f64,
) -> Vec<IntervalMatch> {
    let overlay_search = matches!(mode, VerifyMode::Overlay);
    let step = 1.0 / f64::from(sampling_hz);
    let window = step * window_fraction;
    let mut matches = Vec::new();
    let mut run: Vec<(usize, usize)> = Vec::new();
    // Skip only frames whose exact floating-point comparison window
    // cannot contain any target, preserving verification semantics.
    let Some(first) = right.samples.first() else {
        return matches;
    };
    let last = right.samples.last().unwrap();
    let begin = left
        .samples
        .partition_point(|s| s.time + offset + window < first.time);
    let end = left
        .samples
        .partition_point(|s| s.time + offset - window <= last.time);
    for (i, sample) in left.samples[begin..end.max(begin)].iter().enumerate() {
        let i = i + begin;
        if !left.informative[i] {
            continue;
        }
        let target = sample.time + offset;
        let start = right.samples.partition_point(|s| s.time < target - window);
        if right
            .samples
            .get(start)
            .is_none_or(|s| s.time > target + window)
        {
            continue;
        }
        let blocks = left.blocks[i].oriented(transform);
        let mut frame = None;
        let best = right.samples[start..]
            .iter()
            .enumerate()
            .take_while(|(_, s)| s.time <= target + window)
            .filter(|(j, _)| {
                right.informative[start + j] && run.last().is_none_or(|&(_, prev)| start + j > prev)
            })
            .filter_map(|(j, s)| {
                if !overlay_search && blocks.lower_bound(&right.blocks[start + j]) > MAX_DISTANCE {
                    return None;
                }
                let frame = frame.get_or_insert_with(|| transform.apply(&sample.frame));
                let error = if overlay_search {
                    overlays::frame_error(frame, &s.frame)?
                } else {
                    let d = distance(frame, &s.frame);
                    if d > MAX_DISTANCE {
                        return None;
                    }
                    d
                };
                Some((start + j, error))
            })
            // Among visually plausible frames prefer the voted offset.
            // Choosing solely by RGB distance can drift between adjacent
            // nearly identical frames and fragment an otherwise valid run.
            .min_by(|&(j, d), &(k, e)| {
                (right.samples[j].time - target)
                    .abs()
                    .total_cmp(&(right.samples[k].time - target).abs())
                    .then_with(|| (d, j).cmp(&(e, k)))
            });
        if let Some((j, _)) = best {
            if let Some(&(pi, pj)) = run.last()
                && (sample.time - left.samples[pi].time > 2.1 * step
                    || right.samples[j].time - right.samples[pj].time > 2.1 * step)
            {
                finish_run(
                    left,
                    right,
                    transform,
                    &run,
                    &mut matches,
                    sampling_hz,
                    mode,
                );
                run.clear();
            }
            run.push((i, j));
        }
    }
    finish_run(
        left,
        right,
        transform,
        &run,
        &mut matches,
        sampling_hz,
        mode,
    );
    matches
}

fn interval(clip: &ClipView<'_>, first: usize, last: usize, step: f64) -> VisualInterval {
    let start_seconds = clip.samples[first].time.min(clip.duration);
    let end_seconds = (clip.samples[last].time + step).min(clip.duration);
    VisualInterval {
        start_seconds,
        end_seconds,
        coverage: (end_seconds - start_seconds) / clip.duration,
    }
}

fn finish_run(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    transform: VisualTransform,
    run: &[(usize, usize)],
    matches: &mut Vec<IntervalMatch>,
    sampling_hz: u32,
    mode: VerifyMode<'_>,
) {
    let overlay_search = matches!(mode, VerifyMode::Overlay);
    let step = 1.0 / f64::from(sampling_hz);
    // Require temporal change as well as spatial contrast. Repeated static
    // slides and black screens are not sufficient matching evidence.
    if run.len() < 8
        && (!matches!(
            mode,
            VerifyMode::Micro | VerifyMode::Forward { micro: true, .. }
        ) || sampling_hz != DENSE_HZ
            || run.len() < 4
            || !micro_pair(left, right))
    {
        return;
    }
    let (a, b) = run[0];
    let (c, d) = run[run.len() - 1];
    if !run.iter().any(|&(i, j)| {
        distance(&left.samples[a].frame, &left.samples[i].frame) >= 12 * BYTES as u32
            && distance(&right.samples[b].frame, &right.samples[j].frame) >= 12 * BYTES as u32
    }) {
        return;
    }
    let overlay = if overlay_search {
        let Some(evidence) = overlays::evidence(left, right, transform, run) else {
            return;
        };
        Some(evidence)
    } else {
        None
    };
    let left_interval = interval(left, a, c, step);
    let right_interval = interval(right, b, d, step);
    // A single missed sample is tolerated, but sparse hits cannot imply a
    // continuous matching interval.
    let span = (left_interval.end_seconds - left_interval.start_seconds)
        .max(right_interval.end_seconds - right_interval.start_seconds);
    if run.len() as f64 * step < 0.75 * span {
        return;
    }
    if run.len() < 8 {
        // Short evidence must cover almost all of a genuinely short source.
        // Do not admit isolated short hits between two longer files.
        let covers_short = (left.duration <= 2.0 && left_interval.coverage >= 0.9)
            || (right.duration <= 2.0 && right_interval.coverage >= 0.9);
        if !covers_short
            || run.windows(2).any(|p| {
                left.samples[p[1].0].time - left.samples[p[0].0].time > 1.5 * step
                    || right.samples[p[1].1].time - right.samples[p[0].1].time > 1.5 * step
            })
            || run.iter().any(|&(i, j)| {
                distance(
                    &transform.apply(&left.samples[i].frame),
                    &right.samples[j].frame,
                ) > 10 * BYTES as u32
            })
        {
            return;
        }
        let motion = descriptor::motion(left, right, transform, run);
        if motion.mean_change < 4.0 || motion.relative_error.is_none_or(|error| error > 0.25) {
            return;
        }
    }
    // Forward RGB discovery and bounded replay both admit unrelated
    // low-amplitude texture under framewise error alone. Require shared
    // signed temporal changes on actual aligned thumbnail transitions.
    // Specialized geometry/rate/photometric verifiers retain their own
    // profiles; the underlying ordinary verifier stays available to them.
    match mode {
        VerifyMode::Forward {
            rejected, rescued, ..
        } => {
            if !descriptor::shared_fine_motion(left, right, transform, run) {
                if descriptor::shared_multiscale_motion(left, right, transform, run) {
                    rescued.set(rescued.get().saturating_add(1));
                } else {
                    rejected.set(rejected.get().saturating_add(1));
                    return;
                }
            }
        }
        VerifyMode::Replay(rejected)
            if !descriptor::shared_fine_motion(left, right, transform, run) =>
        {
            rejected.set(rejected.get().saturating_add(1));
            return;
        }
        _ => {}
    }
    let mut offsets: Vec<_> = run
        .iter()
        .map(|&(i, j)| right.samples[j].time - left.samples[i].time)
        .collect();
    offsets.sort_by(f64::total_cmp);
    matches.push(build_match(
        left,
        right,
        transform,
        run,
        sampling_hz,
        overlay,
        TemporalAlignment {
            rate: 1.0,
            offset_seconds: offsets[offsets.len() / 2],
        },
    ));
}

fn build_match(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    transform: VisualTransform,
    run: &[(usize, usize)],
    sampling_hz: u32,
    overlay: Option<OverlayEvidence>,
    temporal: TemporalAlignment,
) -> IntervalMatch {
    let step = 1.0 / f64::from(sampling_hz);
    let (a, b) = run[0];
    let (c, d) = run[run.len() - 1];
    let left_interval = interval(left, a, c, step * temporal.rate.recip().max(1.0));
    let right_interval = interval(right, b, d, step * temporal.rate.max(1.0));
    let relationship = match (
        left_interval.coverage >= 0.9,
        right_interval.coverage >= 0.9,
    ) {
        (true, true) => VisualRelationship::FullLengthVisualCandidate,
        (true, false) => VisualRelationship::LeftExcerpt,
        (false, true) => VisualRelationship::RightExcerpt,
        (false, false) => VisualRelationship::SharedMaterial,
    };
    IntervalMatch {
        left: left.path.to_path_buf(),
        right: right.path.to_path_buf(),
        transform,
        relationship,
        temporal,
        sampling_hz,
        left_region: left.region,
        right_region: right.region,
        spatial_match: if left.is_crop || right.is_crop {
            SpatialMatch::Crop
        } else if left.region.is_full_frame() && right.region.is_full_frame() {
            SpatialMatch::FullFrame
        } else {
            SpatialMatch::BlackBorder
        },
        mean_rgb_error: run
            .iter()
            .map(|&(i, j)| {
                f64::from(distance(
                    &transform.apply(&left.samples[i].frame),
                    &right.samples[j].frame,
                ))
            })
            .sum::<f64>()
            / (run.len() * BYTES) as f64,
        motion: descriptor::motion(left, right, transform, run),
        review: AlignmentReview::default(),
        overlay,
        left_interval,
        right_interval,
        aligned_positions: run
            .iter()
            .map(|&(i, j)| (left.samples[i].time, right.samples[j].time))
            .collect(),
        ambiguous: false,
    }
}

fn overlap(a: VisualInterval, b: VisualInterval) -> f64 {
    (a.end_seconds.min(b.end_seconds) - a.start_seconds.max(b.start_seconds)).max(0.0)
}

fn alignment_offset(m: &IntervalMatch) -> f64 {
    // Median of actual matched PTS offsets, rather than the voting bin.
    let mut offsets: Vec<_> = m.aligned_positions.iter().map(|(a, b)| b - a).collect();
    offsets.sort_by(f64::total_cmp);
    offsets[offsets.len() / 2]
}

// Group by the actual pair before comparing alignments. Shared material
// must never create a transitive link between other videos.
fn coalesce(matches: Vec<IntervalMatch>) -> Vec<IntervalMatch> {
    let mut by_pair = BTreeMap::<_, Vec<_>>::new();
    for mut m in matches {
        canonicalize_match(&mut m);
        by_pair
            .entry((m.left.clone(), m.right.clone()))
            .or_default()
            .push(m);
    }
    by_pair.into_values().flat_map(retain_alignments).collect()
}

fn canonicalize_match(m: &mut IntervalMatch) {
    // Preserve the existing descending path order even when a crop query
    // must search a full-frame index in both directions.
    if m.left < m.right {
        std::mem::swap(&mut m.left, &mut m.right);
        std::mem::swap(&mut m.left_region, &mut m.right_region);
        std::mem::swap(&mut m.left_interval, &mut m.right_interval);
        for (left, right) in &mut m.aligned_positions {
            std::mem::swap(left, right);
        }
        m.temporal = m.temporal.inverse();
        m.transform = m.transform.inverse();
        if let Some(overlay) = &mut m.overlay {
            overlay.reorient(m.transform);
        }
        m.relationship = match m.relationship {
            VisualRelationship::LeftExcerpt => VisualRelationship::RightExcerpt,
            VisualRelationship::RightExcerpt => VisualRelationship::LeftExcerpt,
            other => other,
        };
    }
}

fn same_crop_geometry(a: &IntervalMatch, b: &IntervalMatch) -> bool {
    if a.spatial_match != SpatialMatch::Crop || b.spatial_match != SpatialMatch::Crop {
        return true;
    }
    let close = |x: VisualRegion, y: VisualRegion| {
        x.is_full_frame() == y.is_full_frame()
            && x.x.abs_diff(y.x) <= 4
            && x.y.abs_diff(y.y) <= 4
            && (x.x + x.width).abs_diff(y.x + y.width) <= 4
            && (x.y + x.height).abs_diff(y.y + y.height) <= 4
    };
    close(a.left_region, b.left_region) && close(a.right_region, b.right_region)
}

fn evidence_seconds(m: &IntervalMatch) -> f64 {
    m.aligned_positions.len() as f64 / f64::from(m.sampling_hz)
}

fn comparison_step(a: &IntervalMatch, b: &IntervalMatch) -> f64 {
    1.0 / f64::from(a.sampling_hz.min(b.sampling_hz))
}

fn same_time_map(a: &IntervalMatch, b: &IntervalMatch) -> bool {
    if a.temporal.rate == 1.0 && b.temporal.rate == 1.0 {
        return (a.temporal.offset_seconds - b.temporal.offset_seconds).abs()
            <= 2.0 * comparison_step(a, b);
    }
    let start = a
        .left_interval
        .start_seconds
        .max(b.left_interval.start_seconds);
    let end = a.left_interval.end_seconds.min(b.left_interval.end_seconds);
    let tolerance = 2.0 * comparison_step(a, b) * a.temporal.rate.max(b.temporal.rate).max(1.0);
    end > start
        && [start, end]
            .into_iter()
            .all(|t| (a.temporal.right_time(t) - b.temporal.right_time(t)).abs() <= tolerance)
}

// A candidate shadowed by a retained alignment is redundant. Keep this
// asymmetric (coverage of the candidate) for the ordinary and replay paths.
fn redundant_alignment(m: &IntervalMatch, r: &IntervalMatch) -> bool {
    m.transform == r.transform
        && same_crop_geometry(m, r)
        && same_time_map(m, r)
        && overlap(m.left_interval, r.left_interval)
            >= 0.8 * (m.left_interval.end_seconds - m.left_interval.start_seconds)
        && overlap(m.right_interval, r.right_interval)
            >= 0.8 * (m.right_interval.end_seconds - m.right_interval.start_seconds)
}

fn competing_alignment(a: &IntervalMatch, b: &IntervalMatch) -> bool {
    let step = comparison_step(a, b);
    overlap(a.left_interval, b.left_interval) > step
        || overlap(a.right_interval, b.right_interval) > step
}

fn retain_alignments(mut matches: Vec<IntervalMatch>) -> Vec<IntervalMatch> {
    // Nearby voting bins and different sampling rates can describe the
    // same interval. Compare supported seconds, not raw sample counts,
    // preferring denser evidence on a tie. Distinct repeated locations survive.
    matches.sort_by(|a, b| {
        // A whole-frame or border match takes priority over an equivalent
        // crop hypothesis. For crop alternatives, compare geometric error.
        (a.spatial_match == SpatialMatch::Crop)
            .cmp(&(b.spatial_match == SpatialMatch::Crop))
            .then_with(|| evidence_seconds(b).total_cmp(&evidence_seconds(a)))
            .then_with(|| {
                if a.spatial_match == SpatialMatch::Crop && b.spatial_match == SpatialMatch::Crop {
                    a.mean_rgb_error.total_cmp(&b.mean_rgb_error)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| {
                // Prefer the widest spatial evidence for equivalent temporal
                // support; a full-frame match needs no border hypothesis.
                let area = |m: &IntervalMatch| m.left_region.area() * m.right_region.area();
                area(b).cmp(&area(a))
            })
            .then_with(|| (a.temporal.rate != 1.0).cmp(&(b.temporal.rate != 1.0)))
            .then_with(|| b.overlay.is_some().cmp(&a.overlay.is_some()))
            .then_with(|| b.sampling_hz.cmp(&a.sampling_hz))
    });
    let mut retained: Vec<IntervalMatch> = Vec::new();
    for mut m in matches {
        // Recompute ambiguity after coalescing the results of both passes.
        m.ambiguous = false;
        if retained.iter().any(|r| redundant_alignment(&m, r)) {
            continue;
        }
        retained.push(m);
    }
    for i in 0..retained.len() {
        for j in i + 1..retained.len() {
            let a = &retained[i];
            let b = &retained[j];
            if competing_alignment(a, b) {
                retained[i].ambiguous = true;
                retained[j].ambiguous = true;
            }
        }
    }
    retained
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clockwise_and_reflections_have_distinct_meanings() {
        let mut frame = [0; BYTES];
        frame[0] = 255;
        let cw = VisualTransform::Rotate90Clockwise.apply(&frame);
        assert_eq!(cw[(SIDE - 1) * 3], 255);
        assert_eq!(VisualTransform::Rotate270Clockwise.apply(&cw), frame);
        assert_eq!(VisualTransform::Rotate180.apply(&frame)[BYTES - 3], 255);
        assert_eq!(
            VisualTransform::ReflectVertical.apply(&frame)[(SIDE - 1) * SIDE * 3],
            255
        );
        assert_eq!(
            VisualTransform::ReflectHorizontal.apply(&frame)[(SIDE - 1) * 3],
            255
        );
        assert_ne!(
            VisualTransform::ReflectHorizontal.apply(&frame),
            VisualTransform::ReflectVertical.apply(&frame)
        );
    }

    #[test]
    fn all_eight_transforms_are_distinct_and_diagonal_reflections_are_involutions() {
        let frame = std::array::from_fn(|i| (i / 3) as u8);
        let variants: BTreeSet<_> = VisualTransform::ALL
            .into_iter()
            .map(|t| t.apply(&frame))
            .collect();
        assert_eq!(variants.len(), 8);
        for transform in [
            VisualTransform::ReflectMainDiagonal,
            VisualTransform::ReflectAntiDiagonal,
        ] {
            assert_eq!(transform.apply(&transform.apply(&frame)), frame);
        }
        assert_eq!(
            VisualTransform::ReflectMainDiagonal.apply(&frame),
            VisualTransform::ReflectHorizontal
                .apply(&VisualTransform::Rotate90Clockwise.apply(&frame))
        );
        assert_eq!(
            VisualTransform::ReflectAntiDiagonal.apply(&frame),
            VisualTransform::ReflectVertical
                .apply(&VisualTransform::Rotate90Clockwise.apply(&frame))
        );
    }

    #[test]
    fn adaptive_sampling_uses_dense_rate_only_for_short_clips() {
        assert_eq!(ExcerptSampling::Adaptive.rate(3.999), 8);
        assert_eq!(ExcerptSampling::Adaptive.rate(4.0), 4);
        assert_eq!(ExcerptSampling::Adaptive.rate(6.0), 4);
        assert_eq!(ExcerptSampling::Adaptive.rate(f64::INFINITY), 4);
        assert_eq!(ExcerptSampling::Standard.rate(1.0), 4);
        assert_eq!(ExcerptSampling::Dense.rate(1200.0), 8);
        assert_eq!(ExcerptSampling::Micro.rate(1200.0), 8);
    }

    #[test]
    fn static_color_is_not_informative() {
        let frame = std::array::from_fn(|i| if i % 3 == 0 { 255 } else { 0 });
        assert!(!informative(&frame));
    }
}
