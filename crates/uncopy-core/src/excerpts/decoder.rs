//! Decode policy and streaming timestamp/progress collection.
use super::*;
use std::io::BufRead;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HardwareAcceleration {
    #[default]
    Software,
    Auto,
    D3d11va,
    Qsv,
    Cuda,
    /// Select frames on CUDA, download full-size YUV and restore planar layout.
    CudaPlanar,
    /// Ordinary CUDA with a fresh software decode only on NVDEC surface exhaustion.
    CudaFallback,
    /// Keep decoded surfaces on CUDA and download only 64x64 YUV grids.
    CudaThumbnail,
    /// Experimental timestamp selection before CUDA scaling and transfer.
    CudaThumbnailSelected,
    Vaapi,
}

impl HardwareAcceleration {
    /// Requested policy for reports. Only the initial decode profile keys the cache.
    pub fn profile(self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::Auto => "auto",
            Self::D3d11va => "d3d11va",
            Self::Qsv => "qsv",
            Self::Cuda => "cuda",
            Self::CudaPlanar => "cuda-planar",
            Self::CudaFallback => "cuda-fallback",
            Self::CudaThumbnail => "cuda-thumbnail",
            Self::CudaThumbnailSelected => "cuda-thumbnail-selected",
            Self::Vaapi => "vaapi",
        }
    }

    fn argument(self) -> &'static str {
        match self {
            Self::CudaFallback | Self::CudaPlanar => Self::Cuda.profile(),
            Self::Software => "none",
            _ => self.profile(),
        }
    }
}

/// Experimental decoding choices use separate cache identities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeOptions {
    /// Combine downscaling and RGB conversion in one filter stage.
    pub scale_first: bool,
    pub hardware: HardwareAcceleration,
    /// Allow a verified monotonic prefix when decoding fails. Never cache partial data.
    pub recover_partial: bool,
    /// Input decoder threads per worker (1..=8); filters and output stay single-threaded.
    /// Non-reference thread counts use isolated cache identities.
    pub decoder_threads: u8,
    /// Experimental streaming of ordinary visual grids. Crop search retains its spool.
    pub stream_grids: bool,
    /// Independent visual decode worker limit (1..=32). None follows scan jobs.
    /// Scheduling only: deliberately excluded from the fingerprint cache signature.
    pub decode_jobs: Option<u8>,
    /// Experimental resumable software windows (5..=120 seconds).
    pub checkpoint_seconds: Option<u32>,
    /// Verify at most this many new windows per full-source hash (default 1).
    /// Runtime-only, subject to a bounded pending-memory limit.
    pub checkpoint_batch_windows: Option<u8>,
    /// Opt-in ordinary decoding for short or unsupported checkpoint sources.
    pub checkpoint_auto_min_seconds: Option<u32>,
    /// Experimental continuous decoder session per missing span.
    pub checkpoint_continuous: bool,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            scale_first: false,
            hardware: HardwareAcceleration::Software,
            recover_partial: false,
            decoder_threads: 1,
            stream_grids: false,
            decode_jobs: None,
            checkpoint_seconds: None,
            checkpoint_batch_windows: None,
            checkpoint_auto_min_seconds: None,
            checkpoint_continuous: false,
        }
    }
}

/// Explicit, deterministic lane configuration. Only the primary profile is
/// used in ordinary scans; mixed mode is a separate opt-in experiment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecodePlan {
    pub primary: DecodeOptions,
    pub software_jobs: u8,
    /// Separate input thread limit for the software lane. None uses the primary limit.
    pub software_threads: Option<u8>,
    pub qsv_jobs: u8,
    /// Optional relative per-worker throughput: CUDA, software, QSV (1..=1000).
    /// Scheduling only; absent preserves the original capacity heuristic.
    pub lane_weights: Option<[u16; 3]>,
}

/// A requested decoder profile and its worker ceiling, not device attestation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeLane {
    pub options: DecodeOptions,
    pub jobs: usize,
}

impl DecodePlan {
    pub fn single(primary: DecodeOptions) -> Self {
        Self {
            primary,
            ..Self::default()
        }
    }

    /// All lanes retain their individual fingerprint signatures. The initial
    /// experiment refuses checkpoint, crop, partial and metadata-only modes.
    pub fn lanes(
        self,
        scan_jobs: usize,
        persistent_cache: bool,
        strict_validation: bool,
        crop_search: bool,
    ) -> Result<Vec<DecodeLane>, &'static str> {
        self.primary
            .validate_checkpoint(persistent_cache, strict_validation, crop_search)?;
        let primary = DecodeLane {
            options: self.primary,
            jobs: self.primary.effective_decode_jobs(scan_jobs),
        };
        let mut lanes = vec![primary];
        if let Some(threads) = self.software_threads
            && (self.software_jobs == 0 || !(1..=8).contains(&threads))
        {
            return Err("software lane threads require software workers and a value of 1..=8");
        }
        if let Some(weights) = self.lane_weights {
            if weights.iter().any(|weight| !(1..=1000).contains(weight)) {
                return Err("decode lane weights must be in 1..=1000");
            }
            if self.software_jobs == 0 && self.qsv_jobs == 0 {
                return Err("decode lane weights require mixed decoder lanes");
            }
        }
        if self.software_jobs == 0 && self.qsv_jobs == 0 {
            return Ok(lanes);
        }
        if self.primary.hardware != HardwareAcceleration::CudaPlanar {
            return Err("mixed decode lanes require an explicit CUDA planar primary");
        }
        if !persistent_cache || !strict_validation || crop_search {
            return Err("mixed decode lanes require a strict persistent cache without crop search");
        }
        if self.primary.recover_partial || self.primary.scale_first {
            return Err("mixed decode lanes do not support partial recovery or scale-first");
        }
        if primary.jobs + usize::from(self.software_jobs) + usize::from(self.qsv_jobs) > 32 {
            return Err("combined decode lane worker limit must not exceed 32");
        }
        for (hardware, jobs, threads) in [
            (
                HardwareAcceleration::Software,
                self.software_jobs,
                self.software_threads
                    .unwrap_or(self.primary.effective_decoder_threads()),
            ),
            (
                HardwareAcceleration::Qsv,
                self.qsv_jobs,
                self.primary.effective_decoder_threads(),
            ),
        ] {
            if jobs > 0 {
                lanes.push(DecodeLane {
                    options: DecodeOptions {
                        hardware,
                        decode_jobs: Some(jobs),
                        decoder_threads: threads,
                        ..self.primary
                    },
                    jobs: usize::from(jobs),
                });
            }
        }
        Ok(lanes)
    }
}

impl DecodeOptions {
    /// Opt-in, scan-wide software scheduling heuristic. Prefer two or more
    /// simultaneous files when possible and use measured thread tiers.
    /// Keep a fixed input thread count across scans with the same budget,
    /// even as files finish or the library grows. This preserves cache keys.
    /// Only FFmpeg input threads count toward this budget. Filters, output,
    /// inspection and matching have their own concurrency. Hardware profiles
    /// are left untouched. A zero budget is treated as one.
    pub fn with_software_budget(mut self, budget: u16) -> Self {
        if self.hardware == HardwareAcceleration::Software {
            let budget = budget.max(1);
            let threads = match budget {
                1..=3 => 1,
                4..=7 => 2,
                _ => 4,
            };
            self.decoder_threads = threads as u8;
            self.decode_jobs = Some((budget / threads).min(4) as u8);
        }
        self
    }

    pub fn effective_decoder_threads(self) -> u8 {
        self.decoder_threads.clamp(1, 8)
    }

    /// Configured worker ceiling, not the number of active decoder processes.
    pub fn effective_decode_jobs(self, scan_jobs: usize) -> usize {
        self.decode_jobs.map_or(scan_jobs, usize::from).clamp(1, 32)
    }

    pub(super) fn without_checkpoints(self) -> Self {
        Self {
            checkpoint_seconds: None,
            checkpoint_batch_windows: None,
            checkpoint_auto_min_seconds: None,
            checkpoint_continuous: false,
            ..self
        }
    }

    /// Fail closed rather than silently using an ordinary uncached scan.
    pub fn validate_checkpoint(
        self,
        persistent_cache: bool,
        strict_validation: bool,
        crop_search: bool,
    ) -> Result<(), &'static str> {
        if self.checkpoint_continuous && self.checkpoint_seconds.is_none() {
            return Err("continuous checkpoints require a checkpoint interval");
        }
        if let Some(minimum) = self.checkpoint_auto_min_seconds
            && (self.checkpoint_seconds.is_none() || !(1..=21600).contains(&minimum))
        {
            return Err(
                "automatic checkpoint admission requires an interval and a minimum of 1..=21600 seconds",
            );
        }
        if let Some(windows) = self.checkpoint_batch_windows
            && (self.checkpoint_seconds.is_none()
                || !(1..=resume::MAX_BATCH_WINDOWS).contains(&windows))
        {
            return Err(
                "checkpoint batch windows require a checkpoint interval and a value of 1..=8",
            );
        }
        if let Some(seconds) = self.checkpoint_seconds {
            if !(resume::MIN_WINDOW..=resume::MAX_WINDOW).contains(&seconds) {
                return Err("checkpoint window must be 5..=120 seconds");
            }
            if !persistent_cache || !strict_validation || crop_search {
                return Err(
                    "resumable decoding requires a strict persistent cache without crop search",
                );
            }
            if self.hardware != HardwareAcceleration::Software
                || self.stream_grids
                || self.scale_first
                || self.recover_partial
            {
                return Err(
                    "resumable decoding requires the reference software decoder without other experiments or partial recovery",
                );
            }
        }
        Ok(())
    }

    pub(super) fn signature(self, hash: &mut blake3::Hasher) {
        if let Some(seconds) = self.checkpoint_seconds {
            hash.update(b"uncopy-resumable-grid-windows-v2-rational-cfr");
            hash.update(&seconds.to_le_bytes());
            if self.checkpoint_continuous {
                hash.update(b"uncopy-continuous-checkpoint-transport-v1");
            }
        }
        // Preserve the reference software cache namespace.
        if self.scale_first || self.hardware != HardwareAcceleration::Software {
            hash.update(b"uncopy-decode-profile-v1");
            hash.update(&[u8::from(self.scale_first)]);
            hash.update(self.hardware.argument().as_bytes());
        }
        if self.hardware == HardwareAcceleration::Qsv {
            hash.update(b"uncopy-qsv-selected-planar-v2");
        }
        if self.hardware == HardwareAcceleration::CudaPlanar {
            hash.update(b"uncopy-cuda-selected-planar-v2-fixed-recovery");
        }
        if self.stream_grids {
            hash.update(b"uncopy-stream-grids-v1");
        }
        let threads = self.effective_decoder_threads();
        if threads != 1 {
            hash.update(b"uncopy-decoder-threads-v1");
            hash.update(&[threads]);
        }
    }

    pub(super) fn configure(self, command: &mut Command) {
        match self.hardware {
            HardwareAcceleration::Software => {}
            HardwareAcceleration::CudaPlanar
            | HardwareAcceleration::CudaThumbnail
            | HardwareAcceleration::CudaThumbnailSelected => {
                command.args(["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]);
            }
            other => {
                command.args(["-hwaccel", other.argument()]);
            }
        }
    }

    pub(super) fn filter(self, hz: u32, preserve_timeline: bool) -> String {
        self.filter_with_transfer(hz, preserve_timeline, "")
    }

    pub(super) fn qsv_filter(self, hz: u32, preserve_timeline: bool, surface: &str) -> String {
        self.planar_filter(hz, preserve_timeline, surface)
    }

    pub(super) fn planar_filter(self, hz: u32, preserve_timeline: bool, surface: &str) -> String {
        let transfer = match surface {
            "nv12" => "hwdownload,format=nv12,format=yuv420p,",
            "p010le" => "hwdownload,format=p010le,format=yuv420p10le,",
            _ => unreachable!("hardware surface must be selected by the probe"),
        };
        self.filter_with_transfer(hz, preserve_timeline, transfer)
    }

    fn filter_with_transfer(self, hz: u32, preserve_timeline: bool, transfer: &str) -> String {
        // The original CUDA thumbnail profile selects after downloading.
        // The experimental selected profile attempts selection on hardware
        // frames first; unsupported filter graphs must fail, not silently mix caches.
        let prefix = if self.hardware == HardwareAcceleration::CudaThumbnail {
            "scale_cuda=64:64:format=nv12:interp_algo=lanczos,hwdownload,format=nv12,"
        } else {
            ""
        };
        let scale = if self.hardware == HardwareAcceleration::CudaThumbnailSelected {
            "scale_cuda=64:64:format=nv12:interp_algo=lanczos,hwdownload,format=nv12,format=rgb24"
        } else if self.hardware == HardwareAcceleration::CudaThumbnail {
            "format=rgb24"
        } else if self.scale_first {
            "scale=64:64:flags=area,format=rgb24"
        } else {
            "format=rgb24,scale=64:64:flags=area"
        };
        // The retry avoids STARTPTS, which is reset by filter graph
        // reinitialization. Select backwards bucket changes too, so the
        // validator can reject a remaining timestamp discontinuity.
        if preserve_timeline {
            format!(
                r"{prefix}select=isnan(prev_selected_t)+not(eq(floor(t*{hz})\,floor(prev_selected_t*{hz}))),{transfer}{scale},showinfo=checksum=0"
            )
        } else {
            format!(
                r"{prefix}setpts=PTS-STARTPTS,select=isnan(prev_selected_t)+gt(floor(t*{hz})\,floor(prev_selected_t*{hz})),{transfer}{scale},showinfo=checksum=0"
            )
        }
    }
}

/// Select an explicit download format only for known 4:2:0 QSV surfaces.
fn qsv_surface_from_probe(metadata: &str) -> Option<&'static str> {
    let field = |key| {
        metadata.lines().find_map(|line| {
            let (name, value) = line.trim().split_once('=')?;
            (name == key).then_some(value)
        })
    };
    match (field("codec_name"), field("pix_fmt")) {
        (Some("h264" | "hevc"), Some("yuv420p")) => Some("nv12"),
        (Some("hevc"), Some("yuv420p10le")) => Some("p010le"),
        _ => None,
    }
}

/// Do not force a hardware download on codecs or formats not covered by this
/// experiment. They retain the existing QSV negotiation behavior.
pub(super) fn qsv_surface(path: &Path) -> io::Result<Option<&'static str>> {
    let output = crate::media_process::capture(
        Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-select_streams",
                "V:0",
                "-show_entries",
                "stream=codec_name,pix_fmt",
                "-of",
                "default=nw=1",
            ])
            .arg(path),
        4096,
    )?;
    if !output.status.success() {
        return Err(io::Error::other("could not probe QSV input pixel format"));
    }
    Ok(qsv_surface_from_probe(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

/// The CUDA experiment admits only explicit, known surface layouts without
/// stream side data. In particular, do not bypass display-matrix rotation.
fn cuda_planar_surface_from_probe(metadata: &str) -> Option<&'static str> {
    let mut codec = None;
    let mut format = None;
    for line in metadata.lines() {
        let (key, value) = line.trim().split_once('=')?;
        match key {
            "codec_name" if codec.is_none() => codec = Some(value),
            "pix_fmt" if format.is_none() => format = Some(value),
            _ => return None,
        }
    }
    match (codec, format) {
        (Some("h264" | "hevc"), Some("yuv420p")) => Some("nv12"),
        (Some("hevc"), Some("yuv420p10le")) => Some("p010le"),
        _ => None,
    }
}

pub(super) fn cuda_planar_surface(path: &Path) -> io::Result<&'static str> {
    let output = crate::media_process::capture(
        Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-select_streams",
                "V:0",
                "-show_entries",
                "stream=codec_name,pix_fmt:stream_side_data=side_data_type",
                "-of",
                "default=nw=1",
            ])
            .arg(path),
        4096,
    )?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(io::Error::other("could not probe CUDA planar input"));
    }
    cuda_planar_surface_from_probe(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "CUDA planar requires H.264/HEVC 8-bit or HEVC 10-bit 4:2:0 without stream side data",
        )
    })
}

pub(super) struct DecodeContext<'a, 'b> {
    pub options: DecodeOptions,
    pub stage: &'a Stage<'b>,
}

// The first-frame probe uses the same decoder and transfer graph as the
// retry. Do not assume a container start_pts is the actual decoded origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FixedOrigin {
    pub tick: i64,
    time_base: (u32, u32),
}

fn showinfo_time_base(line: &str) -> io::Result<Option<(u32, u32)>> {
    let Some((_, tail)) = line.split_once("config in time_base:") else {
        return Ok(None);
    };
    let parsed = tail
        .trim()
        .split(|c: char| c == ',' || c.is_whitespace())
        .next()
        .and_then(|value| value.split_once('/'))
        .and_then(|(n, d)| Some((n.parse::<u32>().ok()?, d.parse::<u32>().ok()?)))
        .filter(|&(n, d)| n > 0 && d > 0);
    parsed
        .map(Some)
        .ok_or_else(|| io::Error::other("invalid showinfo timebase"))
}

fn showinfo_tick(line: &str) -> io::Result<i64> {
    line.split_once(" pts:")
        .and_then(|(_, tail)| tail.split_whitespace().next())
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|tick| tick.unsigned_abs() <= (1_u64 << 52))
        .ok_or_else(|| io::Error::other("invalid fixed-origin timestamp tick"))
}

fn origin_from_log(log: &str) -> io::Result<FixedOrigin> {
    let mut time_base = None;
    for line in log.lines().filter(|line| line.contains("showinfo")) {
        if let Some(base) = showinfo_time_base(line)? {
            time_base = Some(base);
        }
        if line.contains(" n:") {
            let time_base =
                time_base.ok_or_else(|| io::Error::other("missing decoded origin timebase"))?;
            return Ok(FixedOrigin {
                tick: showinfo_tick(line)?,
                time_base,
            });
        }
    }
    Err(io::Error::other("missing decoded origin frame"))
}

pub(super) fn probe_fixed_origin(
    path: &Path,
    duration: f64,
    hz: u32,
    context: &DecodeContext<'_, '_>,
) -> io::Result<FixedOrigin> {
    let surface = cuda_planar_surface(path)?;
    let planar = context.options.planar_filter(hz, true, surface);
    let (_, tail) = planar
        .split_once(",hwdownload,")
        .ok_or_else(|| io::Error::other("missing planar transfer"))?;
    let filter = format!("select=isnan(prev_selected_t),hwdownload,{tail}");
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
        "-threads",
        &context.options.effective_decoder_threads().to_string(),
    ]);
    context.options.configure(&mut command);
    let _timer = context.stage.decoder_timer();
    context.stage.video_attempt(path, duration);
    let output = crate::media_process::capture(
        command
            .args(["-protocol_whitelist", "file", "-i"])
            .arg(path)
            .args([
                "-map",
                "0:V:0",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                &filter,
                "-frames:v",
                "1",
                "-f",
                "null",
                "-",
            ]),
        4096,
    )?;
    if !output.status.success() {
        return Err(io::Error::other("fixed-origin first-frame decode failed"));
    }
    let origin = origin_from_log(&String::from_utf8_lossy(&output.stderr))?;
    context.stage.video_progress(path, duration, 0.0, 1);
    Ok(origin)
}

/// Keep the first selected frame in each bucket across graph restarts.
/// Only an observed counter reset may introduce a redundant bucket.
pub(super) fn fixed_keep_indices(
    slots: &[(i64, bool)],
    origin: FixedOrigin,
    hz: u32,
) -> io::Result<Vec<usize>> {
    let (num, den) = origin.time_base;
    let mut last_tick = None;
    let mut last_bucket = None;
    let mut keep = Vec::with_capacity(slots.len());
    for (i, &(tick, reset)) in slots.iter().enumerate() {
        if tick < 0 || (i == 0 && tick != 0) || last_tick.is_some_and(|last| tick <= last) {
            return Err(io::Error::other("invalid fixed-origin timestamp sequence"));
        }
        let bucket = i128::from(tick) * i128::from(num) * i128::from(hz) / i128::from(den);
        if last_bucket == Some(bucket) {
            if !reset {
                return Err(io::Error::other("unexpected repeated sampling bucket"));
            }
        } else {
            keep.push(i);
        }
        last_tick = Some(tick);
        last_bucket = Some(bucket);
    }
    Ok(keep)
}

pub(super) const SURFACE_ERROR: &str = "No decoder surfaces left";

pub(super) struct TimestampStream {
    pub times: Vec<f64>,
    pub diagnostics: String,
    pub surface_exhausted: bool,
    pub reinitializations: usize,
    pub fixed_slots: Vec<(i64, bool)>,
}

/// Drain stderr while FFmpeg is running. Keep exact sampled timestamps,
/// but only a bounded diagnostic tail instead of all showinfo lines.
#[cfg(test)]
pub(super) fn collect_timestamps(
    input: impl BufRead,
    preserve_timeline: bool,
    progress: impl FnMut(f64, usize),
) -> io::Result<TimestampStream> {
    collect_timestamps_with_origin(input, preserve_timeline, None, progress)
}

pub(super) fn collect_timestamps_with_origin(
    mut input: impl BufRead,
    preserve_timeline: bool,
    fixed: Option<FixedOrigin>,
    mut progress: impl FnMut(f64, usize),
) -> io::Result<TimestampStream> {
    let mut fixed_slots = Vec::new();
    let mut fixed_base = None;
    let mut times = Vec::new();
    let mut origin = None;
    let mut reinitializations = 0;
    let mut previous_number = None;
    let mut surface_exhausted = false;
    let mut tail = std::collections::VecDeque::new();
    let mut last = Instant::now();
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        if input.read_until(b'\n', &mut buffer)? == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&buffer);
        let line = line.trim_end_matches(['\r', '\n']);
        // The decoder error can scroll out of the bounded tail. Match the
        // standalone FFmpeg log message, not filenames or metadata values.
        if line == SURFACE_ERROR
            || (line.starts_with('[')
                && line.contains(" @ ")
                && line
                    .rsplit_once("] ")
                    .is_some_and(|(_, message)| message == SURFACE_ERROR))
        {
            surface_exhausted = true;
        }
        if let Some(fixed) = fixed
            && line.contains("showinfo")
            && let Some(base) = showinfo_time_base(line)?
        {
            if base != fixed.time_base {
                return Err(io::Error::other("fixed-origin filter timebase changed"));
            }
            fixed_base = Some(base);
        }
        if line.contains("showinfo") && line.contains(" n:") {
            // Keep a slot for every sampled frame, including a malformed
            // timestamp. Silently dropping a slot would shift RGB alignment.
            let number = line
                .split_once(" n:")
                .and_then(|(_, tail)| tail.split_whitespace().next())
                .and_then(|value| value.parse::<usize>().ok());
            let reset = number == Some(0) && previous_number.is_some();
            if reset {
                reinitializations += 1;
            }
            if fixed.is_some() {
                if fixed_base.is_none()
                    || (!reset && number != Some(previous_number.map_or(0, |n| n + 1)))
                {
                    return Err(io::Error::other("invalid fixed-origin showinfo sequence"));
                }
                fixed_slots.push((showinfo_tick(line)?, reset));
            }
            previous_number = number;
            let mut time = line
                .split_once("pts_time:")
                .and_then(|(_, tail)| tail.split_whitespace().next())
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(f64::NAN);
            if preserve_timeline && time.is_finite() {
                // One origin for the entire decoded stream, not per graph.
                // Keep invalid first samples invalid for validation.
                time -= *origin.get_or_insert(time);
            }
            times.push(time);
            if time.is_finite()
                && time >= 0.0
                && (times.len() == 1 || last.elapsed() >= Duration::from_millis(500))
            {
                progress(time, times.len());
                last = Instant::now();
            }
        } else {
            if tail.len() == 32 {
                tail.pop_front();
            }
            tail.push_back(line.to_owned());
        }
    }
    if let Some(&time) = times.last().filter(|t| t.is_finite() && **t >= 0.0) {
        progress(time, times.len());
    }
    Ok(TimestampStream {
        surface_exhausted,
        times,
        diagnostics: tail.into_iter().collect::<Vec<_>>().join("\n"),
        reinitializations,
        fixed_slots,
    })
}

/// A safely paired prefix, not a claim that the rest of the media is unique.
#[derive(Clone, Debug)]
pub struct PartialDecode {
    pub samples: usize,
    pub first_seconds: f64,
    pub last_seconds: f64,
    pub reason: String,
}

pub(super) const MIN_RECOVERY_SAMPLES: usize = 8;

pub(super) fn validate_samples(
    times: &mut Vec<f64>,
    bytes: u64,
    failure: Option<String>,
    recover: bool,
) -> io::Result<Option<PartialDecode>> {
    let count = times.len();
    let expected = (count as u64)
        .checked_mul(GRID_BYTES as u64)
        .ok_or_else(|| io::Error::other("decoded frame size overflow"))?;
    if bytes != expected {
        return Err(io::Error::other(format!(
            "decoded frame count mismatch: {count} timestamp slots, {} complete RGB grids, {} trailing bytes{}",
            bytes / GRID_BYTES as u64,
            bytes % GRID_BYTES as u64,
            failure
                .as_ref()
                .map_or_else(String::new, |s| format!("; {s}"))
        )));
    }
    if times.is_empty() {
        return Err(io::Error::other(format!(
            "no sampled video frames{}",
            failure
                .as_ref()
                .map_or_else(String::new, |s| format!("; {s}"))
        )));
    }
    let mut prefix = count;
    let mut problem = None;
    for (i, &time) in times.iter().enumerate() {
        if !time.is_finite() || time < 0.0 {
            prefix = i;
            problem = Some(format!("invalid timestamp at sample {i}: {time}"));
            break;
        }
        if i > 0 && times[i - 1] >= time {
            prefix = i;
            problem = Some(format!(
                "non-increasing timestamp at sample {i}: previous {}, current {time}",
                times[i - 1]
            ));
            break;
        }
    }
    let reason = match (problem, failure) {
        (None, None) => return Ok(None),
        (Some(a), Some(b)) => format!("{a}; {b}"),
        (Some(a), None) | (None, Some(a)) => a,
    };
    if !recover || prefix < MIN_RECOVERY_SAMPLES {
        return Err(io::Error::other(format!(
            "{reason}; {prefix}/{count} monotonic timestamp slots paired with RGB grids"
        )));
    }
    times.truncate(prefix);
    Ok(Some(PartialDecode {
        samples: prefix,
        first_seconds: times[0],
        last_seconds: times[prefix - 1],
        reason,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_plan_preserves_separate_profile_keys_and_single_scan_options() {
        let single = DecodeOptions::default().with_software_budget(16);
        let lanes = DecodePlan::single(single)
            .lanes(20, false, false, false)
            .unwrap();
        assert_eq!(
            lanes,
            [DecodeLane {
                options: single,
                jobs: 4
            }]
        );
        let plan = DecodePlan {
            primary: DecodeOptions {
                hardware: HardwareAcceleration::CudaPlanar,
                decode_jobs: Some(1),
                stream_grids: true,
                ..Default::default()
            },
            software_jobs: 2,
            software_threads: Some(4),
            qsv_jobs: 1,
            lane_weights: None,
        };
        let lanes = plan.lanes(20, true, true, false).unwrap();
        assert_eq!(lanes.iter().map(|lane| lane.jobs).sum::<usize>(), 4);
        assert_eq!(lanes[0].options, plan.primary);
        assert_eq!(lanes[1].options.hardware, HardwareAcceleration::Software);
        assert_eq!(lanes[1].options.decoder_threads, 4);
        assert_eq!(lanes[2].options.hardware, HardwareAcceleration::Qsv);
        let key = |options: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            options.signature(&mut hash);
            hash.finalize()
        };
        assert_eq!(
            key(lanes[1].options),
            key(DecodeOptions {
                stream_grids: true,
                decoder_threads: 4,
                ..Default::default()
            })
        );
        assert_ne!(key(lanes[0].options), key(lanes[1].options));
        assert_ne!(key(lanes[1].options), key(lanes[2].options));
        for (cache, strict, crop) in [
            (false, true, false),
            (true, false, false),
            (true, true, true),
        ] {
            assert!(plan.lanes(20, cache, strict, crop).is_err());
        }
        assert!(
            DecodePlan {
                software_jobs: 32,
                ..plan
            }
            .lanes(20, true, true, false)
            .is_err()
        );
        assert!(
            DecodePlan {
                software_threads: Some(0),
                ..plan
            }
            .lanes(20, true, true, false)
            .is_err()
        );
    }

    #[test]
    fn software_budget_bounds_threads_and_preserves_equivalent_cache_profiles() {
        let options = DecodeOptions::default();
        for budget in 0..=256 {
            let planned = options.with_software_budget(budget);
            let workers = planned.effective_decode_jobs(32);
            assert!((1..=4).contains(&workers));
            assert!(
                workers * usize::from(planned.effective_decoder_threads())
                    <= usize::from(budget.max(1))
            );
        }
        let signature = |options: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            options.signature(&mut hash);
            hash.finalize()
        };
        for (budget, workers, threads) in [
            (1, 1, 1),
            (3, 3, 1),
            (4, 2, 2),
            (7, 3, 2),
            (8, 2, 4),
            (12, 3, 4),
            (20, 4, 4),
        ] {
            let planned = options.with_software_budget(budget);
            assert_eq!(planned.decode_jobs, Some(workers));
            assert_eq!(planned.decoder_threads, threads);
            assert_eq!(
                signature(planned),
                signature(DecodeOptions {
                    decoder_threads: threads,
                    ..options
                })
            );
        }
        let cuda = DecodeOptions {
            hardware: HardwareAcceleration::Cuda,
            ..options
        };
        assert_eq!(cuda.with_software_budget(16), cuda);
    }

    #[test]
    fn recognize_only_decoder_diagnostics_even_outside_the_tail() {
        let read = |s: &str| collect_timestamps(s.as_bytes(), false, |_, _| {}).unwrap();
        let data = format!(
            "[h264 @ 0x1234] No decoder surfaces left\r\n{}",
            "warning\n".repeat(48)
        );
        let stream = read(&data);
        assert!(stream.surface_exhausted);
        assert!(!stream.diagnostics.contains(SURFACE_ERROR));
        for other in [
            "title : No decoder surfaces left",
            "Invalid NAL unit",
            "No decoder surfaces left.mp4",
        ] {
            assert!(!read(other).surface_exhausted);
        }
    }

    #[test]
    fn qsv_selects_before_download_and_restores_planar_layout() {
        for scale_first in [false, true] {
            let options = DecodeOptions {
                hardware: HardwareAcceleration::Qsv,
                scale_first,
                ..Default::default()
            };
            for preserve in [false, true] {
                for (surface, planar) in [("nv12", "yuv420p"), ("p010le", "yuv420p10le")] {
                    let filter = options.qsv_filter(8, preserve, surface);
                    let transfer = format!(",hwdownload,format={surface},format={planar},");
                    assert!(filter.contains(&transfer));
                    assert!(filter.find("select=").unwrap() < filter.find("hwdownload").unwrap());
                    assert!(filter.find("hwdownload").unwrap() < filter.find("scale=").unwrap());
                    assert_eq!(filter.contains("setpts=PTS-STARTPTS"), !preserve);
                    assert!(filter.ends_with(",showinfo=checksum=0"));
                    assert_eq!(filter.replace(&transfer, ","), options.filter(8, preserve));
                }
            }
        }
    }

    #[test]
    fn qsv_surface_selection_is_codec_and_depth_specific() {
        for codec in ["h264", "hevc"] {
            assert_eq!(
                qsv_surface_from_probe(&format!("codec_name={codec}\r\npix_fmt=yuv420p\r\n")),
                Some("nv12")
            );
        }
        assert_eq!(
            qsv_surface_from_probe("codec_name=hevc\npix_fmt=yuv420p10le\n"),
            Some("p010le")
        );
        for metadata in [
            "codec_name=ffv1\npix_fmt=yuv420p",
            "codec_name=h264\npix_fmt=yuv420p10le",
            "codec_name=hevc\npix_fmt=yuv444p",
            "codec_name=h264",
            "",
        ] {
            assert_eq!(qsv_surface_from_probe(metadata), None);
        }
    }

    #[test]
    fn cuda_planar_has_strict_admission_and_preserves_filter_order() {
        for codec in ["h264", "hevc"] {
            assert_eq!(
                cuda_planar_surface_from_probe(&format!("codec_name={codec}\npix_fmt=yuv420p\n")),
                Some("nv12")
            );
        }
        assert_eq!(
            cuda_planar_surface_from_probe("codec_name=hevc\npix_fmt=yuv420p10le\n"),
            Some("p010le")
        );
        for metadata in [
            "",
            "codec_name=h264\npix_fmt=yuv420p\nside_data_type=Display Matrix",
            "codec_name=h264\ncodec_name=hevc\npix_fmt=yuv420p",
            "codec_name=mpeg4\npix_fmt=yuv420p",
            "codec_name=h264\npix_fmt=yuv420p10le",
            "codec_name=hevc\npix_fmt=yuv444p",
        ] {
            assert_eq!(cuda_planar_surface_from_probe(metadata), None);
        }
        let options = DecodeOptions {
            hardware: HardwareAcceleration::CudaPlanar,
            ..Default::default()
        };
        let mut command = Command::new("ffmpeg");
        options.configure(&mut command);
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]
        );
        for preserve in [false, true] {
            for surface in ["nv12", "p010le"] {
                let filter = options.planar_filter(8, preserve, surface);
                assert!(filter.find("select=").unwrap() < filter.find("hwdownload").unwrap());
                assert!(
                    filter.ends_with("format=rgb24,scale=64:64:flags=area,showinfo=checksum=0")
                );
            }
        }
        let signature = |hardware| {
            let mut hash = blake3::Hasher::new();
            DecodeOptions {
                hardware,
                ..options
            }
            .signature(&mut hash);
            hash.finalize()
        };
        for reference in [
            HardwareAcceleration::Software,
            HardwareAcceleration::Cuda,
            HardwareAcceleration::CudaFallback,
            HardwareAcceleration::CudaThumbnailSelected,
        ] {
            assert_ne!(signature(options.hardware), signature(reference));
        }
    }

    #[test]
    fn cuda_thumbnail_keeps_explicit_profile_and_distinct_cache_identity() {
        let options = |hardware| DecodeOptions {
            hardware,
            ..Default::default()
        };
        let thumbnail = options(HardwareAcceleration::CudaThumbnail);
        let mut command = Command::new("ffmpeg");
        thumbnail.configure(&mut command);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]);
        for preserve in [false, true] {
            let filter = thumbnail.filter(8, preserve);
            assert!(filter.starts_with(
                "scale_cuda=64:64:format=nv12:interp_algo=lanczos,hwdownload,format=nv12,"
            ));
            assert!(filter.ends_with(",format=rgb24,showinfo=checksum=0"));
            assert!(filter.contains("floor(t*8)"));
            assert_eq!(filter.contains("setpts=PTS-STARTPTS"), !preserve);
        }
        let signature = |options: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            options.signature(&mut hash);
            hash.finalize()
        };
        assert_ne!(
            signature(thumbnail),
            signature(options(HardwareAcceleration::Cuda))
        );
        assert_ne!(signature(thumbnail), signature(DecodeOptions::default()));
        assert!(
            !options(HardwareAcceleration::Cuda)
                .filter(8, false)
                .contains("scale_cuda")
        );
    }

    #[test]
    fn cuda_selected_profile_filters_before_scale_and_has_separate_cache() {
        let options = |hardware| DecodeOptions {
            hardware,
            ..Default::default()
        };
        let selected = options(HardwareAcceleration::CudaThumbnailSelected);
        let mut command = Command::new("ffmpeg");
        selected.configure(&mut command);
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]
        );
        for preserve in [false, true] {
            let filter = selected.filter(8, preserve);
            assert!(filter.find("select=").unwrap() < filter.find("scale_cuda=").unwrap());
            assert!(filter.find("scale_cuda=").unwrap() < filter.find("hwdownload").unwrap());
            assert!(filter.ends_with(",format=rgb24,showinfo=checksum=0"));
            assert!(filter.contains("floor(t*8)"));
            assert_eq!(filter.contains("setpts=PTS-STARTPTS"), !preserve);
        }
        let signature = |options: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            options.signature(&mut hash);
            hash.finalize()
        };
        assert_ne!(
            signature(selected),
            signature(options(HardwareAcceleration::CudaThumbnail))
        );
        assert_ne!(signature(selected), signature(DecodeOptions::default()));
    }

    #[test]
    fn fixed_origin_keeps_first_bucket_and_rejects_unexplained_duplicates() {
        let origin = origin_from_log(
            "[showinfo] config in time_base: 1/15360, frame_rate: 30/1\n[showinfo] n:0 pts:353 pts_time:0.022982",
        )
        .unwrap();
        assert_eq!(origin.tick, 353);
        let slots = [(0, false), (2048, false), (2560, true), (4096, false)];
        assert_eq!(fixed_keep_indices(&slots, origin, 8).unwrap(), [0, 1, 3]);
        assert!(
            fixed_keep_indices(&[(0, false), (2048, false), (2560, false)], origin, 8).is_err()
        );
        assert!(fixed_keep_indices(&[(0, false), (2048, false), (1024, true)], origin, 8).is_err());
        let input = b"[showinfo] config in time_base: 1/15360\n[showinfo] n:0 pts:0 pts_time:0\n[showinfo] n:1 pts:2048 pts_time:0.133333\n[showinfo] config in time_base: 1/15360\n[showinfo] n:0 pts:2560 pts_time:0.166667\n";
        let stream =
            collect_timestamps_with_origin(&input[..], false, Some(origin), |_, _| {}).unwrap();
        assert_eq!(stream.fixed_slots, slots[..3]);
        assert_eq!(stream.times, [0.0, 0.133333, 0.166667]);
        let changed = b"[showinfo] config in time_base: 1/30\n";
        assert!(
            collect_timestamps_with_origin(&changed[..], false, Some(origin), |_, _| {}).is_err()
        );
    }

    #[test]
    fn timestamp_stream_keeps_exact_pts_and_reports_final_progress() {
        let input = b"header\n[showinfo] n:0 pts_time:0\n[showinfo] n:1 pts_time:0.137\nwarning\n[showinfo] n:2 pts_time:0.281\n";
        let mut events = Vec::new();
        let stream = collect_timestamps(&input[..], false, |t, n| events.push((t, n))).unwrap();
        let times = stream.times;
        let tail = stream.diagnostics;
        assert_eq!(times, vec![0.0, 0.137, 0.281]);
        assert_eq!(events.first(), Some(&(0.0, 1)));
        assert_eq!(events.last(), Some(&(0.281, 3)));
        assert_eq!(tail, "header\nwarning");
        let stream = collect_timestamps(
            &b"bad path \xff\n[showinfo] n:0 pts_time:0.25\n"[..],
            false,
            |_, _| {},
        )
        .unwrap();
        let times = stream.times;
        let tail = stream.diagnostics;
        assert_eq!(times, vec![0.25]);
        assert!(tail.contains('\u{fffd}'));
    }

    #[test]
    fn partial_recovery_requires_exact_frame_pairing_and_monotonic_prefix() {
        let times: Vec<_> = (0..12).map(|i| f64::from(i) / 8.0).collect();
        let bytes = times.len() as u64 * GRID_BYTES as u64;
        assert!(
            validate_samples(&mut times.clone(), bytes, None, false)
                .unwrap()
                .is_none()
        );
        let mut bad = times.clone();
        bad[9] = bad[8];
        let error = validate_samples(&mut bad.clone(), bytes, None, false).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("non-increasing timestamp at sample 9")
        );
        let partial = validate_samples(&mut bad, bytes, None, true)
            .unwrap()
            .unwrap();
        assert_eq!(partial.samples, 9);
        assert_eq!(bad.len(), 9);
        assert_eq!(partial.last_seconds, 1.0);

        let mut failed = times.clone();
        let partial = validate_samples(&mut failed, bytes, Some("decoder failed".into()), true)
            .unwrap()
            .unwrap();
        assert_eq!(partial.samples, 12);
        assert!(partial.reason.contains("decoder failed"));
        assert!(
            validate_samples(&mut times.clone(), bytes - 1, None, true)
                .unwrap_err()
                .to_string()
                .contains("frame count mismatch")
        );
        let mut invalid = times.clone();
        invalid[0] = f64::NAN;
        assert!(validate_samples(&mut invalid, bytes, None, true).is_err());
    }

    #[test]
    fn malformed_showinfo_retains_timestamp_slot() {
        let input = b"[showinfo] n:0 pts_time:0\nother pts_time:123\n[showinfo] n:1 pts_time:NOPTS\n[showinfo] n:2 pts_time:0.25\n";
        let times = collect_timestamps(&input[..], false, |_, _| {})
            .unwrap()
            .times;
        assert_eq!(times.len(), 3);
        assert!(times[1].is_nan());
        assert_eq!(times[2], 0.25);
    }

    #[test]
    fn timeline_origin_survives_showinfo_counter_reset() {
        let input = b"[showinfo] n:0 pts_time:7.25\n[showinfo] n:1 pts_time:7.5\n[showinfo] n:0 pts_time:9.25\n[showinfo] n:1 pts_time:9.5\n";
        let stream = collect_timestamps(&input[..], true, |_, _| {}).unwrap();
        assert_eq!(stream.times, vec![0.0, 0.25, 2.0, 2.25]);
        assert_eq!(stream.reinitializations, 1);
        let backwards = b"[showinfo] n:0 pts_time:7.25\n[showinfo] n:1 pts_time:7.5\n[showinfo] n:0 pts_time:6.25\n";
        let mut stream = collect_timestamps(&backwards[..], true, |_, _| {}).unwrap();
        assert_eq!(stream.times, vec![0.0, 0.25, -1.0]);
        assert!(validate_samples(&mut stream.times, 3 * GRID_BYTES as u64, None, true).is_err());
    }

    #[test]
    fn decoder_thread_settings_are_bounded_and_isolate_cache_keys() {
        let options = |decoder_threads| DecodeOptions {
            decoder_threads,
            ..Default::default()
        };
        let key = |options: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            options.signature(&mut hash);
            hash.finalize()
        };
        assert_eq!(options(0).effective_decoder_threads(), 1);
        assert_eq!(options(255).effective_decoder_threads(), 8);
        assert_eq!(key(options(0)), key(DecodeOptions::default()));
        assert_ne!(key(options(2)), key(options(1)));
        assert_ne!(key(options(4)), key(options(2)));
        assert_eq!(key(options(255)), key(options(8)));
    }

    #[test]
    fn checkpoint_profile_requires_strict_isolated_software_decoding() {
        let options = DecodeOptions {
            checkpoint_seconds: Some(60),
            ..Default::default()
        };
        assert!(options.validate_checkpoint(true, true, false).is_ok());
        let batched = DecodeOptions {
            checkpoint_batch_windows: Some(4),
            ..options
        };
        assert!(batched.validate_checkpoint(true, true, false).is_ok());
        assert!(
            DecodeOptions {
                checkpoint_seconds: None,
                ..batched
            }
            .validate_checkpoint(true, true, false)
            .is_err()
        );
        assert!(
            DecodeOptions {
                checkpoint_batch_windows: Some(9),
                ..options
            }
            .validate_checkpoint(true, true, false)
            .is_err()
        );
        assert!(options.validate_checkpoint(false, true, false).is_err());
        assert!(options.validate_checkpoint(true, false, false).is_err());
        assert!(options.validate_checkpoint(true, true, true).is_err());
        for invalid in [
            DecodeOptions {
                hardware: HardwareAcceleration::Cuda,
                ..options
            },
            DecodeOptions {
                recover_partial: true,
                ..options
            },
            DecodeOptions {
                checkpoint_seconds: Some(1),
                ..options
            },
            DecodeOptions {
                stream_grids: true,
                ..options
            },
        ] {
            assert!(invalid.validate_checkpoint(true, true, false).is_err());
        }
        let key = |options: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            options.signature(&mut hash);
            hash.finalize()
        };
        let automatic = DecodeOptions {
            checkpoint_auto_min_seconds: Some(120),
            ..batched
        };
        assert!(automatic.validate_checkpoint(true, true, false).is_ok());
        assert!(
            DecodeOptions {
                checkpoint_seconds: None,
                ..automatic
            }
            .validate_checkpoint(true, true, false)
            .is_err()
        );
        let continuous = DecodeOptions {
            checkpoint_continuous: true,
            ..automatic
        };
        assert!(continuous.validate_checkpoint(true, true, false).is_ok());
        assert!(
            DecodeOptions {
                checkpoint_seconds: None,
                ..continuous
            }
            .validate_checkpoint(true, true, false)
            .is_err()
        );
        assert_ne!(key(continuous), key(options));
        assert_eq!(
            key(continuous.without_checkpoints()),
            key(DecodeOptions::default())
        );
        assert_eq!(key(automatic), key(options));
        assert_eq!(
            key(automatic.without_checkpoints()),
            key(DecodeOptions::default())
        );
        assert_eq!(key(options), key(batched));
        for decoder_threads in [2, 4, 8] {
            let threaded = DecodeOptions {
                decoder_threads,
                ..options
            };
            assert!(threaded.validate_checkpoint(true, true, false).is_ok());
            assert_ne!(key(threaded), key(options));
        }
        assert_ne!(key(options), key(DecodeOptions::default()));
        assert_ne!(
            key(options),
            key(DecodeOptions {
                checkpoint_seconds: Some(30),
                ..options
            })
        );
    }

    #[test]
    fn decode_worker_limit_is_bounded_and_does_not_change_fingerprint_identity() {
        let options = |decode_jobs| DecodeOptions {
            decode_jobs,
            ..Default::default()
        };
        let key = |options: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            options.signature(&mut hash);
            hash.finalize()
        };
        assert_eq!(options(None).effective_decode_jobs(20), 20);
        assert_eq!(options(Some(2)).effective_decode_jobs(20), 2);
        assert_eq!(options(Some(16)).effective_decode_jobs(4), 16);
        assert_eq!(options(Some(0)).effective_decode_jobs(4), 1);
        assert_eq!(options(Some(255)).effective_decode_jobs(4), 32);
        assert_eq!(key(options(None)), key(options(Some(4))));
    }

    #[test]
    fn reference_cache_key_unchanged_and_experimental_profiles_distinct() {
        let key = |options: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            hash.update(b"existing identity");
            options.signature(&mut hash);
            hash.finalize()
        };
        let reference = key(DecodeOptions::default());
        assert_eq!(reference, blake3::hash(b"existing identity"));
        assert_eq!(
            reference,
            key(DecodeOptions {
                recover_partial: true,
                ..Default::default()
            })
        );
        let scaled = key(DecodeOptions {
            scale_first: true,
            ..Default::default()
        });
        let hardware = key(DecodeOptions {
            hardware: HardwareAcceleration::D3d11va,
            ..Default::default()
        });
        assert_ne!(reference, scaled);
        assert_ne!(reference, hardware);
        assert_ne!(scaled, hardware);
    }
}
