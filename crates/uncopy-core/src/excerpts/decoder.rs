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
            Self::CudaFallback => "cuda-fallback",
            Self::CudaThumbnail => "cuda-thumbnail",
            Self::CudaThumbnailSelected => "cuda-thumbnail-selected",
            Self::Vaapi => "vaapi",
        }
    }

    fn argument(self) -> &'static str {
        match self {
            Self::CudaFallback => Self::Cuda.profile(),
            Self::Software => "none",
            _ => self.profile(),
        }
    }
}

/// A requested decoder profile and its independent worker ceiling.
/// This is configuration, not proof that a hardware device was used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeLane {
    pub hardware: HardwareAcceleration,
    pub jobs: usize,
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
    /// Additional software workers in the experimental CUDA lane plan.
    pub software_decode_jobs: u8,
    /// Additional Intel Quick Sync workers in the experimental CUDA lane plan.
    pub qsv_decode_jobs: u8,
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
            software_decode_jobs: 0,
            qsv_decode_jobs: 0,
        }
    }
}

impl DecodeOptions {
    pub fn effective_decoder_threads(self) -> u8 {
        self.decoder_threads.clamp(1, 8)
    }

    /// Configured worker ceiling, not the number of active decoder processes.
    pub fn effective_decode_jobs(self, scan_jobs: usize) -> usize {
        self.decode_jobs.map_or(scan_jobs, usize::from).clamp(1, 32)
    }

    /// Validate explicit heterogeneous budgets. The combined ceiling is 32.
    /// Automatic device selection and CUDA software fallback are not admitted
    /// into a mixed plan: those could cross the requested resource boundaries.
    pub fn decode_lanes(self, scan_jobs: usize) -> Result<Vec<DecodeLane>, &'static str> {
        let primary = DecodeLane {
            hardware: self.hardware,
            jobs: self.effective_decode_jobs(scan_jobs),
        };
        let mut lanes = vec![primary];
        if self.software_decode_jobs == 0 && self.qsv_decode_jobs == 0 {
            return Ok(lanes);
        }
        if !matches!(
            self.hardware,
            HardwareAcceleration::Cuda
                | HardwareAcceleration::CudaThumbnail
                | HardwareAcceleration::CudaThumbnailSelected
        ) {
            return Err("mixed decode lanes require an explicit CUDA primary without fallback");
        }
        if primary.jobs + usize::from(self.software_decode_jobs) + usize::from(self.qsv_decode_jobs)
            > 32
        {
            return Err("combined decode lane worker limit must not exceed 32");
        }
        for (hardware, jobs) in [
            (HardwareAcceleration::Software, self.software_decode_jobs),
            (HardwareAcceleration::Qsv, self.qsv_decode_jobs),
        ] {
            if jobs > 0 {
                lanes.push(DecodeLane {
                    hardware,
                    jobs: usize::from(jobs),
                });
            }
        }
        Ok(lanes)
    }

    pub(super) fn for_lane(self, lane: DecodeLane) -> Self {
        Self {
            hardware: lane.hardware,
            decode_jobs: Some(lane.jobs as u8),
            software_decode_jobs: 0,
            qsv_decode_jobs: 0,
            ..self
        }
    }

    pub(super) fn signature(self, hash: &mut blake3::Hasher) {
        // Preserve the reference software cache namespace.
        if self.scale_first || self.hardware != HardwareAcceleration::Software {
            hash.update(b"uncopy-decode-profile-v1");
            hash.update(&[u8::from(self.scale_first)]);
            hash.update(self.hardware.argument().as_bytes());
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
            HardwareAcceleration::CudaThumbnail | HardwareAcceleration::CudaThumbnailSelected => {
                command.args(["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]);
            }
            other => {
                command.args(["-hwaccel", other.argument()]);
            }
        }
    }

    pub(super) fn filter(self, hz: u32, preserve_timeline: bool) -> String {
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
                r"{prefix}select=isnan(prev_selected_t)+not(eq(floor(t*{hz})\,floor(prev_selected_t*{hz}))),{scale},showinfo=checksum=0"
            )
        } else {
            format!(
                r"{prefix}setpts=PTS-STARTPTS,select=isnan(prev_selected_t)+gt(floor(t*{hz})\,floor(prev_selected_t*{hz})),{scale},showinfo=checksum=0"
            )
        }
    }
}

pub(super) struct DecodeContext<'a, 'b> {
    pub options: DecodeOptions,
    pub stage: &'a Stage<'b>,
}

pub(super) const SURFACE_ERROR: &str = "No decoder surfaces left";

pub(super) struct TimestampStream {
    pub times: Vec<f64>,
    pub diagnostics: String,
    pub surface_exhausted: bool,
    pub reinitializations: usize,
}

/// Drain stderr while FFmpeg is running. Keep exact sampled timestamps,
/// but only a bounded diagnostic tail instead of all showinfo lines.
pub(super) fn collect_timestamps(
    mut input: impl BufRead,
    preserve_timeline: bool,
    mut progress: impl FnMut(f64, usize),
) -> io::Result<TimestampStream> {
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
        if line.contains("showinfo") && line.contains(" n:") {
            // Keep a slot for every sampled frame, including a malformed
            // timestamp. Silently dropping a slot would shift RGB alignment.
            let number = line
                .split_once(" n:")
                .and_then(|(_, tail)| tail.split_whitespace().next())
                .and_then(|value| value.parse::<usize>().ok());
            if number == Some(0) && previous_number.is_some() {
                reinitializations += 1;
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
    fn mixed_lane_plan_requires_explicit_profiles_and_bounded_workers() {
        let options = DecodeOptions {
            hardware: HardwareAcceleration::Cuda,
            decode_jobs: Some(4),
            software_decode_jobs: 3,
            qsv_decode_jobs: 2,
            ..Default::default()
        };
        let lanes = options.decode_lanes(20).unwrap();
        assert_eq!(lanes.iter().map(|lane| lane.jobs).sum::<usize>(), 9);
        assert_eq!(lanes[1].hardware, HardwareAcceleration::Software);
        assert_eq!(lanes[2].hardware, HardwareAcceleration::Qsv);
        for hardware in [
            HardwareAcceleration::Software,
            HardwareAcceleration::Auto,
            HardwareAcceleration::CudaFallback,
            HardwareAcceleration::Qsv,
        ] {
            assert!(
                DecodeOptions {
                    hardware,
                    ..options
                }
                .decode_lanes(20)
                .is_err()
            );
        }
        assert!(
            DecodeOptions {
                software_decode_jobs: 32,
                ..options
            }
            .decode_lanes(20)
            .is_err()
        );
        let key = |options: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            options.signature(&mut hash);
            hash.finalize()
        };
        assert_eq!(
            key(options.for_lane(lanes[1])),
            key(DecodeOptions::default())
        );
        assert_ne!(
            key(options.for_lane(lanes[0])),
            key(options.for_lane(lanes[1]))
        );
        assert_ne!(
            key(options.for_lane(lanes[1])),
            key(options.for_lane(lanes[2]))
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
