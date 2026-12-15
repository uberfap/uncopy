//! Experimental durable raw-grid records. These are not completed fingerprints.
//! Each record covers an owned half-open interval and a one-second lookbehind.
use super::*;
use std::fs::{self, File};
use std::io::{BufWriter, Write};

mod assembly;
use assembly::Assembly;
mod continuous;
mod packing;

const MAGIC: &[u8; 8] = b"UNCPRG02";
const PACKED_MAGIC: &[u8; 8] = b"UNCPRG03";
const HEADER_BYTES: usize = 8 + 32 + 4 * 3 + 8 * 3;
const CHECKSUM_BYTES: usize = 32;
pub(super) const MIN_WINDOW: u32 = 5;
pub(super) const MAX_WINDOW: u32 = 120;
const MAX_DURATION: u32 = 6 * 60 * 60;
pub(super) const MAX_BATCH_WINDOWS: u8 = 8;
// Bound retained prepared record payloads, including timestamps and framing.
// A current raw window and its compression scratch are outside this budget.
const MAX_PENDING_BYTES: usize = 16 * 1024 * 1024;

/// A bounded exact CFR timeline derived from integer stream metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Timeline {
    frames: u64,
    frame_ticks: u64,
    time_base: u64,
}

impl Timeline {
    fn new(frames: u64, frame_ticks: u64, time_base: u64) -> io::Result<Self> {
        if frames == 0
            || frame_ticks == 0
            || time_base == 0
            || time_base > u64::from(u32::MAX)
            || frame_ticks > time_base / u64::from(DENSE_HZ)
            || frames
                .checked_mul(frame_ticks)
                .is_none_or(|ticks| ticks > u64::from(MAX_DURATION) * time_base)
        {
            return Err(invalid("unsupported exact CFR timeline"));
        }
        Ok(Self {
            frames,
            frame_ticks,
            time_base,
        })
    }

    fn duration_ticks(self) -> u64 {
        self.frames * self.frame_ticks
    }

    fn duration(self) -> f64 {
        self.duration_ticks() as f64 / self.time_base as f64
    }

    fn end_seconds(self) -> u32 {
        self.duration_ticks().div_ceil(self.time_base) as u32
    }

    fn samples(self, hz: u32) -> u64 {
        (self.frames - 1) * self.frame_ticks * u64::from(hz) / self.time_base + 1
    }

    // First actual frame at or after the exact start of this sampling bucket.
    // The eligibility bound and maximum duration keep all products in u64.
    fn pts(self, bucket: u64, hz: u32) -> u64 {
        (bucket * self.time_base).div_ceil(u64::from(hz) * self.frame_ticks) * self.frame_ticks
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Window {
    start: u32,
    end: u32,
    hz: u32,
    timeline: Timeline,
}

impl Window {
    fn decode_start(self) -> u32 {
        self.start.saturating_sub(1)
    }

    fn count(self) -> usize {
        let hz = u64::from(self.hz);
        ((u64::from(self.end) * hz).min(self.timeline.samples(self.hz))
            - u64::from(self.decode_start()) * hz) as usize
    }

    fn pts(self, index: usize) -> u64 {
        let bucket = u64::from(self.decode_start()) * u64::from(self.hz) + index as u64;
        self.timeline.pts(bucket, self.hz)
    }

    fn overlap(self) -> usize {
        ((self.start - self.decode_start()) * self.hz) as usize
    }

    fn header(self, key: blake3::Hash) -> [u8; HEADER_BYTES] {
        let mut header = [0; HEADER_BYTES];
        header[..8].copy_from_slice(MAGIC);
        header[8..40].copy_from_slice(key.as_bytes());
        header[40..44].copy_from_slice(&self.start.to_le_bytes());
        header[44..48].copy_from_slice(&self.end.to_le_bytes());
        header[48..52].copy_from_slice(&self.hz.to_le_bytes());
        header[52..60].copy_from_slice(&self.timeline.frames.to_le_bytes());
        header[60..68].copy_from_slice(&self.timeline.frame_ticks.to_le_bytes());
        header[68..76].copy_from_slice(&self.timeline.time_base.to_le_bytes());
        header
    }

    fn bytes(self) -> usize {
        HEADER_BYTES + self.count() * (8 + GRID_BYTES) + CHECKSUM_BYTES
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn plan(timeline: Timeline, seconds: u32, hz: u32) -> io::Result<Vec<Window>> {
    if !(MIN_WINDOW..=MAX_WINDOW).contains(&seconds) || ![STANDARD_HZ, DENSE_HZ].contains(&hz) {
        return Err(invalid("unsupported resumable window size or cadence"));
    }
    let duration = timeline.end_seconds();
    let samples = timeline.samples(hz);
    Ok((0..duration)
        .step_by(seconds as usize)
        .filter(|start| u64::from(*start) * u64::from(hz) < samples)
        .map(|start| Window {
            start,
            end: (start + seconds).min(duration),
            hz,
            timeline,
        })
        .collect())
}

struct Record {
    times: Vec<f64>,
    raw: Vec<u8>,
}

impl Record {
    fn validate(&self, window: Window) -> io::Result<()> {
        if self.times.len() != window.count() || self.raw.len() != window.count() * GRID_BYTES {
            return Err(invalid("incomplete raw checkpoint"));
        }
        // FFmpeg showinfo reports pts_time with limited significant digits.
        // The fresh decoder checks exact integer PTS independently. Here
        // reject impossible stored times while preserving the original values.
        for (i, &time) in self.times.iter().enumerate() {
            let expected = window.pts(i) as f64 / window.timeline.time_base as f64;
            let tolerance = if expected >= 10_000.0 {
                0.051
            } else if expected >= 1_000.0 {
                0.0051
            } else if expected >= 100.0 {
                0.00051
            } else {
                0.000_1
            };
            if !time.is_finite()
                || time < 0.0
                || (time - expected).abs() > tolerance
                || (i > 0 && self.times[i - 1] >= time)
            {
                return Err(invalid("invalid raw checkpoint timestamps"));
            }
        }
        Ok(())
    }

    fn matches_overlap(&self, previous: &Self, window: Window) -> bool {
        let n = window.overlap();
        n == 0
            || (previous.times.len() >= n
                && previous.raw.len() >= n * GRID_BYTES
                && self.times[..n] == previous.times[previous.times.len() - n..]
                && self.raw[..n * GRID_BYTES]
                    == previous.raw[previous.raw.len() - n * GRID_BYTES..])
    }

    fn tail(&self, hz: u32) -> Self {
        let n = self.times.len().min(hz as usize);
        Self {
            times: self.times[self.times.len() - n..].to_vec(),
            raw: self.raw[self.raw.len() - n * GRID_BYTES..].to_vec(),
        }
    }

    fn append(
        &self,
        window: Window,
        times: &mut Vec<f64>,
        consume: impl FnOnce(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        self.validate(window)?;
        let n = window.overlap();
        times.extend_from_slice(&self.times[n..]);
        consume(&self.raw[n * GRID_BYTES..])
    }
}

fn checkpoint_path(root: &Path, window: Window) -> PathBuf {
    root.join(format!("{:05}-{:05}.ucrg", window.start, window.end))
}

fn read_record(path: &Path, key: blake3::Hash, window: Window) -> io::Result<Record> {
    Ok(read_sized_record(path, key, window)?.0)
}

fn read_sized_record(path: &Path, key: blake3::Hash, window: Window) -> io::Result<(Record, u64)> {
    let file = File::open(path)?;
    let payload = HEADER_BYTES + window.count() * 8;
    let minimum = payload + CHECKSUM_BYTES + 1;
    let size = file.metadata()?.len();
    if !(minimum as u64..=window.bytes() as u64).contains(&size) {
        return Err(invalid("raw checkpoint length mismatch"));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(window.bytes() as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size
        || bytes[8..HEADER_BYTES] != window.header(key)[8..]
        || blake3::hash(&bytes[..bytes.len() - CHECKSUM_BYTES]).as_bytes()
            != &bytes[bytes.len() - CHECKSUM_BYTES..]
    {
        return Err(invalid("raw checkpoint identity or checksum mismatch"));
    }
    let times = bytes[HEADER_BYTES..payload]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|time| f64::from_le_bytes(*time))
        .collect();
    let data = &bytes[payload..bytes.len() - CHECKSUM_BYTES];
    let raw = if &bytes[..8] == MAGIC && bytes.len() == window.bytes() {
        data.to_vec()
    } else if &bytes[..8] == PACKED_MAGIC {
        packing::unpack(data, window.count())?
    } else {
        return Err(invalid("unsupported raw checkpoint encoding"));
    };
    let record = Record { times, raw };
    record.validate(window)?;
    Ok((record, size))
}

/// A validated, unpublished record. Boxed slices retain only their exact
/// contents instead of the growing Vec capacity of the raw decoder.
struct PreparedRecord {
    times: Box<[f64]>,
    data: Box<[u8]>,
    packed: bool,
}

impl PreparedRecord {
    fn new(window: Window, record: Record) -> io::Result<Self> {
        record.validate(window)?;
        let packed = packing::pack(&record.raw);
        let is_packed = packed.is_some();
        let data = packed.unwrap_or(record.raw).into_boxed_slice();
        Ok(Self {
            times: record.times.into_boxed_slice(),
            data,
            packed: is_packed,
        })
    }

    fn bytes(&self) -> usize {
        HEADER_BYTES + self.times.len() * 8 + self.data.len() + CHECKSUM_BYTES
    }
}

fn publish_record(
    root: &Path,
    key: blake3::Hash,
    window: Window,
    record: &PreparedRecord,
) -> io::Result<u64> {
    let mut header = window.header(key);
    if record.packed {
        header[..8].copy_from_slice(PACKED_MAGIC);
    }
    fs::create_dir_all(root)?;
    let mut temporary = tempfile::NamedTempFile::new_in(root)?;
    let mut digest = blake3::Hasher::new();
    {
        let mut output = BufWriter::with_capacity(256 * 1024, temporary.as_file_mut());
        output.write_all(&header)?;
        digest.update(&header);
        for time in &*record.times {
            let bytes = time.to_le_bytes();
            output.write_all(&bytes)?;
            digest.update(&bytes);
        }
        output.write_all(&record.data)?;
        digest.update(&record.data);
        output.write_all(digest.finalize().as_bytes())?;
        output.flush()?;
    }
    temporary.as_file().sync_all()?;
    let size = temporary.as_file().metadata()?.len();
    temporary
        .persist(checkpoint_path(root, window))
        .map_err(|error| error.error)?;
    Ok(size)
}

/// Deliberately narrow admission gate. Header metadata is not proof of
/// closed GOPs or CFR; every window must also pass integer-PTS and overlap
/// checks. This is a separate experimental sampling profile, not a proof of
/// equivalence to sequential decoding on arbitrary media.
fn eligibility(path: &Path, duration: f64) -> io::Result<Timeline> {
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
                "stream=codec_name,avg_frame_rate,r_frame_rate,start_time,duration,duration_ts,nb_frames,time_base:stream_side_data=side_data_type:format=format_name,start_time,duration",
                "-of",
                "default",
            ])
            .arg(path),
        16 * 1024,
    )?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(invalid("resumable video metadata probe failed"));
    }
    parse_eligibility(&String::from_utf8_lossy(&output.stdout), duration)
        .map_err(|error| io::Error::new(io::ErrorKind::Unsupported, error))
}

fn parse_eligibility(text: &str, duration: f64) -> io::Result<Timeline> {
    let mut section = "";
    let mut stream = BTreeMap::new();
    let mut format = BTreeMap::new();
    let mut stream_count = 0;
    let mut format_count = 0;
    for line in text.lines() {
        match (section, line) {
            ("", "[STREAM]") => {
                stream_count += 1;
                section = "stream";
            }
            ("", "[FORMAT]") => {
                format_count += 1;
                section = "format";
            }
            ("stream", "[/STREAM]") | ("format", "[/FORMAT]") => section = "",
            (_, "") => {}
            _ => {
                let Some((key, value)) = line.split_once('=') else {
                    return Err(invalid("unsupported resumable stream side data"));
                };
                let target = match section {
                    "stream" => &mut stream,
                    "format" => &mut format,
                    _ => return Err(invalid("unexpected resumable metadata")),
                };
                if target.insert(key, value).is_some() {
                    return Err(invalid("duplicate resumable metadata"));
                }
            }
        }
    }
    let field = |key| stream.get(key).copied().unwrap_or("");
    let format_field = |key| format.get(key).copied().unwrap_or("");
    let number = |value: &str| value.parse::<f64>().ok();
    let rate = field("r_frame_rate");
    let (numerator, denominator) = match rate {
        "24/1" => (24_u64, 1_u64),
        "25/1" => (25, 1),
        "30/1" => (30, 1),
        "50/1" => (50, 1),
        "60/1" => (60, 1),
        "24000/1001" => (24_000, 1_001),
        "30000/1001" => (30_000, 1_001),
        "60000/1001" => (60_000, 1_001),
        _ => return Err(invalid("unsupported resumable CFR frame rate")),
    };
    let time_base = field("time_base")
        .strip_prefix("1/")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0 && *value <= u64::from(u32::MAX))
        .ok_or_else(|| invalid("unsupported resumable stream timebase"))?;
    let tick_numerator = time_base * denominator;
    if !tick_numerator.is_multiple_of(numerator) {
        return Err(invalid(
            "frame period is not an integer number of stream ticks",
        ));
    }
    let frames = field("nb_frames")
        .parse::<u64>()
        .map_err(|_| invalid("missing exact video frame count"))?;
    let timeline = Timeline::new(frames, tick_numerator / numerator, time_base)?;
    if !section.is_empty()
        || stream_count != 1
        || format_count != 1
        || stream.len() != 8
        || format.len() != 3
        || field("codec_name") != "h264"
        || field("avg_frame_rate") != rate
        || number(field("start_time")) != Some(0.0)
        || field("duration_ts").parse::<u64>().ok() != Some(timeline.duration_ticks())
        || !number(field("duration"))
            .is_some_and(|value| (value - timeline.duration()).abs() <= 0.000_001)
        || format_field("format_name") != "mov,mp4,m4a,3gp,3g2,mj2"
        || number(format_field("start_time")) != Some(0.0)
        || number(format_field("duration")) != Some(duration)
        || !duration.is_finite()
        || (duration - timeline.duration()).abs() > 0.002
    {
        return Err(invalid(
            "resumable profile requires consistent zero-origin CFR H.264 MP4/MOV without stream side data",
        ));
    }
    Ok(timeline)
}

fn token<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    line.split_once(label)?.1.split_whitespace().next()
}

/// Shared exact integer PTS validation for both independent and continuous
/// decoder transports. An incomplete diagnostic line is never accepted.
struct WindowTimes {
    window: Window,
    configured: bool,
    times: Vec<f64>,
}

impl WindowTimes {
    fn new(window: Window) -> Self {
        Self {
            window,
            configured: false,
            times: Vec::with_capacity(window.count()),
        }
    }

    fn accept(&mut self, line: &[u8]) -> io::Result<()> {
        if line.len() > 64 * 1024 {
            return Err(invalid("resumable diagnostic line exceeds limit"));
        }
        let line = String::from_utf8_lossy(line);
        if !line.contains("showinfo") {
            return Ok(());
        }
        if let Some((_, rest)) = line.split_once("config in time_base: ") {
            let expected = format!("1/{},", self.window.timeline.time_base);
            if self.configured || !rest.starts_with(&expected) {
                return Err(invalid(
                    "resumable filter reinitialization or timebase mismatch",
                ));
            }
            self.configured = true;
        }
        if !line.contains(" n:") {
            return Ok(());
        }
        let index = token(&line, " n:").and_then(|value| value.parse::<usize>().ok());
        let pts = token(&line, " pts:").and_then(|value| value.parse::<u64>().ok());
        let time = token(&line, "pts_time:").and_then(|value| value.parse::<f64>().ok());
        let expected = self.window.pts(self.times.len());
        if !self.configured
            || index != Some(self.times.len())
            || pts != Some(expected)
            || self.times.len() >= self.window.count()
            || time.is_none()
        {
            return Err(invalid(
                "resumable window has missing or displaced integer PTS",
            ));
        }
        self.times.push(time.unwrap());
        Ok(())
    }

    fn finish(self) -> io::Result<Vec<f64>> {
        if self.times.len() != self.window.count() {
            return Err(invalid(
                "resumable window ended before all expected samples",
            ));
        }
        Ok(self.times)
    }
}

fn collect_window_times(mut input: impl std::io::BufRead, window: Window) -> io::Result<Vec<f64>> {
    use std::io::BufRead;
    let mut validator = WindowTimes::new(window);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        // Bound each diagnostic line even when metadata is malformed.
        if (&mut input)
            .take(64 * 1024 + 1)
            .read_until(b'\n', &mut buffer)?
            == 0
        {
            break;
        }
        validator.accept(&buffer)?;
    }
    validator.finish()
}

fn window_command(path: &Path, window: Window, decoder_threads: u8) -> Command {
    let filter = format!(
        r"trim=start={}:end={},select=isnan(prev_selected_t)+gt(floor(t*{})\,floor(prev_selected_t*{})),format=rgb24,scale=64:64:flags=area,showinfo=checksum=0",
        window.decode_start(),
        window.end,
        window.hz,
        window.hz
    );
    let mut command = Command::new("ffmpeg");
    command
        .args([
            "-hide_banner",
            "-nostdin",
            "-nostats",
            "-v",
            "info",
            "-xerror",
            "-filter_threads",
            "1",
            "-threads",
            &decoder_threads.to_string(),
            "-copyts",
            "-ss",
            &window.decode_start().to_string(),
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(path)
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
        .stdin(Stdio::null());
    command
}

fn decode_window(
    path: &Path,
    window: Window,
    context: &DecodeContext<'_, '_>,
) -> io::Result<Record> {
    let spool = tempfile::tempfile()?;
    let _timer = context.stage.decoder_timer();
    let mut child = window_command(path, window, context.options.effective_decoder_threads())
        .stdout(Stdio::from(spool.try_clone()?))
        .stderr(Stdio::piped())
        .spawn()?;
    let bytes = (window.count() * GRID_BYTES) as u64;
    let stderr = child.stderr.take().unwrap();
    let (status, times) = std::thread::scope(|scope| {
        let reader = scope.spawn(|| collect_window_times(BufReader::new(stderr), window));
        let status = crate::media_process::wait_with_idle(
            &mut child,
            crate::media_process::DECODE_IDLE,
            || {
                let len = spool.metadata()?.len();
                if len > bytes {
                    return Err(invalid("resumable window output exceeds expected size"));
                }
                Ok(len)
            },
        );
        let times = reader
            .join()
            .map_err(|_| invalid("resumable timestamp reader stopped"))?;
        Ok::<_, io::Error>((status?, times?))
    })?;
    if !status.success() {
        return Err(invalid("resumable FFmpeg window failed"));
    }
    let raw = crate::media_process::read_bounded(spool, bytes as usize)?;
    context.stage.record_spool(raw.len() as u64);
    let record = Record { times, raw };
    record.validate(window)?;
    Ok(record)
}

/// Replay an explicitly experimental plan. Only complete records are retained.
/// The caller binds the key to strict source identity, profile and tool versions.
pub(super) struct CheckpointPlan {
    pub root: PathBuf,
    pub key: blake3::Hash,
    pub windows: Vec<Window>,
}

impl CheckpointPlan {
    pub(super) fn new(
        root: PathBuf,
        key: blake3::Hash,
        path: &Path,
        duration: f64,
        seconds: u32,
        hz: u32,
        stats: &mut FingerprintCacheStats,
    ) -> io::Result<Self> {
        stats.duration_probes += 1;
        let timeline = eligibility(path, duration)?;
        Ok(Self {
            root,
            key,
            windows: plan(timeline, seconds, hz)?,
        })
    }
}

/// Pending windows are prepared losslessly in memory before verification.
/// No reusable record can be published until a full-source hash succeeds.
#[derive(Default)]
struct PendingBatch {
    windows: Vec<(Window, PreparedRecord)>,
    bytes: usize,
}

impl PendingBatch {
    fn would_exceed(&self, record: &PreparedRecord) -> bool {
        self.bytes + record.bytes() > MAX_PENDING_BYTES
    }

    fn push(&mut self, window: Window, record: PreparedRecord) -> io::Result<()> {
        if self.would_exceed(&record) {
            return Err(invalid("prepared checkpoint batch exceeds memory bound"));
        }
        self.bytes += record.bytes();
        self.windows.push((window, record));
        Ok(())
    }

    fn enqueue(
        &mut self,
        window: Window,
        record: Record,
        batch_limit: usize,
        plan: &CheckpointPlan,
        stats: &mut FingerprintCacheStats,
        check_source: &mut impl FnMut(&mut FingerprintCacheStats) -> io::Result<()>,
    ) -> io::Result<()> {
        let prepared = PreparedRecord::new(window, record)?;
        if self.would_exceed(&prepared) {
            self.flush(plan, stats, check_source)?;
        }
        self.push(window, prepared)?;
        if self.windows.len() >= batch_limit {
            self.flush(plan, stats, check_source)?;
        }
        Ok(())
    }

    fn flush(
        &mut self,
        plan: &CheckpointPlan,
        stats: &mut FingerprintCacheStats,
        check_source: &mut impl FnMut(&mut FingerprintCacheStats) -> io::Result<()>,
    ) -> io::Result<()> {
        if self.windows.is_empty() {
            return Ok(());
        }
        check_source(stats)?;
        stats.segment_verification_batches += 1;
        for (window, record) in self.windows.drain(..) {
            let written = publish_record(&plan.root, plan.key, window, &record)?;
            stats.segment_writes += 1;
            stats.segment_bytes = stats.segment_bytes.saturating_add(written);
            stats.segment_unpacked_bytes = stats
                .segment_unpacked_bytes
                .saturating_add(window.bytes() as u64);
        }
        self.bytes = 0;
        Ok(())
    }
}

pub(super) fn decode(
    path: &Path,
    duration: f64,
    plan: &CheckpointPlan,
    stats: &mut FingerprintCacheStats,
    context: &DecodeContext<'_, '_>,
    identity: ContentIdentity,
    mut check_source: impl FnMut(&mut FingerprintCacheStats) -> io::Result<()>,
) -> io::Result<Decoded> {
    if context.options.checkpoint_continuous {
        return continuous::decode(path, duration, plan, stats, context, identity, check_source);
    }
    let root = &plan.root;
    let key = plan.key;
    let windows = &plan.windows;
    let batch_limit = usize::from(context.options.checkpoint_batch_windows.unwrap_or(1));
    check_source(stats)?;
    let mut assembly = Assembly::new();
    let mut times = Vec::new();
    let mut previous = None;
    let mut pending = PendingBatch::default();
    context.stage.video_coverage(path, duration, 0.0);
    for &window in windows {
        identity.check(path)?;
        let (current, fresh) = match read_record(&checkpoint_path(root, window), key, window) {
            Ok(record) => {
                stats.segment_hits += 1;
                (record, false)
            }
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    stats.warnings.push(ScanIssue {
                        path: checkpoint_path(root, window),
                        error,
                    });
                }
                stats.segment_decodes += 1;
                context.stage.video_attempt(path, duration);
                let record = decode_window(path, window, context)?;
                identity.check(path)?;
                context.stage.video_progress(
                    path,
                    duration,
                    window.count() as f64 / f64::from(window.hz),
                    window.count(),
                );
                (record, true)
            }
        };
        if let Some(previous) = &previous
            && !current.matches_overlap(previous, window)
        {
            return Err(invalid(
                "resumable window overlap differs from previous window",
            ));
        }
        assembly.push(&current, window, &mut times, context.stage)?;
        // Coverage counts owned samples once, even when restored. Actual
        // decoder work (including overlap) is recorded independently.
        context
            .stage
            .video_coverage(path, duration, times.len() as f64 / f64::from(window.hz));
        // Only a one-second tail is needed for the next overlap; do not
        // retain an extra full record while accumulating pending windows.
        previous = Some(current.tail(window.hz));
        if fresh {
            pending.enqueue(window, current, batch_limit, plan, stats, &mut check_source)?;
        }
    }
    let expected = windows[0].timeline.samples(windows[0].hz) as usize;
    if times.len() != expected {
        return Err(invalid("resumable assembly is incomplete"));
    }
    assembly.validate(&mut times)?;
    pending.flush(plan, stats, &mut check_source)?;
    assembly.finish(path, duration, plan, stats, context.stage)
}

pub(super) fn cleanup(root: &Path, windows: &[Window]) {
    // Do not recursively delete a user-provided directory. Concurrent readers
    // may lose a checkpoint but can recompute it; completed fingerprints remain.
    for &window in windows {
        let _ = fs::remove_file(checkpoint_path(root, window));
    }
    let _ = fs::remove_dir(root);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfr24(seconds: u64) -> Timeline {
        Timeline::new(seconds * 24, 1, 24).unwrap()
    }

    fn record(window: Window) -> Record {
        let samples = window.count();
        let times = (0..samples)
            .map(|i| window.pts(i) as f64 / window.timeline.time_base as f64)
            .collect();
        let raw = (0..samples)
            .flat_map(|i| {
                let value = (window.decode_start() as usize * window.hz as usize + i) as u8;
                std::iter::repeat_n(value, GRID_BYTES)
            })
            .collect();
        Record { times, raw }
    }

    #[test]
    fn header_gate_refuses_unknown_timing_and_side_data() {
        let header = "[STREAM]\ncodec_name=h264\nr_frame_rate=24/1\navg_frame_rate=24/1\ntime_base=1/12288\nstart_time=0.000000\nduration=12.000000\nduration_ts=147456\nnb_frames=288\n[/STREAM]\n[FORMAT]\nformat_name=mov,mp4,m4a,3gp,3g2,mj2\nstart_time=0.000000\nduration=12.000000\n[/FORMAT]\n";
        assert_eq!(
            parse_eligibility(header, 12.0).unwrap(),
            Timeline::new(288, 512, 12288).unwrap()
        );
        for (old, new) in [
            ("codec_name=h264", "codec_name=hevc"),
            ("avg_frame_rate=24/1", "avg_frame_rate=25/1"),
            ("start_time=0.000000", "start_time=1.000000"),
            ("nb_frames=288", "nb_frames=287"),
            ("duration_ts=147456", "duration_ts=147455"),
            (
                "[/STREAM]",
                "[SIDE_DATA]\nside_data_type=Display Matrix\n[/SIDE_DATA]\n[/STREAM]",
            ),
            ("time_base=1/12288", "time_base=1/1000"),
        ] {
            assert!(parse_eligibility(&header.replace(old, new), 12.0).is_err());
        }
    }

    #[test]
    fn exact_integer_pts_reject_displacement_and_reinitialization() {
        let window = Window {
            start: 0,
            end: 1,
            hz: 4,
            timeline: cfr24(1),
        };
        let mut lines = String::from("[showinfo] config in time_base: 1/24, frame_rate: 24/1\n");
        for i in 0..4 {
            lines.push_str(&format!(
                "[showinfo] n: {i} pts: {} pts_time: {}\n",
                i * 6,
                f64::from(i) / 4.0
            ));
        }
        let parse = |text: &str| collect_window_times(text.as_bytes(), window);
        assert_eq!(parse(&lines).unwrap(), [0.0, 0.25, 0.5, 0.75]);
        assert!(parse(&lines.replace("pts: 6 ", "pts: 7 ")).is_err());
        assert!(parse(&lines.replace("n: 2", "n: 0")).is_err());
        assert!(parse(&lines.replace("1/24,", "1/48,")).is_err());
        assert!(parse(&format!("{lines}{lines}")).is_err());
    }

    #[test]
    fn exact_window_ownership_and_bounds() {
        let windows = plan(cfr24(13), 5, 8).unwrap();
        assert_eq!(windows.len(), 3);
        assert_eq!(
            windows
                .iter()
                .map(|w| w.count() - w.overlap())
                .sum::<usize>(),
            104
        );
        assert_eq!(windows[1].decode_start(), 4);
        assert_eq!(windows[2].end, 13);
        assert!(plan(cfr24(12), 0, 8).is_err());
        assert!(Timeline::new(22_000 * 24, 1, 24).is_err());
        let fractional = Timeline::new(174, 1001, 24000).unwrap();
        let windows = plan(fractional, 5, 8).unwrap();
        assert_eq!(fractional.samples(8), 58);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[1].count() - windows[1].overlap(), 18);
    }

    #[test]
    fn replay_rejects_missing_damaged_or_validly_replaced_records() {
        let temp = tempfile::tempdir().unwrap();
        let plan = CheckpointPlan {
            root: temp.path().to_owned(),
            key: blake3::hash(b"source"),
            windows: plan(cfr24(7), 5, 8).unwrap(),
        };
        let stage = Stage::new("replay", 1, None);
        let padded = |window| {
            let mut r = record(window);
            for grid in r.raw.as_chunks_mut::<GRID_BYTES>().0 {
                grid.fill(160);
                grid[..64 * 8 * 3].fill(0);
                grid[64 * 56 * 3..].fill(0);
            }
            r
        };
        let publish = |window, r| {
            let prepared = PreparedRecord::new(window, r).unwrap();
            publish_record(&plan.root, plan.key, window, &prepared).unwrap()
        };
        let build = || {
            let mut assembly = Assembly::new();
            let mut times = Vec::new();
            for &window in &plan.windows {
                assembly
                    .push(&padded(window), window, &mut times, &stage)
                    .unwrap();
            }
            assembly.validate(&mut times).unwrap();
            assembly
        };
        let finish = |assembly: Assembly| {
            assembly.finish(
                Path::new("test"),
                7.,
                &plan,
                &mut Default::default(),
                &stage,
            )
        };
        let last = plan.windows[1];
        publish(plan.windows[0], padded(plan.windows[0]));
        assert!(finish(build()).is_err());
        fs::write(checkpoint_path(&plan.root, last), b"bad").unwrap();
        assert!(finish(build()).is_err());
        for change in 0..3 {
            let assembly = build();
            let mut other = padded(last);
            match change {
                0 => other.raw[0] ^= 1, // lookbehind
                1 => other.raw[last.overlap() * GRID_BYTES] ^= 1,
                _ => other.times[last.overlap()] += 0.00001, // within CFR tolerance
            }
            publish(last, other);
            assert!(
                finish(assembly)
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("changed")
            );
        }
        publish(last, padded(last));
        let result = finish(build()).unwrap();
        assert_eq!(result.clips.len(), 2);
        assert_eq!(result.clips[1].region.y, 8);
        assert_eq!(result.clips[1].samples.len(), 56);
        assert!(
            result.clips[1]
                .samples
                .iter()
                .all(|s| s.frame == [160; BYTES])
        );
        assert_eq!(stage.spool_bytes(), 0);
    }

    #[test]
    fn late_border_exclusion_needs_no_spool_or_record_reads() {
        let plan = CheckpointPlan {
            root: PathBuf::new(),
            key: blake3::hash(b"late"),
            windows: plan(cfr24(9), 5, 8).unwrap(),
        };
        let stage = Stage::new("fixture", 1, None);
        let mut assembly = Assembly::new();
        let mut times = Vec::new();
        for &window in &plan.windows {
            let mut r = record(window);
            for grid in r.raw.as_chunks_mut::<GRID_BYTES>().0 {
                grid.fill(255);
                grid[..64 * 8 * 3].fill(0);
                grid[64 * 56 * 3..].fill(0);
            }
            if window.start > 0 {
                r.raw[window.overlap() * GRID_BYTES..].fill(42);
            }
            assembly.push(&r, window, &mut times, &stage).unwrap();
        }
        let mut stats = FingerprintCacheStats::default();
        let decoded = assembly
            .finish(Path::new("test"), 9., &plan, &mut stats, &stage)
            .unwrap();
        assert_eq!(stats.segment_replay_bytes, 0);
        assert_eq!(stage.spool_bytes(), 0);
        assert_eq!(decoded.clips.len(), 1);
        let samples = &decoded.clips[0].samples;
        assert_eq!(samples.len(), 72);
        assert_eq!(samples[39].frame[0], 0);
        assert_eq!(samples[40].frame, [42; BYTES]);
    }

    #[test]
    fn binary_checkpoint_roundtrip_and_corruption() {
        let root = tempfile::tempdir().unwrap();
        let key = blake3::hash(b"source profile cadence");
        let window = plan(cfr24(12), 5, 8).unwrap()[0];
        let expected = record(window);
        let prepared = PreparedRecord::new(window, record(window)).unwrap();
        let size = publish_record(root.path(), key, window, &prepared).unwrap();
        let path = checkpoint_path(root.path(), window);
        assert!(size < window.bytes() as u64);
        assert_eq!(fs::metadata(&path).unwrap().len(), size);
        assert_eq!(&fs::read(&path).unwrap()[..8], PACKED_MAGIC);
        let got = read_record(&path, key, window).unwrap();
        assert_eq!(expected.times, got.times);
        assert_eq!(expected.raw, got.raw);
        assert!(read_record(&path, blake3::hash(b"other"), window).is_err());
        let mut bytes = fs::read(&path).unwrap();
        bytes[HEADER_BYTES + 100] ^= 1;
        fs::write(&path, &bytes).unwrap();
        assert!(read_record(&path, key, window).is_err());
        fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        assert!(read_record(&path, key, window).is_err());
    }

    #[test]
    fn legacy_raw_record_and_incompressible_fallback_are_readable() {
        let root = tempfile::tempdir().unwrap();
        let key = blake3::hash(b"source profile cadence");
        let window = plan(cfr24(12), 5, 8).unwrap()[0];
        let mut expected = record(window);
        // Construct the legacy v2 format independently of the new writer.
        let mut bytes = window.header(key).to_vec();
        for time in &expected.times {
            bytes.extend_from_slice(&time.to_le_bytes());
        }
        bytes.extend_from_slice(&expected.raw);
        bytes.extend_from_slice(blake3::hash(&bytes).as_bytes());
        let path = checkpoint_path(root.path(), window);
        fs::write(&path, &bytes).unwrap();
        assert_eq!(read_record(&path, key, window).unwrap().raw, expected.raw);

        let mut state = 0x1234_5678_u32;
        for value in &mut expected.raw {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *value = state as u8;
        }
        let prepared = PreparedRecord::new(
            window,
            Record {
                times: expected.times.clone(),
                raw: expected.raw.clone(),
            },
        )
        .unwrap();
        let size = publish_record(root.path(), key, window, &prepared).unwrap();
        assert_eq!(size, window.bytes() as u64);
        assert_eq!(&fs::read(&path).unwrap()[..8], MAGIC);
        let got = read_record(&path, key, window).unwrap();
        assert_eq!(got.times, expected.times);
        assert_eq!(got.raw, expected.raw);
    }

    #[test]
    fn pending_batch_publishes_only_after_full_source_verification() {
        let root = tempfile::tempdir().unwrap();
        let key = blake3::hash(b"strict source");
        let plan = CheckpointPlan {
            root: root.path().join("records"),
            key,
            windows: plan(cfr24(12), 5, 8).unwrap(),
        };
        let mut pending = PendingBatch::default();
        for &window in &plan.windows[..2] {
            pending
                .push(window, PreparedRecord::new(window, record(window)).unwrap())
                .unwrap();
        }
        let mut stats = FingerprintCacheStats::default();
        assert!(
            pending
                .flush(&plan, &mut stats, &mut |_| Err(invalid("source changed")))
                .is_err()
        );
        assert!(!plan.root.exists());
        assert_eq!(stats.segment_writes, 0);
        assert_eq!(stats.segment_verification_batches, 0);
        let mut checks = 0;
        pending
            .flush(&plan, &mut stats, &mut |_| {
                checks += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(checks, 1);
        assert_eq!(stats.segment_writes, 2);
        assert_eq!(stats.segment_verification_batches, 1);
        assert!(pending.windows.is_empty());
        assert_eq!(pending.bytes, 0);
        for &window in &plan.windows[..2] {
            let got = read_record(&checkpoint_path(&plan.root, window), key, window).unwrap();
            assert_eq!(got.raw, record(window).raw);
        }
        assert!(stats.segment_bytes < stats.segment_unpacked_bytes);
    }

    #[test]
    fn pending_batch_cap_uses_prepared_bytes_not_raw_size() {
        let windows = plan(cfr24(360), 120, 8).unwrap();
        let root = tempfile::tempdir().unwrap();
        let plan = CheckpointPlan {
            root: root.path().join("records"),
            key: blake3::hash(b"large compressible source"),
            windows,
        };
        let mut pending = PendingBatch::default();
        let mut stats = FingerprintCacheStats::default();
        let mut checks = 0;
        assert!(plan.windows[0].bytes() + plan.windows[1].bytes() > MAX_PENDING_BYTES);
        for &window in &plan.windows {
            pending
                .enqueue(window, record(window), 4, &plan, &mut stats, &mut |_| {
                    checks += 1;
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(pending.windows.len(), 3);
        assert!(pending.windows.iter().all(|(_, record)| record.packed));
        assert!(pending.bytes <= MAX_PENDING_BYTES);
        assert_eq!(checks, 0);
        assert!(!plan.root.exists());
        pending
            .flush(&plan, &mut stats, &mut |_| {
                checks += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(checks, 1);
        assert_eq!(stats.segment_verification_batches, 1);
        assert_eq!(stats.segment_writes, 3);
        for &window in &plan.windows {
            let restored =
                read_record(&checkpoint_path(&plan.root, window), plan.key, window).unwrap();
            assert_eq!(restored.raw, record(window).raw);
        }
    }

    #[test]
    fn incompressible_prepared_records_still_obey_pending_bound() {
        let windows = plan(cfr24(360), 120, 8).unwrap();
        let prepare = |window: Window| {
            let mut raw = record(window);
            let mut state = 0x1234_5678_u32;
            for value in &mut raw.raw {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                *value = state as u8;
            }
            PreparedRecord::new(window, raw).unwrap()
        };
        let mut pending = PendingBatch::default();
        let first = prepare(windows[0]);
        assert!(!first.packed);
        assert_eq!(first.bytes(), windows[0].bytes());
        pending.push(windows[0], first).unwrap();
        let second = prepare(windows[1]);
        assert!(!second.packed);
        assert!(pending.would_exceed(&second));
        assert!(pending.push(windows[1], second).is_err());
        assert_eq!(pending.windows.len(), 1);
    }

    #[test]
    fn overlap_and_assembly_preserve_exact_global_grids() {
        let windows = plan(cfr24(13), 5, 8).unwrap();
        let mut times = Vec::new();
        let mut raw = Vec::new();
        let mut previous = None;
        for &window in &windows {
            let current = record(window);
            if let Some(previous) = &previous {
                assert!(current.matches_overlap(previous, window));
            }
            current
                .append(window, &mut times, |bytes| raw.write_all(bytes))
                .unwrap();
            previous = Some(current);
        }
        let expected = record(Window {
            start: 0,
            end: 13,
            hz: 8,
            timeline: cfr24(13),
        });
        assert_eq!(times, expected.times);
        assert_eq!(raw, expected.raw);
        let mut altered = record(windows[1]);
        altered.raw[0] ^= 1;
        assert!(!altered.matches_overlap(&record(windows[0]), windows[1]));
        altered.times[0] += 0.01;
        assert!(altered.validate(windows[1]).is_err());
    }
}
