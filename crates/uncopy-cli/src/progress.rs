//! Line-oriented stderr progress, including a heartbeat during long files.
use super::{ScanExecution, ScanProgress};
use std::{
    collections::BTreeSet,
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
    started: Instant,
    last_print: Instant,
    finished: bool,
}

impl Display {
    fn new(jobs: usize) -> Self {
        Self {
            stage: "Starting",
            jobs,
            total: 0,
            completed: 0,
            active: BTreeSet::new(),
            started: Instant::now(),
            last_print: Instant::now(),
            finished: true,
        }
    }

    fn update(&mut self, event: ScanProgress) {
        match event {
            ScanProgress::StageStarted { stage, total } => {
                self.stage = stage;
                self.total = total;
                self.completed = 0;
                self.active.clear();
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
            .map(|p| p.to_string_lossy().escape_debug().to_string())
            .collect::<Vec<_>>()
            .join(" | ");
        if self.total == 0 {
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
}
