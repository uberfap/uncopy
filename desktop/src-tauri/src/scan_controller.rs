//! Keep the history lease alive for the entire supervised worker lifetime.
use crate::{
    scan_jobs::{JobDetails, JobRecord, JobStore, ReportIdentity},
    scan_worker::{self, ScanOptions, ScanOutput},
};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use uncopy_review::model::Evidence;

#[derive(Clone, Debug, Serialize)]
pub struct JobSummary {
    pub id: String,
    pub created_unix_seconds: u64,
    pub updated_unix_seconds: u64,
    pub input_count: usize,
    pub state: crate::scan_jobs::JobState,
    pub exit_code: Option<i32>,
    pub report: Option<ReportIdentity>,
    pub message: String,
}

impl From<JobRecord> for JobSummary {
    fn from(job: JobRecord) -> Self {
        Self {
            id: job.id,
            created_unix_seconds: job.created_unix_seconds,
            updated_unix_seconds: job.updated_unix_seconds,
            input_count: job.inputs.len(),
            state: job.state,
            exit_code: job.exit_code,
            report: job.report,
            message: job.message,
        }
    }
}

struct Active {
    id: String,
    cancel: AtomicBool,
    output: Mutex<ScanOutput>,
}

struct Inner {
    store: JobStore,
    active: Option<Arc<Active>>,
    fault: Option<String>,
}

#[derive(Clone)]
pub struct ScanController {
    inner: Arc<Mutex<Inner>>,
    executable: PathBuf,
    cache: Option<PathBuf>,
}

#[derive(Serialize)]
pub struct Status {
    pub worker_available: bool,
    pub active: Option<JobDetails>,
    pub fault: Option<String>,
}

impl ScanController {
    pub fn new(root: PathBuf, executable: PathBuf, cache: Option<PathBuf>) -> Result<Self, String> {
        if !executable.is_absolute() || cache.as_ref().is_some_and(|p| !p.is_absolute()) {
            return Err("Scan worker and cache locations must be absolute.".into());
        }
        Ok(Self {
            inner: Arc::new(Mutex::new(Inner {
                store: JobStore::open(root)?,
                active: None,
                fault: None,
            })),
            executable,
            cache,
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Inner>, String> {
        self.inner
            .lock()
            .map_err(|_| "Scan controller is unavailable; restart Uncopy.".into())
    }

    pub fn worker_available(&self) -> bool {
        cfg!(windows) && self.executable.is_file()
    }

    pub fn start(
        &self,
        inputs: Vec<PathBuf>,
        options: ScanOptions,
        tuning: scan_worker::DecodeTuning,
    ) -> Result<String, String> {
        tuning.validate(&options, self.cache.is_some())?;
        if !self.worker_available() {
            return Err("The matching Windows scan worker is not installed.".into());
        }
        let mut inner = self.lock()?;
        if inner.active.is_some() || inner.fault.is_some() {
            return Err("A scan is active or history finalization needs recovery.".into());
        }
        let job = inner.store.create(inputs, options, tuning)?;
        let plan = inner.store.start(&job.id, self.cache.clone())?;
        let active = Arc::new(Active {
            id: job.id.clone(),
            cancel: AtomicBool::new(false),
            output: Mutex::new(ScanOutput::default()),
        });
        inner.active = Some(active.clone());
        let owner = self.clone();
        let task = active.clone();
        let spawned = thread::Builder::new()
            .name("uncopy-scan".into())
            .spawn(move || {
                let result = scan_worker::run(&owner.executable, &plan, &task.cancel, &task.output);
                let output = task
                    .output
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                // Do not release the lease before cleanup and durable finalization.
                if let Ok(mut inner) = owner.lock() {
                    if let Err(error) = inner.store.finish(&task.id, result, output) {
                        inner.fault = Some(format!("Could not finalize scan history: {error}"));
                    }
                    inner.active = None;
                }
            });
        if let Err(error) = spawned {
            let failure = format!("Could not start scan supervisor: {error}");
            if let Err(error) =
                inner
                    .store
                    .finish(&active.id, Err(failure.clone()), ScanOutput::default())
            {
                inner.fault = Some(format!("Could not finalize scan history: {error}"));
            }
            inner.active = None;
            return Err(failure);
        }
        Ok(job.id)
    }

    pub fn cancel(&self, id: &str) -> Result<(), String> {
        let inner = self.lock()?;
        let active = inner.active.as_ref().ok_or("No scan is active.")?;
        if active.id != id {
            return Err("That scan is not active.".into());
        }
        // Even if recording intent fails, allow the user to stop the worker.
        let recorded = inner.store.request_cancel(id);
        active.cancel.store(true, Ordering::Release);
        recorded.map(|_| ())
    }

    pub fn status(&self) -> Result<Status, String> {
        let inner = self.lock()?;
        let active = match &inner.active {
            Some(active) => {
                let mut record = inner.store.get(&active.id)?;
                record.output = active
                    .output
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                Some(inner.store.details(record))
            }
            None => None,
        };
        Ok(Status {
            worker_available: self.worker_available(),
            active,
            fault: inner.fault.clone(),
        })
    }

    pub fn history(&self) -> Result<Vec<JobSummary>, String> {
        Ok(self
            .lock()?
            .store
            .list()?
            .into_iter()
            .map(JobSummary::from)
            .collect())
    }

    pub fn detail(&self, id: &str) -> Result<JobDetails, String> {
        let inner = self.lock()?;
        let mut record = inner.store.get(id)?;
        if let Some(active) = &inner.active
            && active.id == id
        {
            record.output = active
                .output
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
        }
        Ok(inner.store.details(record))
    }

    pub fn open_evidence(&self, id: &str) -> Result<(Evidence, ReportIdentity, PathBuf), String> {
        self.lock()?.store.open_evidence(id)
    }

    /// Avoid blocking the native window event thread behind report validation.
    pub fn blocks_close(&self) -> bool {
        self.inner
            .try_lock()
            .map_or(true, |inner| inner.active.is_some())
    }
}

/// Resolve only the app-installed sibling, never PATH or report contents.
pub fn sibling_worker(app_executable: &Path) -> Result<PathBuf, String> {
    let dir = app_executable
        .parent()
        .ok_or("Missing application directory.")?;
    Ok(dir.join("uncopy.exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_worker_does_not_create_jobs_or_block_reviews() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("jobs");
        let ctl = ScanController::new(root, dir.path().join("absent.exe"), None).unwrap();
        assert!(
            ctl.start(
                vec![dir.path().to_path_buf()],
                ScanOptions::default(),
                Default::default()
            )
            .is_err()
        );
        assert!(ctl.history().unwrap().is_empty());
        assert!(ctl.status().unwrap().active.is_none());
        assert!(!ctl.blocks_close());
        assert!(ctl.cancel("unknown").is_err());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires matching CLI built by desktop CI"]
    fn real_cli_controller() {
        use std::time::{Duration, Instant};
        let exe = PathBuf::from(std::env::var_os("UNCOPY_SCAN_TEST_CLI").unwrap());
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("empty");
        std::fs::create_dir(&input).unwrap();
        let root = dir.path().join("jobs");
        let ctl = ScanController::new(root.clone(), exe.clone(), None).unwrap();
        let id = ctl
            .start(vec![input], ScanOptions::default(), Default::default())
            .unwrap();
        let began = Instant::now();
        while ctl.status().unwrap().active.is_some() {
            assert!(began.elapsed() < Duration::from_secs(30));
            thread::sleep(Duration::from_millis(50));
        }
        let record = ctl.detail(&id).unwrap().record;
        assert_eq!(record.state, crate::scan_jobs::JobState::Completed);
        let (_, identity, _) = ctl.open_evidence(&id).unwrap();
        assert_eq!(identity.session_key, record.report.unwrap().session_key);
        drop(ctl);
        // A completed record may become visible just before the supervisor
        // drops its final controller clone and releases the history lease.
        let reopened = loop {
            match ScanController::new(root.clone(), exe.clone(), None) {
                Ok(reopened) => break reopened,
                Err(error) => {
                    assert!(began.elapsed() < Duration::from_secs(30), "{error}");
                    thread::sleep(Duration::from_millis(50));
                }
            }
        };
        assert_eq!(reopened.history().unwrap().len(), 1);
        assert!(reopened.open_evidence(&id).is_ok());
    }
}
