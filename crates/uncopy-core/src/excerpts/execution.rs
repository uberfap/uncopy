//! Bounded independent-file work and structured synchronous progress events.
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

/// An observer receives events on the calling thread or a worker thread.
/// Events from separate workers can interleave; completion counts are ordered.
#[derive(Clone, Debug)]
pub enum ScanProgress {
    StageStarted {
        stage: &'static str,
        total: usize,
    },
    FileStarted {
        stage: &'static str,
        path: PathBuf,
    },
    FileFinished {
        stage: &'static str,
        path: PathBuf,
        completed: usize,
        total: usize,
    },
    MatchProgress {
        clip: usize,
        path: PathBuf,
        phase: &'static str,
        completed: usize,
        total: usize,
    },
    VideoPlan {
        total_seconds: f64,
    },
    VideoProgress {
        path: PathBuf,
        duration: f64,
        seconds: f64,
        samples: usize,
    },
    VideoCompleted {
        path: PathBuf,
        duration: f64,
        success: bool,
    },
    StageFinished {
        stage: &'static str,
        elapsed: Duration,
    },
}

pub type ProgressObserver<'a> = dyn Fn(ScanProgress) + Sync + 'a;

/// Execution settings do not affect fingerprint semantics or cache keys.
/// Library calls remain sequential unless explicitly configured.
pub struct ScanExecution<'a> {
    /// Number of independent file workers, clamped to 1..=32.
    pub jobs: usize,
    pub progress: Option<&'a ProgressObserver<'a>>,
}

impl Default for ScanExecution<'_> {
    fn default() -> Self {
        Self {
            jobs: 1,
            progress: None,
        }
    }
}

#[derive(Debug)]
pub struct StageTiming {
    pub stage: &'static str,
    pub elapsed: Duration,
}

#[derive(Debug, Default)]
pub struct ScanMetrics {
    pub jobs: usize,
    pub decoder: super::DecodeOptions,
    pub discovered_files: usize,
    pub fingerprint_samples: usize,
    pub source_video_seconds: f64,
    /// Sum of observed sampled timestamp extents from actual decodes, excluding cache hits.
    pub decoded_video_seconds: f64,
    /// Approximate allocated thumbnail sample buffers, not process RSS.
    /// Excludes postings, candidate maps, process overhead and decoder memory.
    pub fingerprint_bytes: usize,
    pub elapsed: Duration,
    pub stages: Vec<StageTiming>,
    pub matching: Vec<super::MatchingStats>,
}

pub(super) struct Stage<'a> {
    name: &'static str,
    total: usize,
    completed: Mutex<usize>,
    decoded: Mutex<std::collections::BTreeMap<PathBuf, f64>>,
    started: Instant,
    observer: Option<&'a ProgressObserver<'a>>,
}

impl<'a> Stage<'a> {
    pub(super) fn new(
        name: &'static str,
        total: usize,
        observer: Option<&'a ProgressObserver<'a>>,
    ) -> Self {
        let stage = Self {
            name,
            total,
            completed: Mutex::new(0),
            decoded: Mutex::new(std::collections::BTreeMap::new()),
            started: Instant::now(),
            observer,
        };
        stage.emit(ScanProgress::StageStarted { stage: name, total });
        stage
    }

    fn emit(&self, event: ScanProgress) {
        if let Some(observer) = self.observer {
            observer(event);
        }
    }

    pub(super) fn start(&self, path: &Path) {
        if self.observer.is_some() {
            self.emit(ScanProgress::FileStarted {
                stage: self.name,
                path: path.to_owned(),
            });
        }
    }

    pub(super) fn complete(&self, path: &Path) {
        if self.observer.is_some() {
            let mut completed = self.completed.lock().unwrap();
            *completed += 1;
            self.emit(ScanProgress::FileFinished {
                stage: self.name,
                path: path.to_owned(),
                completed: *completed,
                total: self.total,
            });
        }
    }

    pub(super) fn match_progress(
        &self,
        clip: usize,
        path: &Path,
        phase: &'static str,
        completed: usize,
        total: usize,
    ) {
        if self.observer.is_some() {
            self.emit(ScanProgress::MatchProgress {
                clip,
                path: path.to_owned(),
                phase,
                completed,
                total,
            });
        }
    }

    pub(super) fn video_plan(&self, total_seconds: f64) {
        self.emit(ScanProgress::VideoPlan { total_seconds });
    }

    pub(super) fn video_progress(&self, path: &Path, duration: f64, seconds: f64, samples: usize) {
        if !seconds.is_finite() || seconds < 0.0 {
            return;
        }
        let seconds = seconds.min(duration);
        let mut decoded = self.decoded.lock().unwrap();
        let last = decoded.entry(path.to_owned()).or_default();
        *last = last.max(seconds);
        self.emit(ScanProgress::VideoProgress {
            path: path.to_owned(),
            duration,
            seconds: *last,
            samples,
        });
    }

    pub(super) fn video_complete(&self, path: &Path, duration: f64, success: bool) {
        self.emit(ScanProgress::VideoCompleted {
            path: path.to_owned(),
            duration,
            success,
        });
    }

    pub(super) fn decoded_seconds(&self) -> f64 {
        self.decoded.lock().unwrap().values().sum()
    }

    pub(super) fn finish(self) -> StageTiming {
        let elapsed = self.started.elapsed();
        self.emit(ScanProgress::StageFinished {
            stage: self.name,
            elapsed,
        });
        StageTiming {
            stage: self.name,
            elapsed,
        }
    }
}

/// Work items are pulled by at most jobs scoped workers. The results are
/// restored to input order regardless of completion order.
pub(super) fn parallel_map<T: Send, R: Send>(
    items: Vec<T>,
    jobs: usize,
    work: impl Fn(T) -> R + Sync,
) -> Vec<R> {
    let jobs = jobs.clamp(1, 32).min(items.len());
    if jobs <= 1 {
        return items.into_iter().map(work).collect();
    }
    let queue = Mutex::new(items.into_iter().enumerate().collect::<VecDeque<_>>());
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..jobs)
            .map(|_| {
                let queue = &queue;
                let work = &work;
                scope.spawn(move || {
                    let mut results = Vec::new();
                    loop {
                        let item = queue.lock().unwrap().pop_front();
                        let Some((index, item)) = item else { break };
                        results.push((index, work(item)));
                    }
                    results
                })
            })
            .collect();
        let mut results: Vec<_> = workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect();
        results.sort_unstable_by_key(|(index, _)| *index);
        results.into_iter().map(|(_, result)| result).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn bounded_workers_preserve_input_order() {
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let results = parallel_map((0..16).collect(), 4, |i| {
            let n = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(n, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(5));
            active.fetch_sub(1, Ordering::SeqCst);
            i * i
        });
        assert_eq!(results, (0..16).map(|i| i * i).collect::<Vec<_>>());
        assert!((1..=4).contains(&peak.load(Ordering::SeqCst)));
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }
}
