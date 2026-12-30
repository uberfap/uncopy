//! Typed scan invocation and bounded worker supervision. This is not yet a
//! Tauri command: native input selection and durable job history are the next
//! layer. Never construct commands from paths embedded in a report.
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const PROGRESS_PREFIX: &[u8] = b"uncopy-progress-v1 ";
const MAX_LINE: usize = 4096;
const MAX_LOG_LINE: usize = 1024;
const MAX_LOG_LINES: usize = 64;
const MAX_INPUTS: usize = 128;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sampling {
    #[default]
    Adaptive,
    Standard,
    Dense,
    Micro,
}

impl Sampling {
    fn arg(self) -> &'static str {
        match self {
            Self::Adaptive => "adaptive",
            Self::Standard => "standard",
            Self::Dense => "dense",
            Self::Micro => "micro",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decoder {
    #[default]
    Software,
    Auto,
    Cuda,
    CudaFallback,
    CudaThumbnail,
    D3d11va,
    Qsv,
    Vaapi,
}

impl Decoder {
    fn arg(self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::Auto => "auto",
            Self::Cuda => "cuda",
            Self::CudaFallback => "cuda-fallback",
            Self::CudaThumbnail => "cuda-thumbnail",
            Self::D3d11va => "d3d11va",
            Self::Qsv => "qsv",
            Self::Vaapi => "vaapi",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScanOptions {
    pub sampling: Sampling,
    pub workers: u8,
    pub decoder: Decoder,
    pub recover_partial: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            sampling: Sampling::Adaptive,
            workers: 4,
            decoder: Decoder::Software,
            recover_partial: false,
        }
    }
}

pub(crate) fn validate_inputs(inputs: &[PathBuf], options: &ScanOptions) -> Result<(), String> {
    if !(1..=32).contains(&options.workers) {
        return Err("Worker count must be between 1 and 32.".into());
    }
    if inputs.is_empty()
        || inputs.len() > MAX_INPUTS
        || inputs
            .iter()
            .any(|p| !p.is_absolute() || p.to_str().is_none() || !(p.is_file() || p.is_dir()))
    {
        return Err(
            "Choose one to 128 existing local files or directories with valid Unicode paths."
                .into(),
        );
    }
    // Reserve room in the durable job record for bounded diagnostics even
    // when the user selects many long paths.
    if serde_json::to_vec(inputs).map_err(|e| e.to_string())?.len() > 128 * 1024 {
        return Err("Selected input paths exceed the scan history size limit.".into());
    }
    Ok(())
}

/// Requested decoder tuning. Persist separately from the original job schema
/// so older app builds can still read job records. Evidence records what ran.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DecodeTuning {
    pub decoder_threads: u8,
    pub stream_grids: bool,
    #[serde(default)]
    pub decode_jobs: Option<u8>,
    #[serde(default)]
    pub resume: bool,
}

impl Default for DecodeTuning {
    fn default() -> Self {
        Self {
            decoder_threads: 1,
            stream_grids: false,
            decode_jobs: None,
            resume: false,
        }
    }
}

impl DecodeTuning {
    pub fn validate(self, options: &ScanOptions, has_cache: bool) -> Result<(), String> {
        if self.resume
            && (!has_cache
                || options.recover_partial
                || self.stream_grids
                || !matches!(options.decoder, Decoder::Software))
        {
            return Err("Resuming requires a strict cache, software decoding, streaming off and partial recovery off.".into());
        }
        if !(1..=8).contains(&self.decoder_threads) {
            return Err("Decoder threads must be between 1 and 8.".into());
        }
        if self
            .decode_jobs
            .is_some_and(|jobs| !(1..=32).contains(&jobs))
        {
            return Err("Decode workers must be between 1 and 32.".into());
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct ScanPlan {
    pub inputs: Vec<PathBuf>,
    pub report: PathBuf,
    pub cache: Option<PathBuf>,
    pub options: ScanOptions,
    pub tuning: DecodeTuning,
}

impl ScanPlan {
    /// The caller must supply a trusted, same-build CLI and a new report path
    /// under the app-owned job directory. This API is not exposed to the WebView.
    pub fn command(&self, executable: &Path) -> Result<Command, String> {
        if !executable.is_absolute() || !executable.is_file() {
            return Err("The trusted scan worker executable is unavailable.".into());
        }
        validate_inputs(&self.inputs, &self.options)?;
        self.tuning.validate(&self.options, self.cache.is_some())?;
        if !self.report.is_absolute()
            || !self.report.parent().is_some_and(Path::is_dir)
            || self.report.try_exists().map_err(|e| e.to_string())?
        {
            return Err("Choose a new report in an existing job directory.".into());
        }
        if self.cache.as_ref().is_some_and(|p| !p.is_absolute()) {
            return Err("The cache directory must be absolute.".into());
        }
        let mut command = Command::new(executable);
        command.current_dir(executable.parent().ok_or("Missing worker directory.")?);
        command
            .args([
                "find-excerpts",
                "--desktop-worker",
                "--progress-json",
                "--summary",
                "--sampling",
                self.options.sampling.arg(),
                "--jobs",
            ])
            .arg(self.options.workers.to_string())
            .args(["--hwaccel", self.options.decoder.arg(), "--json-report"])
            .arg(&self.report);
        if self.tuning.decoder_threads != 1 {
            command
                .arg("--decoder-threads")
                .arg(self.tuning.decoder_threads.to_string());
        }
        if self.tuning.stream_grids {
            command.arg("--stream-grids");
        }
        if let Some(jobs) = self.tuning.decode_jobs {
            command.arg("--decode-jobs").arg(jobs.to_string());
        }
        if self.tuning.resume {
            command.args([
                "--checkpoint-seconds",
                "60",
                "--checkpoint-continuous",
                "--checkpoint-batch-windows",
                "2",
                "--checkpoint-auto-min-seconds",
                "300",
            ]);
        }
        if self.options.recover_partial {
            command.arg("--recover-partial");
        }
        if let Some(cache) = &self.cache {
            // Strict source validation remains the default.
            command.arg("--cache-dir").arg(cache);
        }
        command
            .arg("--")
            .args(&self.inputs)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(command)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressKind {
    Progress,
    StageFinished,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct VideoProgress {
    pub planned_seconds: f64,
    pub resolved_seconds: f64,
    pub work_fraction: f64,
    pub timestamp_rate: f64,
    pub sampled_fps: f64,
    pub complete_files: u64,
    pub partial_files: u64,
    pub failed_files: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Progress {
    pub schema: u32,
    pub kind: ProgressKind,
    pub stage: String,
    pub workers: u8,
    pub completed: u64,
    pub total: u64,
    pub elapsed_seconds: f64,
    pub eta_seconds: Option<f64>,
    pub active_files: u64,
    pub active_queries: u64,
    pub video: Option<VideoProgress>,
}

fn nonnegative(v: f64) -> bool {
    v.is_finite() && v >= 0.0
}

impl Progress {
    pub fn parse(line: &[u8]) -> Option<Self> {
        if line.len() > MAX_LINE {
            return None;
        }
        let p: Self = serde_json::from_slice(line.strip_prefix(PROGRESS_PREFIX)?).ok()?;
        if p.schema != 1
            || p.stage.is_empty()
            || p.stage.len() > 96
            || p.stage.chars().any(char::is_control)
            || !(1..=32).contains(&p.workers)
            || p.completed > p.total
            || !nonnegative(p.elapsed_seconds)
            || !p.eta_seconds.is_none_or(nonnegative)
        {
            return None;
        }
        if let Some(v) = &p.video
            && (!nonnegative(v.planned_seconds)
                || v.planned_seconds == 0.0
                || !nonnegative(v.resolved_seconds)
                || v.resolved_seconds > v.planned_seconds
                || !(0.0..=1.0).contains(&v.work_fraction)
                || !nonnegative(v.timestamp_rate)
                || !nonnegative(v.sampled_fps))
        {
            return None;
        }
        Some(p)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LogLine {
    pub stream: Stream,
    pub text: String,
    pub truncated: bool,
}

/// Private, bounded diagnostics. Only the latest structured stage snapshot
/// is kept in memory; no unbounded list of progress events is accumulated.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ScanOutput {
    pub progress: Option<Progress>,
    pub tail: VecDeque<LogLine>,
    pub discarded_lines: u64,
}

impl ScanOutput {
    pub fn ingest(&mut self, stream: Stream, line: &[u8], truncated: bool) {
        if matches!(stream, Stream::Stderr)
            && !truncated
            && let Some(p) = Progress::parse(line)
        {
            self.progress = Some(p);
            return;
        }
        if line.is_empty() && !truncated {
            return;
        }
        let text = String::from_utf8_lossy(&line[..line.len().min(MAX_LOG_LINE)])
            .chars()
            .map(|c| {
                if c.is_control() && c != '\t' {
                    '�'
                } else {
                    c
                }
            })
            .collect();
        if self.tail.len() == MAX_LOG_LINES {
            self.tail.pop_front();
            self.discarded_lines = self.discarded_lines.saturating_add(1);
        }
        self.tail.push_back(LogLine {
            stream,
            text,
            truncated: truncated || line.len() > MAX_LOG_LINE,
        });
    }
}

/// Read both pipes to EOF without ever allocating a full untrusted line.
/// An oversized line is marked truncated and cannot become a protocol record.
pub fn bounded_lines(mut source: impl Read, mut emit: impl FnMut(&[u8], bool)) -> io::Result<()> {
    let mut buffer = [0; 4096];
    let mut line = Vec::with_capacity(MAX_LINE);
    let mut truncated = false;
    loop {
        let n = match source.read(&mut buffer) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if n == 0 {
            break;
        }
        for &b in &buffer[..n] {
            if b == b'\n' {
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                emit(&line, truncated);
                line.clear();
                truncated = false;
            } else if line.len() < MAX_LINE {
                line.push(b);
            } else {
                truncated = true;
            }
        }
    }
    if !line.is_empty() || truncated {
        emit(&line, truncated);
    }
    Ok(())
}

/// Process status alone does not establish report integrity or completeness.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum WorkerExit {
    Exited { success: bool, code: Option<i32> },
    Canceled,
}

#[cfg(windows)]
#[path = "scan_worker/windows_worker.rs"]
mod windows_worker;
#[cfg(windows)]
pub use windows_worker::run;

#[cfg(not(windows))]
pub fn run(
    _executable: &Path,
    _plan: &ScanPlan,
    _cancel: &std::sync::atomic::AtomicBool,
    _output: &std::sync::Mutex<ScanOutput>,
) -> Result<WorkerExit, String> {
    Err("Contained desktop scanning is currently implemented only on Windows.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress() -> Vec<u8> {
        let mut bytes = PROGRESS_PREFIX.to_vec();
        bytes.extend(
            serde_json::to_vec(&serde_json::json!({
                "schema": 1, "kind": "progress", "stage": "Load/decode fingerprints",
                "workers": 4, "completed": 1, "total": 2, "elapsed_seconds": 5.0,
                "eta_seconds": null, "active_files": 1, "active_queries": 0,
                "video": {
                    "planned_seconds": 100.0, "resolved_seconds": 50.0,
                    "work_fraction": 0.5, "timestamp_rate": 10.0, "sampled_fps": 80.0,
                    "complete_files": 0, "partial_files": 1, "failed_files": 0
                }
            }))
            .unwrap(),
        );
        bytes
    }

    #[test]
    fn progress_is_validated_and_only_stderr_can_update_it() {
        let line = progress();
        let mut output = ScanOutput::default();
        output.ingest(Stream::Stdout, &line, false);
        output.ingest(Stream::Stderr, &line, true);
        assert!(output.progress.is_none());
        output.ingest(Stream::Stderr, &line, false);
        let p = output.progress.as_ref().unwrap();
        assert_eq!(p.kind, ProgressKind::Progress);
        assert_eq!(p.video.as_ref().unwrap().partial_files, 1);
        let mut invalid: serde_json::Value =
            serde_json::from_slice(&line[PROGRESS_PREFIX.len()..]).unwrap();
        invalid["completed"] = 3.into();
        let mut bytes = PROGRESS_PREFIX.to_vec();
        bytes.extend(serde_json::to_vec(&invalid).unwrap());
        assert!(Progress::parse(&bytes).is_none());
        invalid["completed"] = 1.into();
        invalid["schema"] = 2.into();
        let mut bytes = PROGRESS_PREFIX.to_vec();
        bytes.extend(serde_json::to_vec(&invalid).unwrap());
        assert!(Progress::parse(&bytes).is_none());
    }

    #[test]
    fn large_lines_and_log_tail_are_bounded() {
        let bytes = [vec![b'x'; MAX_LINE * 10], b"\r\nnext\nlast".to_vec()].concat();
        let mut lines = Vec::new();
        bounded_lines(&bytes[..], |line, truncated| {
            lines.push((line.to_vec(), truncated));
        })
        .unwrap();
        assert_eq!(lines[0].0.len(), MAX_LINE);
        assert!(lines[0].1);
        assert_eq!(lines[1], (b"next".to_vec(), false));
        assert_eq!(lines[2], (b"last".to_vec(), false));
        let mut output = ScanOutput::default();
        for _ in 0..MAX_LOG_LINES + 20 {
            output.ingest(Stream::Stderr, &lines[0].0, true);
        }
        assert_eq!(output.tail.len(), MAX_LOG_LINES);
        assert_eq!(output.discarded_lines, 20);
        assert!(output.tail.iter().all(|l| l.truncated));
        assert!(output.tail.iter().all(|l| l.text.len() == MAX_LOG_LINE));
    }

    #[test]
    fn scan_plan_passes_literal_paths_and_preserves_strict_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("a space & --flag.mp4");
        std::fs::write(&input, b"fixture").unwrap();
        let report = dir.path().join("report.json");
        let mut plan = ScanPlan {
            inputs: vec![input.clone()],
            report: report.clone(),
            cache: None,
            options: ScanOptions::default(),
            tuning: DecodeTuning::default(),
        };
        let exe = std::env::current_exe().unwrap();
        let command = plan.command(&exe).unwrap();
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args[args.len() - 2], "--");
        assert_eq!(args[args.len() - 1], input.as_os_str());
        assert!(args.contains(&std::ffi::OsStr::new("--progress-json")));
        assert!(args.contains(&std::ffi::OsStr::new("software")));
        assert!(!args.contains(&std::ffi::OsStr::new("--fast-cache")));
        assert!(!args.contains(&std::ffi::OsStr::new("--decoder-threads")));
        assert!(!args.contains(&std::ffi::OsStr::new("--stream-grids")));
        assert!(!args.contains(&std::ffi::OsStr::new("--decode-jobs")));
        assert!(
            !args
                .iter()
                .any(|a| a.to_string_lossy().starts_with("--checkpoint"))
        );
        for jobs in [0, 33] {
            plan.tuning.decode_jobs = Some(jobs);
            assert!(plan.command(&exe).is_err());
        }
        plan.tuning.decode_jobs = None;
        for threads in [0, 9] {
            plan.tuning.decoder_threads = threads;
            assert!(plan.command(&exe).is_err());
        }
        plan.tuning = DecodeTuning {
            decoder_threads: 4,
            stream_grids: true,
            decode_jobs: Some(2),
            ..DecodeTuning::default()
        };
        let tuned = plan.command(&exe).unwrap();
        let args: Vec<_> = tuned.get_args().collect();
        assert!(
            args.windows(3)
                .any(|w| w == ["--decoder-threads", "4", "--stream-grids"])
        );
        assert!(args.windows(2).any(|w| w == ["--decode-jobs", "2"]));
        assert_eq!(args[args.len() - 2], "--");
        assert_eq!(args[args.len() - 1], input.as_os_str());
        plan.options.workers = 0;
        assert!(plan.command(&exe).is_err());
        plan.options.workers = 4;
        std::fs::write(&report, b"keep").unwrap();
        assert!(plan.command(&exe).is_err());
        assert_eq!(std::fs::read(report).unwrap(), b"keep");
    }

    #[test]
    fn resume_requires_a_compatible_strict_plan() {
        let legacy: DecodeTuning =
            serde_json::from_str(r#"{"decoder_threads":1,"stream_grids":false}"#).unwrap();
        assert!(!legacy.resume);
        let dir = tempfile::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let mut plan = ScanPlan {
            inputs: vec![dir.path().to_owned()],
            report: dir.path().join("evidence.json"),
            cache: None,
            options: ScanOptions::default(),
            tuning: DecodeTuning {
                resume: true,
                ..legacy
            },
        };
        assert!(plan.command(&exe).is_err());
        plan.cache = Some(dir.path().join("cache"));
        for decoder in [Decoder::Auto, Decoder::Cuda, Decoder::D3d11va, Decoder::Qsv] {
            plan.options.decoder = decoder;
            assert!(plan.command(&exe).is_err());
        }
        plan.options.decoder = Decoder::Software;
        plan.options.recover_partial = true;
        assert!(plan.command(&exe).is_err());
        plan.options.recover_partial = false;
        plan.tuning.stream_grids = true;
        assert!(plan.command(&exe).is_err());
        plan.tuning.stream_grids = false;
        let command = plan.command(&exe).unwrap();
        let args: Vec<_> = command.get_args().collect();
        assert!(args.windows(7).any(|w| w
            == [
                "--checkpoint-seconds",
                "60",
                "--checkpoint-continuous",
                "--checkpoint-batch-windows",
                "2",
                "--checkpoint-auto-min-seconds",
                "300"
            ]));
        assert!(!args.contains(&std::ffi::OsStr::new("--fast-cache")));
        assert!(
            serde_json::to_value(&plan.options)
                .unwrap()
                .get("resume")
                .is_none()
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the same-version CLI built by desktop CI"]
    fn real_cli_worker() {
        use std::sync::{Mutex, atomic::AtomicBool};
        let exe = PathBuf::from(std::env::var_os("UNCOPY_SCAN_TEST_CLI").unwrap());
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("media");
        std::fs::create_dir(&input).unwrap();
        let report = dir.path().join("evidence.json");
        let plan = ScanPlan {
            inputs: vec![input],
            report: report.clone(),
            cache: None,
            options: ScanOptions::default(),
            tuning: DecodeTuning {
                decoder_threads: 2,
                stream_grids: true,
                decode_jobs: Some(1),
                ..DecodeTuning::default()
            },
        };
        let output = Mutex::new(ScanOutput::default());
        let cancel = AtomicBool::new(true);
        assert_eq!(
            run(&exe, &plan, &cancel, &output).unwrap(),
            WorkerExit::Canceled
        );
        assert!(!report.exists());
        cancel.store(false, std::sync::atomic::Ordering::Release);
        let result = run(&exe, &plan, &cancel, &output).unwrap();
        assert_eq!(
            result,
            WorkerExit::Exited {
                success: true,
                code: Some(0)
            }
        );
        let data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(report).unwrap()).unwrap();
        assert_eq!(data["schema_version"], 1);
        assert_eq!(data["decoder"]["decoder_threads"], 2);
        assert_eq!(data["decoder"]["stream_grids"], true);
        assert_eq!(data["metrics"]["decode_jobs"], 1);
        assert!(output.into_inner().unwrap().progress.is_some());
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires FFmpeg and the same-version Windows CLI"]
    fn real_cli_worker_reuses_verified_minutes_after_cancellation() {
        use std::{
            fs,
            sync::{
                Mutex,
                atomic::{AtomicBool, Ordering},
            },
            thread,
            time::{Duration, Instant},
        };

        fn encode(args: &[&str], output: &Path) {
            assert!(
                Command::new("ffmpeg")
                    .args(["-nostdin", "-v", "error"])
                    .args(args)
                    .args([
                        "-threads",
                        "2",
                        "-c:v",
                        "libx264",
                        "-preset",
                        "ultrafast",
                        "-g",
                        "48",
                        "-sc_threshold",
                        "0"
                    ])
                    .arg(output)
                    .status()
                    .unwrap()
                    .success()
            );
        }

        fn published(cache: &Path) -> bool {
            fs::read_dir(cache.join("raw-checkpoints-v2"))
                .into_iter()
                .flatten()
                .flatten()
                .any(|dir| dir.path().join("00000-00060.ucrg").is_file())
        }

        fn payloads(cache: &Path) -> Vec<Vec<u8>> {
            let mut result = Vec::new();
            for entry in fs::read_dir(cache).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|ext| ext == "ucfp") {
                    let bytes = fs::read(path).unwrap();
                    // Cache keys and trailing checksums depend on decoder settings.
                    result.push(bytes[40..bytes.len() - 32].to_vec());
                }
            }
            assert_eq!(result.len(), 2);
            result.sort();
            result
        }

        let exe = PathBuf::from(std::env::var_os("UNCOPY_SCAN_TEST_CLI").unwrap());
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let source = dir.join("source.mp4");
        let clip = dir.join("clip.mp4");
        encode(
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=24:duration=301",
            ],
            &source,
        );
        encode(
            &["-ss", "142", "-i", source.to_str().unwrap(), "-t", "5"],
            &clip,
        );
        let cache = dir.join("resume");
        let mut plan = ScanPlan {
            inputs: vec![source, clip],
            report: dir.join("interrupted.json"),
            cache: Some(cache.clone()),
            options: ScanOptions {
                sampling: Sampling::Dense,
                workers: 1,
                ..ScanOptions::default()
            },
            tuning: DecodeTuning {
                resume: true,
                ..DecodeTuning::default()
            },
        };
        let cancel = AtomicBool::new(false);
        let output = Mutex::new(ScanOutput::default());
        let result = thread::scope(|scope| {
            let worker = scope.spawn(|| run(&exe, &plan, &cancel, &output));
            let started = Instant::now();
            while !worker.is_finished()
                && !published(&cache)
                && started.elapsed() < Duration::from_secs(90)
            {
                thread::sleep(Duration::from_millis(10));
            }
            cancel.store(true, Ordering::Release);
            worker.join().unwrap().unwrap()
        });
        assert_eq!(result, WorkerExit::Canceled);
        assert!(published(&cache) && !plan.report.exists());

        let complete = |plan: &ScanPlan| -> serde_json::Value {
            let output = Mutex::new(ScanOutput::default());
            let status = run(&exe, plan, &AtomicBool::new(false), &output).unwrap();
            assert_eq!(
                status,
                WorkerExit::Exited {
                    success: true,
                    code: Some(0)
                },
                "{output:?}"
            );
            serde_json::from_slice(&fs::read(&plan.report).unwrap()).unwrap()
        };
        plan.report = dir.join("resumed.json");
        let resumed = complete(&plan);
        assert!(resumed["checkpoint"]["hits"].as_u64().unwrap() > 0);
        assert!(resumed["checkpoint"]["decodes"].as_u64().unwrap() > 0);
        assert_eq!(
            resumed["decoder"]["checkpoint_sequential"][0]["reason"],
            "below_minimum_duration"
        );
        plan.report = dir.join("warm.json");
        let warm = complete(&plan);
        assert_eq!(warm["metrics"]["decoder_processes"], 0);
        plan.report = dir.join("reference.json");
        plan.tuning.resume = false;
        plan.cache = Some(dir.join("reference"));
        let reference = complete(&plan);
        assert!(!reference["matches"].as_array().unwrap().is_empty());
        for field in [
            "videos",
            "matches",
            "review_groups",
            "issues",
            "partial_videos",
            "timeline_recovered",
            "suppressed_lookups",
            "suppressed_rate_groups",
        ] {
            assert_eq!(reference[field], resumed[field], "{field}");
            assert_eq!(reference[field], warm[field], "{field}");
        }
        assert_eq!(payloads(&cache), payloads(&dir.join("reference")));
    }
}
