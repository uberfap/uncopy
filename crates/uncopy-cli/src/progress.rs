//! Line-oriented stderr progress, including a heartbeat during long files.
use super::{ScanExecution, ScanProgress};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

pub(super) fn run<T>(jobs: usize, scan: impl FnOnce(ScanExecution<'_>) -> T) -> T {
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::channel();
        let display = scope.spawn(move || {
            let mut state = Display::new(jobs);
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
            video: BTreeMap::new(),
            last_rate_at: Instant::now(),
            last_rate_seconds: 0.0,
            last_rate_samples: 0,
            video_rate: 0.0,
            sample_rate: 0.0,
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
            ScanProgress::VideoProgress {
                path,
                duration,
                seconds,
                samples,
            } => {
                self.video.insert(
                    path,
                    VideoProgress {
                        duration,
                        seconds,
                        samples,
                        updated: Instant::now(),
                    },
                );
            }
            ScanProgress::VideoCompleted {
                path,
                duration,
                success,
            } => {
                self.resolved_video += duration;
                if !success {
                    self.failed_video += 1;
                }
                if let Some(video) = self.video.remove(&path) {
                    self.decoded_video += video.seconds;
                    self.decoded_samples += video.samples;
                }
            }
            ScanProgress::StageFinished { stage, elapsed } => {
                self.finished = true;
                eprintln!("uncopy: {stage} finished in {:.2}s", elapsed.as_secs_f64());
            }
        }
        if !self.finished && self.last_print.elapsed() >= Duration::from_secs(2) {
            self.print();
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
        if self.total_video > 0.0 {
            self.print_video(seconds);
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
        } else if self.total == 0 {
            eprintln!(
                "uncopy: {} | {:.1}s elapsed | {} workers configured",
                self.stage, seconds, self.jobs
            );
        } else {
            let filled = self
                .completed
                .min(self.total)
                .saturating_mul(20)
                .checked_div(self.total)
                .unwrap_or(0);
            let bar = format!("{}{}", "#".repeat(filled), "-".repeat(20 - filled));
            let eta = if self.completed == 0 {
                "estimating".to_owned()
            } else {
                format!(
                    "{:.0}s",
                    seconds / self.completed as f64
                        * self.total.saturating_sub(self.completed) as f64
                )
            };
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
        }
        self.last_print = Instant::now();
    }

    fn print_video(&mut self, elapsed: f64) {
        let active_seconds: f64 = self.video.values().map(|v| v.seconds).sum();
        let decoded = self.decoded_video + active_seconds;
        let samples = self.decoded_samples + self.video.values().map(|v| v.samples).sum::<usize>();
        let delta = self.last_rate_at.elapsed().as_secs_f64();
        // Recent throughput is actual observed timestamp advance, not credit
        // from cache hits or completed-file counts. Smooth over recent prints.
        if delta >= 1.0 {
            let video_rate = (decoded - self.last_rate_seconds).max(0.0) / delta;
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
        let fraction = (resolved / self.total_video).clamp(0.0, 1.0);
        let filled = (fraction * 20.0) as usize;
        let bar = format!("{}{}", "#".repeat(filled), "-".repeat(20 - filled));
        let recent = self
            .video
            .values()
            .any(|v| v.updated.elapsed() < Duration::from_secs(10));
        let eta = if self.completed == self.total {
            "0s".to_owned()
        } else if self.video_rate > 0.01 && recent {
            format!("~{:.0}s", (self.total_video - resolved) / self.video_rate)
        } else {
            "estimating".to_owned()
        };
        eprintln!(
            "uncopy: {} [{bar}] {:.1}% footage | {}/{} files | {:.1}s elapsed | decode ETA {eta} | {:.1}x aggregate | {:.1} sampled fps | {} active | {} failed",
            self.stage,
            fraction * 100.0,
            self.completed,
            self.total,
            elapsed,
            self.video_rate,
            self.sample_rate,
            self.active.len(),
            self.failed_video,
        );
        for path in self.active.iter().take(3) {
            if let Some(v) = self.video.get(path) {
                eprintln!(
                    "  {:.1}/{:.1}s | {}",
                    v.seconds,
                    v.duration,
                    display_path(path)
                );
            } else {
                eprintln!("  loading/starting | {}", display_path(path));
            }
        }
        if !self.video.is_empty() && !recent {
            eprintln!("  No recent decoded timestamps; workers may still be busy.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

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
        });
        assert_eq!(display.resolved_video, 100.0);
        assert_eq!(display.decoded_video, 45.0);
        assert_eq!(display.decoded_samples, 360);
        assert!(display.video.is_empty());
    }
}
