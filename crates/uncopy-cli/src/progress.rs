//! Line-oriented stderr progress, including a heartbeat during long files.
use super::{ScanExecution, ScanProgress};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

// The desktop starts the CLI with piped stdin. Before any scan, log or cache
// operation, identify the protocol and wait until the supervisor has placed
// the worker in an OS-managed process tree. EOF or an invalid byte fails closed.
pub(super) fn wait_for_worker_start() -> bool {
    use std::io::Read;
    eprintln!("uncopy-worker-v1 {}", env!("CARGO_PKG_VERSION"));
    let mut permission = [0];
    if std::io::stdin().lock().read_exact(&mut permission).is_err() || permission != *b"1" {
        eprintln!("uncopy: desktop worker start was not authorized");
        return false;
    }
    true
}

pub(super) fn run<T>(
    jobs: usize,
    decode_jobs: usize,
    json_progress: bool,
    scan: impl FnOnce(ScanExecution<'_>) -> T,
) -> T {
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::channel();
        let display = scope.spawn(move || {
            let mut state = Display::new(jobs);
            state.decode_jobs = decode_jobs;
            state.json_progress = json_progress;
            loop {
                match receive.recv_timeout(Duration::from_secs(2)) {
                    Ok(event) => state.update(event),
                    Err(RecvTimeoutError::Timeout) => state.print(),
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        let result = {
            let observer = |event| {
                let _ = send.send(event);
            };
            scan(ScanExecution {
                jobs,
                progress: Some(&observer),
            })
        };
        drop(send);
        display.join().unwrap();
        result
    })
}

struct Display {
    stage: &'static str,
    jobs: usize,
    decode_jobs: usize,
    json_progress: bool,
    total: usize,
    completed: usize,
    active: BTreeSet<PathBuf>,
    matching: BTreeMap<usize, (PathBuf, &'static str, usize, usize)>,
    started: Instant,
    last_print: Instant,
    finished: bool,
    total_video: f64,
    resolved_video: f64,
    decoded_video: f64,
    decoded_samples: usize,
    failed_video: usize,
    partial_video: usize,
    completed_video: usize,
    video: BTreeMap<PathBuf, VideoProgress>,
    last_rate_at: Instant,
    last_rate_seconds: f64,
    last_rate_samples: usize,
    video_rate: f64,
    sample_rate: f64,
}

struct VideoProgress {
    seconds: f64,
    duration: f64,
    samples: usize,
    updated: Instant,
    attempt: u8,
    work_seconds: f64,
    coverage_seconds: Option<f64>,
}

impl VideoProgress {
    fn resolved_seconds(&self) -> f64 {
        self.coverage_seconds.unwrap_or(self.seconds)
    }
}

pub(super) fn display_path(path: &std::path::Path) -> String {
    let path = path.to_string_lossy();
    let path = if let Some(tail) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{tail}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
    };
    path.chars()
        .flat_map(|ch| {
            if ch.is_control() {
                ch.escape_default().collect::<Vec<_>>()
            } else {
                vec![ch]
            }
        })
        .collect()
}

impl Display {
    fn new(jobs: usize) -> Self {
        Self {
            stage: "Starting",
            jobs,
            decode_jobs: jobs,
            json_progress: false,
            total: 0,
            completed: 0,
            active: BTreeSet::new(),
            matching: BTreeMap::new(),
            started: Instant::now(),
            last_print: Instant::now(),
            finished: true,
            total_video: 0.0,
            resolved_video: 0.0,
            decoded_video: 0.0,
            decoded_samples: 0,
            failed_video: 0,
            partial_video: 0,
            completed_video: 0,
            video: BTreeMap::new(),
            last_rate_at: Instant::now(),
            last_rate_seconds: 0.0,
            last_rate_samples: 0,
            video_rate: 0.0,
            sample_rate: 0.0,
        }
    }

    fn stage_workers(&self) -> usize {
        if self.stage == "Load/decode fingerprints" {
            self.decode_jobs
        } else {
            self.jobs
        }
    }

    fn update(&mut self, event: ScanProgress) {
        match event {
            ScanProgress::StageStarted { stage, total } => {
                self.stage = stage;
                self.total = total;
                self.completed = 0;
                self.active.clear();
                self.matching.clear();
                self.video.clear();
                self.total_video = 0.0;
                self.resolved_video = 0.0;
                self.decoded_video = 0.0;
                self.decoded_samples = 0;
                self.failed_video = 0;
                self.partial_video = 0;
                self.completed_video = 0;
                self.last_rate_at = Instant::now();
                self.last_rate_seconds = 0.0;
                self.last_rate_samples = 0;
                self.video_rate = 0.0;
                self.sample_rate = 0.0;
                self.started = Instant::now();
                self.finished = false;
                self.print();
            }
            ScanProgress::FileStarted { path, .. } => {
                self.active.insert(path);
                if self.completed == 0 && self.active.len() == 1 {
                    self.print();
                }
            }
            ScanProgress::FileFinished {
                path, completed, ..
            } => {
                self.active.remove(&path);
                self.completed = completed;
                if self.last_print.elapsed() >= Duration::from_secs(1) || completed == self.total {
                    self.print();
                }
            }
            ScanProgress::MatchProgress {
                clip,
                path,
                phase,
                completed,
                total,
            } => {
                if phase == "done" {
                    self.matching.remove(&clip);
                } else {
                    self.matching.insert(clip, (path, phase, completed, total));
                }
            }
            ScanProgress::VideoPlan { total_seconds } => {
                self.total_video = total_seconds;
            }
            ScanProgress::VideoAttempt {
                path,
                duration,
                attempt,
            } => {
                let coverage_seconds = self.video.remove(&path).and_then(|video| {
                    self.decoded_video += video.work_seconds;
                    self.decoded_samples += video.samples;
                    video.coverage_seconds
                });
                self.video.insert(
                    path,
                    VideoProgress {
                        duration,
                        seconds: 0.0,
                        samples: 0,
                        updated: Instant::now(),
                        attempt,
                        work_seconds: 0.0,
                        coverage_seconds,
                    },
                );
            }
            ScanProgress::VideoProgress {
                path,
                duration,
                seconds,
                samples,
            } => {
                let video = self.video.entry(path).or_insert_with(|| VideoProgress {
                    duration,
                    seconds: 0.0,
                    samples: 0,
                    updated: Instant::now(),
                    attempt: 1,
                    work_seconds: 0.0,
                    coverage_seconds: None,
                });
                video.work_seconds += (seconds - video.seconds).max(0.0);
                if samples > video.samples {
                    video.updated = Instant::now();
                }
                video.seconds = seconds;
                video.samples = samples;
            }
            ScanProgress::VideoCoverage {
                path,
                duration,
                seconds,
            } => {
                let video = self.video.entry(path).or_insert_with(|| VideoProgress {
                    duration,
                    seconds: 0.0,
                    samples: 0,
                    updated: Instant::now(),
                    attempt: 0,
                    work_seconds: 0.0,
                    coverage_seconds: Some(0.0),
                });
                let prior = video.coverage_seconds.unwrap_or(0.0);
                video.coverage_seconds = Some(prior.max(seconds.min(duration)));
            }
            ScanProgress::VideoCompleted {
                path,
                duration,
                success,
                partial,
            } => {
                self.resolved_video += duration;
                if success {
                    self.completed_video += 1;
                } else if partial {
                    self.partial_video += 1;
                } else {
                    self.failed_video += 1;
                }
                if let Some(video) = self.video.remove(&path) {
                    self.decoded_video += video.work_seconds;
                    self.decoded_samples += video.samples;
                }
            }
            ScanProgress::StageFinished { stage, elapsed } => {
                self.finished = true;
                eprintln!("uncopy: {stage} finished in {:.2}s", elapsed.as_secs_f64());
                self.emit_snapshot("stage_finished", elapsed.as_secs_f64(), None);
            }
        }
        if !self.finished && self.last_print.elapsed() >= Duration::from_secs(2) {
            self.print();
        }
    }

    // A snapshot describes observed work in one stage, never report validity
    // or overall job success. Paths and free-form diagnostics are deliberately
    // excluded. Consumers must still check exit status and validate the report.
    fn snapshot(&self, kind: &str, elapsed: f64, eta: Option<f64>) -> serde_json::Value {
        let video = if self.total_video > 0.0 {
            let active_seconds: f64 = self
                .video
                .values()
                .map(VideoProgress::resolved_seconds)
                .sum();
            let resolved = (self.resolved_video + active_seconds).min(self.total_video);
            let fraction = if self.completed == self.total {
                1.0
            } else {
                (resolved / self.total_video).clamp(0.0, 0.999)
            };
            serde_json::json!({
                "planned_seconds": self.total_video,
                "resolved_seconds": resolved,
                "work_fraction": fraction,
                "timestamp_rate": self.video_rate,
                "sampled_fps": self.sample_rate,
                "complete_files": self.completed_video,
                "partial_files": self.partial_video,
                "failed_files": self.failed_video,
            })
        } else {
            serde_json::Value::Null
        };
        serde_json::json!({
            "schema": 1,
            "kind": kind,
            "stage": self.stage,
            "workers": self.stage_workers(),
            "completed": self.completed,
            "total": self.total,
            "elapsed_seconds": elapsed,
            "eta_seconds": eta,
            "active_files": self.active.len(),
            "active_queries": self.matching.len(),
            "video": video,
        })
    }

    fn emit_snapshot(&self, kind: &str, elapsed: f64, eta: Option<f64>) {
        if self.json_progress {
            eprintln!("uncopy-progress-v1 {}", self.snapshot(kind, elapsed, eta));
        }
    }

    fn print(&mut self) {
        if self.finished {
            return;
        }
        let seconds = self.started.elapsed().as_secs_f64();
        let active = self
            .active
            .iter()
            .take(3)
            .map(|p| display_path(p))
            .collect::<Vec<_>>()
            .join(" | ");
        let eta_seconds = if self.total_video > 0.0 {
            self.print_video(seconds)
        } else if self.stage.starts_with("Match ") {
            let percent = if self.total == 0 {
                100.0
            } else {
                100.0 * self.completed as f64 / self.total as f64
            };
            eprintln!(
                "uncopy: {} | {}/{} clip variants ({percent:.1}%) | {:.1}s elapsed | {} active queries | ETA unavailable (variable candidate cost)",
                self.stage,
                self.completed,
                self.total,
                seconds,
                self.matching.len()
            );
            for (path, phase, completed, total) in self.matching.values().take(3) {
                eprintln!("  {phase} {completed}/{total} | {}", display_path(path));
            }
            None
        } else if self.total == 0 {
            eprintln!(
                "uncopy: {} | {:.1}s elapsed | {} workers configured",
                self.stage,
                seconds,
                self.stage_workers()
            );
            None
        } else {
            let filled = self
                .completed
                .min(self.total)
                .saturating_mul(20)
                .checked_div(self.total)
                .unwrap_or(0);
            let bar = format!("{}{}", "#".repeat(filled), "-".repeat(20 - filled));
            let eta_seconds = (self.completed != 0).then(|| {
                seconds / self.completed as f64 * self.total.saturating_sub(self.completed) as f64
            });
            let eta = eta_seconds.map_or_else(|| "estimating".to_owned(), |v| format!("{v:.0}s"));
            eprintln!(
                "uncopy: {} [{bar}] {}/{} | {:.1}s elapsed | ETA {eta} | {} active{}",
                self.stage,
                self.completed,
                self.total,
                seconds,
                self.active.len(),
                if active.is_empty() {
                    String::new()
                } else {
                    format!(" | {active}")
                }
            );
            eta_seconds
        };
        self.emit_snapshot("progress", seconds, eta_seconds);
        self.last_print = Instant::now();
    }

    fn print_video(&mut self, elapsed: f64) -> Option<f64> {
        let active_seconds: f64 = self
            .video
            .values()
            .map(VideoProgress::resolved_seconds)
            .sum();
        let decoded = self.decoded_video + self.video.values().map(|v| v.work_seconds).sum::<f64>();
        let samples = self.decoded_samples + self.video.values().map(|v| v.samples).sum::<usize>();
        let delta = self.last_rate_at.elapsed().as_secs_f64();
        // Recent throughput is actual observed timestamp advance, not credit
        // from cache hits or completed-file counts. Smooth over recent prints.
        let mut advancing = self.video_rate > 0.01;
        if delta >= 1.0 {
            let video_rate = (decoded - self.last_rate_seconds).max(0.0) / delta;
            advancing = video_rate > 0.01;
            let sample_rate = samples.saturating_sub(self.last_rate_samples) as f64 / delta;
            self.video_rate = if self.video_rate == 0.0 {
                video_rate
            } else {
                self.video_rate * 0.5 + video_rate * 0.5
            };
            self.sample_rate = if self.sample_rate == 0.0 {
                sample_rate
            } else {
                self.sample_rate * 0.5 + sample_rate * 0.5
            };
            self.last_rate_at = Instant::now();
            self.last_rate_seconds = decoded;
            self.last_rate_samples = samples;
        }
        let resolved = (self.resolved_video + active_seconds).min(self.total_video);
        let fraction = if self.completed == self.total {
            1.0
        } else {
            (resolved / self.total_video).clamp(0.0, 0.999)
        };
        let filled = (fraction * 20.0) as usize;
        let bar = format!("{}{}", "#".repeat(filled), "-".repeat(20 - filled));
        let recent = self
            .video
            .values()
            .any(|v| v.updated.elapsed() < Duration::from_secs(10));
        let eta_seconds = if self.completed == self.total {
            Some(0.0)
        } else if advancing && self.video_rate > 0.01 && recent && resolved < self.total_video {
            Some((self.total_video - resolved) / self.video_rate)
        } else {
            None
        };
        let eta = match eta_seconds {
            Some(0.0) => "0s".to_owned(),
            Some(v) => format!("~{v:.0}s"),
            None => "estimating".to_owned(),
        };
        eprintln!(
            "uncopy: {} [{bar}] {:.1}% duration-weighted work | {}/{} files | {:.1}s elapsed | decode ETA {eta} | {:.1}x timestamp advance | {:.1} sampled fps | {} active | {} complete | {} partial | {} failed",
            self.stage,
            fraction * 100.0,
            self.completed,
            self.total,
            elapsed,
            self.video_rate,
            self.sample_rate,
            self.active.len(),
            self.completed_video,
            self.partial_video,
            self.failed_video,
        );
        for path in self.active.iter().take(3) {
            if let Some(v) = self.video.get(path) {
                if let Some(coverage) = v.coverage_seconds {
                    eprintln!(
                        "  {:.1}/{:.1}s assembled | {} new window attempts | {}",
                        coverage,
                        v.duration,
                        v.attempt,
                        display_path(path)
                    );
                } else {
                    eprintln!(
                        "  {:.1}/{:.1}s | attempt {}{} | {}",
                        v.seconds,
                        v.duration,
                        v.attempt,
                        if v.attempt > 1 { " (retry)" } else { "" },
                        display_path(path)
                    );
                }
            } else {
                eprintln!("  loading/starting | {}", display_path(path));
            }
        }
        if !self.video.is_empty() && !recent {
            eprintln!("  No recent decoded timestamps; workers may still be busy.");
        }
        eta_seconds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn retry_resets_display_position_but_keeps_cumulative_work() {
        let mut display = Display::new(1);
        let path = PathBuf::from("a.mp4");
        display.update(ScanProgress::VideoAttempt {
            path: path.clone(),
            duration: 100.0,
            attempt: 1,
        });
        display.update(ScanProgress::VideoProgress {
            path: path.clone(),
            duration: 100.0,
            seconds: 80.0,
            samples: 640,
        });
        display.update(ScanProgress::VideoAttempt {
            path: path.clone(),
            duration: 100.0,
            attempt: 2,
        });
        assert_eq!(display.video[&path].seconds, 0.0);
        assert_eq!(display.decoded_video, 80.0);
        assert_eq!(display.decoded_samples, 640);
        display.update(ScanProgress::VideoProgress {
            path: path.clone(),
            duration: 100.0,
            seconds: 10.0,
            samples: 80,
        });
        assert_eq!(display.video[&path].seconds, 10.0);
        assert_eq!(display.video[&path].attempt, 2);
        assert_eq!(display.video[&path].work_seconds, 10.0);
        display.update(ScanProgress::VideoCompleted {
            path,
            duration: 100.0,
            success: false,
            partial: true,
        });
        assert_eq!(display.decoded_video, 90.0);
        assert_eq!(display.decoded_samples, 720);
        assert_eq!(display.partial_video, 1);
        assert_eq!(display.failed_video, 0);
    }

    #[test]
    fn checkpoint_coverage_preserves_restored_progress_without_inflating_decoder_work() {
        let mut display = Display::new(1);
        let path = PathBuf::from("a.mp4");
        display.total = 1;
        display.total_video = 100.0;
        display.update(ScanProgress::VideoCoverage {
            path: path.clone(),
            duration: 100.0,
            seconds: 60.0,
        });
        assert_eq!(display.video[&path].resolved_seconds(), 60.0);
        assert_eq!(display.video[&path].work_seconds, 0.0);
        display.update(ScanProgress::VideoAttempt {
            path: path.clone(),
            duration: 100.0,
            attempt: 1,
        });
        assert_eq!(display.video[&path].resolved_seconds(), 60.0);
        display.update(ScanProgress::VideoProgress {
            path: path.clone(),
            duration: 100.0,
            seconds: 21.0,
            samples: 168,
        });
        display.update(ScanProgress::VideoCoverage {
            path: path.clone(),
            duration: 100.0,
            seconds: 80.0,
        });
        let snapshot = display.snapshot("progress", 1.0, None);
        assert_eq!(snapshot["video"]["resolved_seconds"], 80.0);
        assert_eq!(snapshot["video"]["work_fraction"], 0.8);
        assert_eq!(display.video[&path].work_seconds, 21.0);
        display.update(ScanProgress::VideoAttempt {
            path: path.clone(),
            duration: 100.0,
            attempt: 2,
        });
        assert_eq!(display.video[&path].resolved_seconds(), 80.0);
        assert_eq!(display.decoded_video, 21.0);
        assert_eq!(display.decoded_samples, 168);
        display.update(ScanProgress::VideoCoverage {
            path: path.clone(),
            duration: 100.0,
            seconds: 100.0,
        });
        display.update(ScanProgress::VideoCompleted {
            path,
            duration: 100.0,
            success: true,
            partial: false,
        });
        assert_eq!(display.resolved_video, 100.0);
        assert_eq!(display.decoded_video, 21.0);
        assert_eq!(display.decoded_samples, 168);
    }

    #[test]
    fn machine_snapshot_is_stage_scoped_and_excludes_paths() {
        let mut display = Display::new(4);
        display.decode_jobs = 2;
        display.stage = "Inspect/hash/probe";
        assert_eq!(display.snapshot("progress", 0.0, None)["workers"], 4);
        display.stage = "Load/decode fingerprints";
        display.total = 2;
        display.completed = 1;
        display.total_video = 100.0;
        display.resolved_video = 25.0;
        display.partial_video = 1;
        display.active.insert("private-input.mp4".into());
        let record = display.snapshot("progress", 3.0, None);
        assert_eq!(record["schema"], 1);
        assert_eq!(record["workers"], 2);
        assert_eq!(record["completed"], 1);
        assert_eq!(record["total"], 2);
        assert_eq!(record["video"]["work_fraction"], 0.25);
        assert_eq!(record["video"]["partial_files"], 1);
        assert!(record["eta_seconds"].is_null());
        assert!(!record.to_string().contains("private-input"));
        assert_eq!(
            display.snapshot("stage_finished", 4.0, None)["kind"],
            "stage_finished"
        );
    }

    #[test]
    fn windows_paths_are_not_double_escaped() {
        assert_eq!(
            display_path(Path::new(r"\\?\C:\Videos\a.mp4")),
            r"C:\Videos\a.mp4"
        );
        assert_eq!(
            display_path(Path::new(r"\\?\UNC\server\Videos\a.mp4")),
            r"\\server\Videos\a.mp4"
        );
        assert_eq!(display_path(Path::new("x\ny")), r"x\ny");
    }

    #[test]
    fn cached_work_does_not_inflate_decoding_throughput() {
        let mut display = Display::new(2);
        display.update(ScanProgress::StageStarted {
            stage: "Load/decode fingerprints",
            total: 3,
        });
        display.update(ScanProgress::VideoPlan {
            total_seconds: 110.0,
        });
        display.update(ScanProgress::VideoCompleted {
            path: "cached.mp4".into(),
            duration: 10.0,
            success: true,
            partial: false,
        });
        display.update(ScanProgress::VideoProgress {
            path: "long.mp4".into(),
            duration: 90.0,
            seconds: 45.0,
            samples: 360,
        });
        assert_eq!(display.resolved_video, 10.0);
        assert_eq!(display.decoded_video, 0.0);
        assert_eq!(display.video[Path::new("long.mp4")].seconds, 45.0);
        display.update(ScanProgress::VideoCompleted {
            path: "long.mp4".into(),
            duration: 90.0,
            success: true,
            partial: false,
        });
        assert_eq!(display.resolved_video, 100.0);
        assert_eq!(display.decoded_video, 45.0);
        assert_eq!(display.decoded_samples, 360);
        assert!(display.video.is_empty());
    }
}
