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
    VideoAttempt {
        path: PathBuf,
        duration: f64,
        attempt: u8,
    },
    VideoProgress {
        path: PathBuf,
        duration: f64,
        seconds: f64,
        samples: usize,
    },
    /// Logical assembled checkpoint coverage, including restored windows.
    /// Not decoder throughput or proof of durable publication.
    VideoCoverage {
        path: PathBuf,
        duration: f64,
        seconds: f64,
    },
    VideoCompleted {
        path: PathBuf,
        duration: f64,
        success: bool,
        partial: bool,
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

/// Per-lane observations of the successful fresh source pipeline.
#[derive(Clone, Copy, Debug, Default)]
pub struct DecodeLaneWork {
    pub fresh_attempts: usize,
    pub completed_sources: usize,
    pub cache_hits: usize,
    pub completed_source_seconds: f64,
    /// Sum of successful fresh worker times, including validation and cache I/O.
    pub completed_worker_seconds: f64,
}

#[derive(Debug, Default)]
pub struct ScanMetrics {
    pub jobs: usize,
    /// Configured independent visual decode worker ceiling.
    pub decode_jobs: usize,
    /// Requested lane limits, not hardware execution attestation.
    pub decode_lanes: Vec<super::DecodeLane>,
    /// Explicit relative CUDA, software and QSV per-worker speeds.
    pub decode_lane_weights: Option<[u16; 3]>,
    /// Observations in the same order as decode_lanes, for mixed scans only.
    pub decode_lane_work: Vec<DecodeLaneWork>,
    /// Actual metadata probe attempts for whole content groups in mixed mode.
    pub decoder_admission_probes: usize,
    pub decoder: super::DecodeOptions,
    pub discovered_files: usize,
    pub fingerprint_samples: usize,
    pub source_video_seconds: f64,
    /// Sum of positive observed timestamp advances, including retries.
    /// Forward gaps can inflate this; not unique decoded footage coverage.
    pub decoded_video_seconds: f64,
    pub decoder_processes: usize,
    pub decoded_samples: usize,
    /// Sum of decoder attempt wall times, including stderr collection and retries.
    /// Worker times overlap; do not add them to scan wall time.
    pub decoder_worker_time: Duration,
    /// Logical raw bytes spooled by completed attempts, including retries.
    /// Excludes pipe traffic, cache writes and physical filesystem overhead.
    pub grid_spool_bytes: u64,
    /// Fingerprinting and spool read times. Streaming overlaps process time.
    pub fingerprint_worker_time: Duration,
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
    decoded: Mutex<std::collections::BTreeMap<PathBuf, DecodeWork>>,
    decoder_worker_time: Mutex<Duration>,
    fingerprint_worker_time: Mutex<Duration>,
    grid_spool_bytes: Mutex<u64>,
    started: Instant,
    observer: Option<&'a ProgressObserver<'a>>,
}

/// Records elapsed worker time even when the guarded phase fails.
pub(super) struct WorkerTimer<'a> {
    total: &'a Mutex<Duration>,
    started: Instant,
}

impl Drop for WorkerTimer<'_> {
    fn drop(&mut self) {
        *self.total.lock().unwrap() += self.started.elapsed();
    }
}

#[derive(Default)]
struct DecodeWork {
    attempts: usize,
    seconds: f64,
    last_position: f64,
    prior_samples: usize,
    samples: usize,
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
            decoder_worker_time: Mutex::new(Duration::ZERO),
            fingerprint_worker_time: Mutex::new(Duration::ZERO),
            grid_spool_bytes: Mutex::new(0),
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

    pub(super) fn video_attempt(&self, path: &Path, duration: f64) {
        let mut decoded = self.decoded.lock().unwrap();
        let work = decoded.entry(path.to_owned()).or_default();
        work.attempts += 1;
        let attempt = u8::try_from(work.attempts).unwrap_or(u8::MAX);
        work.last_position = 0.0;
        work.prior_samples += work.samples;
        work.samples = 0;
        drop(decoded);
        self.emit(ScanProgress::VideoAttempt {
            path: path.to_owned(),
            duration,
            attempt,
        });
    }

    pub(super) fn video_progress(&self, path: &Path, duration: f64, seconds: f64, samples: usize) {
        if !seconds.is_finite() || seconds < 0.0 {
            return;
        }
        let seconds = seconds.min(duration);
        let mut decoded = self.decoded.lock().unwrap();
        let work = decoded.entry(path.to_owned()).or_default();
        work.seconds += (seconds - work.last_position).max(0.0);
        work.last_position = seconds;
        work.samples = samples;
        drop(decoded);
        self.emit(ScanProgress::VideoProgress {
            path: path.to_owned(),
            duration,
            seconds,
            samples,
        });
    }

    pub(super) fn video_coverage(&self, path: &Path, duration: f64, seconds: f64) {
        if seconds.is_finite() && seconds >= 0.0 {
            self.emit(ScanProgress::VideoCoverage {
                path: path.to_owned(),
                duration,
                seconds: seconds.min(duration),
            });
        }
    }

    pub(super) fn video_complete(&self, path: &Path, duration: f64, success: bool, partial: bool) {
        self.emit(ScanProgress::VideoCompleted {
            path: path.to_owned(),
            duration,
            success,
            partial,
        });
    }

    pub(super) fn decoder_timer(&self) -> WorkerTimer<'_> {
        WorkerTimer {
            total: &self.decoder_worker_time,
            started: Instant::now(),
        }
    }

    pub(super) fn fingerprint_timer(&self) -> WorkerTimer<'_> {
        WorkerTimer {
            total: &self.fingerprint_worker_time,
            started: Instant::now(),
        }
    }

    pub(super) fn record_spool(&self, bytes: u64) {
        let mut total = self.grid_spool_bytes.lock().unwrap();
        *total = total.saturating_add(bytes);
    }

    pub(super) fn spool_bytes(&self) -> u64 {
        *self.grid_spool_bytes.lock().unwrap()
    }

    pub(super) fn decode_worker_times(&self) -> (Duration, Duration) {
        (
            *self.decoder_worker_time.lock().unwrap(),
            *self.fingerprint_worker_time.lock().unwrap(),
        )
    }

    pub(super) fn decode_work(&self) -> (f64, usize, usize) {
        let decoded = self.decoded.lock().unwrap();
        decoded
            .values()
            .fold((0.0, 0, 0), |(seconds, attempts, samples), work| {
                (
                    seconds + work.seconds,
                    attempts + work.attempts,
                    samples + work.prior_samples + work.samples,
                )
            })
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

/// Decode expensive groups first to reduce the serial tail at the end of a
/// bounded worker pool. Duration is a cost proxy, not a throughput estimate.
/// Equal-cost groups retain discovery order; paths within a group are untouched.
pub(super) fn prioritize_decode_groups<T>(groups: &mut [Vec<T>], duration: impl Fn(&T) -> f64) {
    let cost = |group: &[T]| group.iter().map(&duration).fold(0.0_f64, f64::max);
    groups.sort_by(|a, b| cost(b).total_cmp(&cost(a)));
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

/// Reserve work restricted to one lane before distributing flexible groups.
/// The cost proxy is duration, not a measured per-device throughput rate.
/// Completion timing never changes assignments or fingerprint profiles.
pub(super) fn lane_assignments(
    costs: impl IntoIterator<Item = (f64, Option<usize>)>,
    capacities: &[usize],
) -> Vec<usize> {
    assert!(!capacities.is_empty() && capacities.iter().all(|n| *n > 0));
    let costs: Vec<_> = costs.into_iter().collect();
    let mut loads = vec![0.0_f64; capacities.len()];
    for &(cost, forced) in &costs {
        if let Some(lane) = forced {
            loads[lane] += cost;
        }
    }
    costs
        .into_iter()
        .map(|(cost, forced)| {
            if let Some(lane) = forced {
                return lane;
            }
            let lane = (0..capacities.len())
                .min_by(|&a, &b| {
                    (loads[a] / capacities[a] as f64)
                        .total_cmp(&(loads[b] / capacities[b] as f64))
                        .then_with(|| a.cmp(&b))
                })
                .unwrap();
            loads[lane] += cost;
            lane
        })
        .collect()
}

/// Predict completion on individual workers using user-supplied relative speeds.
/// Reserve restricted groups first. This is a static estimate, not device
/// attestation or measured runtime feedback.
pub(super) fn weighted_lane_assignments(
    costs: impl IntoIterator<Item = (f64, Option<usize>)>,
    capacities: &[usize],
    weights: &[u16],
) -> Vec<usize> {
    assert_eq!(capacities.len(), weights.len());
    assert!(!capacities.is_empty() && capacities.iter().all(|n| *n > 0));
    assert!(weights.iter().all(|n| *n > 0));
    let costs: Vec<_> = costs.into_iter().collect();
    let mut loads: Vec<_> = capacities.iter().map(|&n| vec![0.0_f64; n]).collect();
    let mut assignments = vec![0; costs.len()];
    for restricted in [true, false] {
        for (index, &(cost, forced)) in costs.iter().enumerate() {
            if forced.is_some() != restricted {
                continue;
            }
            let mut best: Option<(f64, usize, usize)> = None;
            for (lane, workers) in loads.iter().enumerate() {
                if forced.is_some_and(|required| required != lane) {
                    continue;
                }
                for (worker, &load) in workers.iter().enumerate() {
                    let finish = load + cost / f64::from(weights[lane]);
                    if best.is_none_or(|(previous, _, _)| finish.total_cmp(&previous).is_lt()) {
                        best = Some((finish, lane, worker));
                    }
                }
            }
            let (finish, lane, worker) = best.expect("eligible weighted lane");
            loads[lane][worker] = finish;
            assignments[index] = lane;
        }
    }
    assignments
}

/// Run independently bounded worker pools concurrently, preserving input order.
/// Empty lanes never spawn a coordinator or worker.
pub(super) fn parallel_lanes<T: Send, R: Send>(
    items: Vec<T>,
    capacities: &[usize],
    weights: Option<&[u16]>,
    cost: impl Fn(&T) -> (f64, Option<usize>),
    work: impl Fn(usize, T) -> R + Sync,
) -> Vec<R> {
    assert!(capacities.iter().sum::<usize>() <= 32);
    if capacities.len() == 1 {
        return parallel_map(items, capacities[0], |item| work(0, item));
    }
    let assignments = match weights {
        Some(weights) => weighted_lane_assignments(items.iter().map(cost), capacities, weights),
        None => lane_assignments(items.iter().map(cost), capacities),
    };
    let mut queues: Vec<Vec<_>> = capacities.iter().map(|_| Vec::new()).collect();
    for ((index, item), lane) in items.into_iter().enumerate().zip(assignments) {
        queues[lane].push((index, item));
    }
    std::thread::scope(|scope| {
        let work = &work;
        let workers: Vec<_> = queues
            .into_iter()
            .zip(capacities.iter().copied())
            .enumerate()
            .filter(|(_, (queue, _))| !queue.is_empty())
            .map(|(lane, (queue, jobs))| {
                scope.spawn(move || {
                    parallel_map(queue, jobs, |(index, item)| (index, work(lane, item)))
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
    fn retry_work_counts_both_attempts_without_stale_positions() {
        let stage = Stage::new("decode", 1, None);
        let path = Path::new("video");
        stage.video_attempt(path, 100.0);
        stage.video_progress(path, 100.0, 70.0, 560);
        stage.video_attempt(path, 100.0);
        stage.video_progress(path, 100.0, 10.0, 80);
        assert_eq!(stage.decode_work(), (80.0, 2, 640));
        stage.video_progress(path, 100.0, 90.0, 720);
        assert_eq!(stage.decode_work(), (160.0, 2, 1280));
    }

    #[test]
    fn longer_decode_groups_start_first_without_reordering_duplicates() {
        let mut groups = vec![
            vec![("short", 1.0)],
            vec![("long", 90.0), ("duplicate", 90.0)],
            vec![("medium", 5.0)],
            vec![("same-cost", 90.0)],
        ];
        prioritize_decode_groups(&mut groups, |item| item.1);
        assert_eq!(
            groups.iter().map(|g| g[0].0).collect::<Vec<_>>(),
            ["long", "same-cost", "medium", "short"]
        );
        assert_eq!(groups[0][1].0, "duplicate");
    }

    #[test]
    fn lane_routing_is_stable_and_uses_independent_limits() {
        let capacities = [2, 1, 1];
        let costs = [90.0, 60.0, 40.0, 30.0, 20.0, 10.0, 5.0, 1.0];
        let assigned = lane_assignments(costs.map(|cost| (cost, None)), &capacities);
        assert_eq!(assigned, [0, 1, 2, 2, 0, 0, 0, 1]);
        let active = std::array::from_fn::<_, 3, _>(|_| AtomicUsize::new(0));
        let peak = std::array::from_fn::<_, 3, _>(|_| AtomicUsize::new(0));
        let result = parallel_lanes(
            costs.to_vec(),
            &capacities,
            None,
            |cost| (*cost, None),
            |lane, cost| {
                let n = active[lane].fetch_add(1, Ordering::SeqCst) + 1;
                peak[lane].fetch_max(n, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(2));
                active[lane].fetch_sub(1, Ordering::SeqCst);
                (lane, cost)
            },
        );
        assert_eq!(result, assigned.into_iter().zip(costs).collect::<Vec<_>>());
        for lane in 0..3 {
            assert!((1..=capacities[lane]).contains(&peak[lane].load(Ordering::SeqCst)));
            assert_eq!(active[lane].load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn weighted_routing_reserves_restricted_work_and_models_individual_workers() {
        let costs = [(100.0, None), (90.0, None), (80.0, Some(1)), (10.0, None)];
        let weights = [2, 1, 1];
        assert_eq!(
            weighted_lane_assignments(costs, &[1, 1, 1], &weights),
            [0, 2, 1, 0]
        );
        assert_eq!(
            parallel_lanes(
                costs.to_vec(),
                &[1, 1, 1],
                Some(&weights),
                |cost| *cost,
                |lane, cost| (lane, cost.0),
            ),
            [(0, 100.0), (2, 90.0), (1, 80.0), (0, 10.0)]
        );
        assert_eq!(
            weighted_lane_assignments(
                [100.0, 90.0, 80.0, 70.0].map(|cost| (cost, None)),
                &[2, 1],
                &[1, 2],
            ),
            [1, 0, 0, 1]
        );
    }

    #[test]
    fn restricted_work_is_reserved_before_flexible_assignments() {
        let costs = [(100.0, None), (90.0, None), (80.0, Some(1)), (10.0, None)];
        assert_eq!(lane_assignments(costs, &[1, 1, 1]), [0, 2, 1, 1]);
        assert_eq!(
            parallel_lanes(
                costs.to_vec(),
                &[1, 1, 1],
                None,
                |cost| *cost,
                |lane, cost| (lane, cost.0),
            ),
            [(0, 100.0), (2, 90.0), (1, 80.0), (1, 10.0)]
        );
    }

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
