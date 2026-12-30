//! Durable local scan history. No IPC access or arbitrary output paths.
//! The store's process-wide lease must live until the supervised worker has
//! finished. A new owner never resumes or trusts an interrupted scan.
use crate::{
    library_input,
    scan_worker::{DecodeTuning, ScanOptions, ScanOutput, ScanPlan, WorkerExit, validate_inputs},
    strict_json,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::{Builder, NamedTempFile};
use uncopy_review::model::{CropAdaptiveScope, Evidence};

const SCHEMA: u32 = 1;
const MAX_JOBS: usize = 1024;
const MAX_RECORD: u64 = 512 * 1024;
const REPORT: &str = "evidence.json";
const RECORD: &str = "job.json";
const TUNING: &str = "tuning.json";
const MAX_TUNING: u64 = 4096;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    CancelRequested,
    Completed,
    Incomplete,
    Failed,
    Canceled,
    Interrupted,
}

impl JobState {
    fn unfinished(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::CancelRequested)
    }

    fn reviewable(self) -> bool {
        matches!(self, Self::Completed | Self::Incomplete)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportIdentity {
    pub session_key: String,
    pub evidence_hash: String,
    pub files: usize,
    pub records: usize,
    pub affected_inputs: usize,
    pub suppressed_lookups: usize,
    pub suppressed_rate_groups: usize,
    #[serde(default, skip_serializing_if = "zero_count")]
    pub withheld_fine_motion_runs: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_adaptive: Option<CropAdaptiveScope>,
}

fn zero_count(n: &usize) -> bool {
    *n == 0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JobRecord {
    pub schema: u32,
    pub id: String,
    pub engine_version: String,
    pub created_unix_seconds: u64,
    pub updated_unix_seconds: u64,
    pub inputs: Vec<PathBuf>,
    pub options: ScanOptions,
    pub state: JobState,
    pub report: Option<ReportIdentity>,
    pub exit_code: Option<i32>,
    pub message: String,
    pub output: ScanOutput,
}

#[derive(Clone, Debug, Serialize)]
pub struct JobDetails {
    #[serde(flatten)]
    pub record: JobRecord,
    pub tuning: Option<DecodeTuning>,
    pub tuning_warning: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredTuning {
    schema: u32,
    tuning: DecodeTuning,
}

fn write_tuning(dir: &Path, tuning: DecodeTuning) -> Result<(), String> {
    let bytes =
        serde_json::to_vec(&StoredTuning { schema: 1, tuning }).map_err(|e| e.to_string())?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(TUNING))
        .map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())
}
fn read_tuning(dir: &Path, options: &ScanOptions) -> Result<Option<DecodeTuning>, String> {
    let path = dir.join(TUNING);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.file_type().is_file() || meta.len() > MAX_TUNING {
        return Err("Invalid scan settings record.".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(MAX_TUNING + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_TUNING {
        return Err("Scan settings record exceeds limit.".into());
    }
    let tuning: StoredTuning =
        serde_json::from_value(strict_json::parse(&bytes)?).map_err(|e| e.to_string())?;
    if tuning.schema != 1 {
        return Err("Unsupported scan settings record.".into());
    }
    tuning.tuning.validate(options, true)?;
    Ok(Some(tuning.tuning))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix("job-")
        .is_some_and(|tail| tail.len() == 12 && tail.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn short_message(message: &str) -> String {
    message.chars().take(2048).collect()
}

fn validate_record(record: &JobRecord, id: &str) -> Result<(), String> {
    if record.schema != SCHEMA
        || record.id != id
        || !valid_id(id)
        || record.engine_version.is_empty()
        || record.inputs.is_empty()
        || record.inputs.len() > 128
        || record
            .inputs
            .iter()
            .any(|p| !p.is_absolute() || p.to_str().is_none())
        || !(1..=32).contains(&record.options.workers)
        || record.state.reviewable() != record.report.is_some()
        || record
            .report
            .as_ref()
            .is_some_and(|r| !digest(&r.session_key) || !digest(&r.evidence_hash))
    {
        return Err("Invalid or incompatible scan job record.".into());
    }
    Ok(())
}

fn read_record(dir: &Path, id: &str) -> Result<JobRecord, String> {
    let path = dir.join(RECORD);
    let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !meta.file_type().is_file() || meta.len() > MAX_RECORD {
        return Err("Expected a regular bounded scan job record.".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(MAX_RECORD + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err("Scan job record exceeds limit.".into());
    }
    let record: JobRecord =
        serde_json::from_value(strict_json::parse(&bytes)?).map_err(|e| e.to_string())?;
    validate_record(&record, id)?;
    Ok(record)
}

fn write_record(dir: &Path, record: &JobRecord, create: bool) -> Result<(), String> {
    validate_record(record, &record.id)?;
    let bytes = serde_json::to_vec(record).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err("Scan job record exceeds limit.".into());
    }
    let mut temp = NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    temp.write_all(&bytes).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    if create {
        temp.persist_noclobber(dir.join(RECORD))
            .map_err(|e| e.to_string())?;
    } else {
        temp.persist(dir.join(RECORD)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn inspect_report(path: &Path, engine_version: &str) -> Result<(Evidence, ReportIdentity), String> {
    if !fs::symlink_metadata(path)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_file()
    {
        return Err("Expected a regular job-owned evidence report.".into());
    }
    // Same projection, expanded-size limits and byte identity as Open report.
    let (report, session_key, evidence_hash) = library_input::load(path)?;
    if report.version != engine_version {
        return Err("Report producer version does not match the recorded worker.".into());
    }
    let identity = ReportIdentity {
        session_key,
        evidence_hash,
        files: report.videos.len(),
        records: report.matches.len(),
        affected_inputs: report.incomplete.len(),
        suppressed_lookups: report.suppressed_lookups,
        suppressed_rate_groups: report.suppressed_rate_groups,
        withheld_fine_motion_runs: report.withheld_fine_motion_runs,
        crop_adaptive: report.crop_adaptive,
    };
    Ok((report, identity))
}

/// One owner per app-data root. Keep this value alive while any worker is
/// running, including shutdown cleanup. Never use a report path as a job ID.
pub struct JobStore {
    root: PathBuf,
    _lease: File,
    active: Option<String>,
}

impl JobStore {
    pub fn open(root: PathBuf) -> Result<Self, String> {
        if !root.is_absolute() {
            return Err("Scan history requires an absolute app-data directory.".into());
        }
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("history.lock"))
            .map_err(|e| e.to_string())?;
        lease
            .try_lock()
            .map_err(|e| format!("Scan history is already in use or cannot be locked: {e}"))?;
        let store = Self {
            root,
            _lease: lease,
            active: None,
        };
        // The previous owner no longer holds the lease. A file left behind by
        // a stopped worker is not proof of successful or complete analysis.
        for mut job in store.list()? {
            if job.state.unfinished() {
                job.state = JobState::Interrupted;
                job.updated_unix_seconds = now();
                job.message =
                    "Previous scan session ended before finalization. Report not admitted.".into();
                write_record(&store.dir(&job.id)?, &job, false)?;
            }
        }
        Ok(store)
    }

    fn dir(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_id(id) {
            return Err("Invalid scan job ID.".into());
        }
        let dir = self.root.join(id);
        if !fs::symlink_metadata(&dir)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_dir()
        {
            return Err("Expected a job-owned directory.".into());
        }
        Ok(dir)
    }

    pub fn get(&self, id: &str) -> Result<JobRecord, String> {
        read_record(&self.dir(id)?, id)
    }

    pub fn list(&self) -> Result<Vec<JobRecord>, String> {
        let mut jobs = Vec::new();
        for entry in fs::read_dir(&self.root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let Some(id) = name.to_str() else { continue };
            if !id.starts_with("job-") {
                continue;
            }
            if jobs.len() == MAX_JOBS {
                return Err("Scan history exceeds its job limit. No records removed.".into());
            }
            jobs.push(self.get(id).map_err(|e| format!("{id}: {e}"))?);
        }
        jobs.sort_by(|a, b| {
            b.created_unix_seconds
                .cmp(&a.created_unix_seconds)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(jobs)
    }

    pub fn details(&self, record: JobRecord) -> JobDetails {
        let result = self
            .dir(&record.id)
            .and_then(|dir| read_tuning(&dir, &record.options));
        let (tuning, tuning_warning) = match result {
            Ok(tuning) => (tuning, None),
            Err(error) => (
                None,
                Some(format!("Saved decoder settings unavailable: {error}")),
            ),
        };
        JobDetails {
            record,
            tuning,
            tuning_warning,
        }
    }
    pub fn create(
        &self,
        inputs: Vec<PathBuf>,
        options: ScanOptions,
        tuning: DecodeTuning,
    ) -> Result<JobRecord, String> {
        validate_inputs(&inputs, &options)?;
        tuning.validate(&options, true)?;
        if self.list()?.len() >= MAX_JOBS {
            return Err("Scan history is full. Existing jobs are protected.".into());
        }
        let temporary = Builder::new()
            .prefix(".pending-")
            .rand_bytes(12)
            .tempdir_in(&self.root)
            .map_err(|e| e.to_string())?;
        let suffix = temporary
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|name| name.strip_prefix(".pending-"))
            .ok_or("Could not allocate a scan job ID.")?;
        let id = format!("job-{suffix}");
        let destination = self.root.join(&id);
        if destination.try_exists().map_err(|e| e.to_string())? {
            return Err("Scan job ID collision; existing job protected.".into());
        }
        let timestamp = now();
        let job = JobRecord {
            schema: SCHEMA,
            id,
            engine_version: env!("CARGO_PKG_VERSION").into(),
            created_unix_seconds: timestamp,
            updated_unix_seconds: timestamp,
            inputs,
            options,
            state: JobState::Queued,
            report: None,
            exit_code: None,
            message: "Ready to start.".into(),
            output: ScanOutput::default(),
        };
        write_record(temporary.path(), &job, true)?;
        write_tuning(temporary.path(), tuning)?;
        // Publish the directory only after its complete record is durable.
        // An interruption before rename leaves an unadmitted staging directory,
        // not an apparent corrupt job. The exclusive store lease serializes
        // destination admission among cooperating instances.
        fs::rename(temporary.path(), destination).map_err(|e| e.to_string())?;
        Ok(job)
    }

    /// Persist Running before granting the caller permission to spawn.
    pub fn start(&mut self, id: &str, cache: Option<PathBuf>) -> Result<ScanPlan, String> {
        if self.active.is_some() {
            return Err("Another scan job is active.".into());
        }
        let dir = self.dir(id)?;
        let mut job = read_record(&dir, id)?;
        if job.state != JobState::Queued || job.engine_version != env!("CARGO_PKG_VERSION") {
            return Err("Only a new same-version job may start.".into());
        }
        validate_inputs(&job.inputs, &job.options)?;
        let tuning = read_tuning(&dir, &job.options)?
            .ok_or("Missing requested scan tuning; start a new scan.")?;
        tuning.validate(&job.options, cache.is_some())?;
        let report = dir.join(REPORT);
        if report.try_exists().map_err(|e| e.to_string())? {
            return Err("A job report already exists; it will not be overwritten.".into());
        }
        job.state = JobState::Running;
        job.updated_unix_seconds = now();
        job.message = "Scan worker starting.".into();
        write_record(&dir, &job, false)?;
        self.active = Some(id.to_owned());
        Ok(ScanPlan {
            inputs: job.inputs,
            report,
            cache,
            options: job.options,
            tuning,
        })
    }

    /// Record cancellation intent before the caller signals the worker.
    /// This does not claim that the process tree has stopped.
    pub fn request_cancel(&self, id: &str) -> Result<JobRecord, String> {
        if self.active.as_deref() != Some(id) {
            return Err("That scan job is not active.".into());
        }
        let mut job = self.get(id)?;
        if job.state == JobState::CancelRequested {
            return Ok(job);
        }
        if job.state != JobState::Running {
            return Err("That scan job cannot be canceled.".into());
        }
        job.state = JobState::CancelRequested;
        job.updated_unix_seconds = now();
        job.message = "Cancellation requested; awaiting process-tree cleanup.".into();
        write_record(&self.dir(id)?, &job, false)?;
        Ok(job)
    }

    /// Call only after supervisor cleanup has returned. A valid report with a
    /// nonzero exit or known scope limits is reviewable but incomplete.
    /// Canceled, interrupted and supervisor-failed jobs never auto-admit files.
    pub fn finish(
        &mut self,
        id: &str,
        exit: Result<WorkerExit, String>,
        output: ScanOutput,
    ) -> Result<JobRecord, String> {
        if self.active.as_deref() != Some(id) {
            return Err("That scan job is not active.".into());
        }
        let dir = self.dir(id)?;
        let mut job = read_record(&dir, id)?;
        if !matches!(job.state, JobState::Running | JobState::CancelRequested) {
            return Err("Invalid scan finalization state.".into());
        }
        job.output = output;
        job.updated_unix_seconds = now();
        match exit {
            Ok(WorkerExit::Canceled) => {
                job.state = JobState::Canceled;
                job.message = "Scan canceled; no report admitted.".into();
            }
            Err(error) => {
                job.state = JobState::Failed;
                job.message = short_message(&error);
            }
            Ok(WorkerExit::Exited { success, code }) => {
                job.exit_code = code;
                match inspect_report(&dir.join(REPORT), &job.engine_version) {
                    Ok((_, identity)) => {
                        let complete = success
                            && identity.affected_inputs == 0
                            && identity.suppressed_lookups == 0
                            && identity.suppressed_rate_groups == 0
                            && identity.withheld_fine_motion_runs == 0
                            && !identity
                                .crop_adaptive
                                .is_some_and(CropAdaptiveScope::limited);
                        job.state = if complete {
                            JobState::Completed
                        } else {
                            JobState::Incomplete
                        };
                        job.message = if complete {
                            "Scan finished within the requested profile; visual evidence only."
                                .into()
                        } else {
                            "Reviewable visual evidence with incomplete scope or worker failure."
                                .into()
                        };
                        job.report = Some(identity);
                    }
                    Err(error) => {
                        job.state = JobState::Failed;
                        job.message = short_message(&format!("No valid scan report: {error}"));
                    }
                }
            }
        }
        write_record(&dir, &job, false)?;
        self.active = None;
        Ok(job)
    }

    /// Reopen only an admitted, unchanged report from the job-owned location.
    /// Callers may use its original session key to restore existing reviews.
    pub fn open_evidence(&self, id: &str) -> Result<(Evidence, ReportIdentity, PathBuf), String> {
        let job = self.get(id)?;
        let expected = job.report.ok_or("That scan job has no admitted report.")?;
        let path = self.dir(id)?.join(REPORT);
        let (report, actual) = inspect_report(&path, &job.engine_version)?;
        if actual.session_key != expected.session_key
            || actual.evidence_hash != expected.evidence_hash
        {
            return Err("The job report changed after finalization. It cannot be reopened.".into());
        }
        Ok((report, actual, path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(path: &Path, affected: bool, suppressed: usize) {
        let report = json!({
            "schema_version": 1,
            "visual_evidence_only": true,
            "uncopy_version": env!("CARGO_PKG_VERSION"),
            "sampling_hz": 8,
            "videos": [],
            "matches": [],
            "partial_videos": [],
            "issues": if affected { vec![json!({"path":"synthetic.mp4"})] } else { vec![] },
            "suppressed_lookups": suppressed
        });
        fs::write(path, serde_json::to_vec(&report).unwrap()).unwrap();
    }

    fn create(store: &JobStore, root: &Path) -> JobRecord {
        store
            .create(
                vec![root.to_path_buf()],
                ScanOptions::default(),
                DecodeTuning::default(),
            )
            .unwrap()
    }

    fn exited(success: bool) -> Result<WorkerExit, String> {
        Ok(WorkerExit::Exited {
            success,
            code: Some(if success { 0 } else { 1 }),
        })
    }

    #[test]
    fn history_lease_and_restart_never_admit_interrupted_output() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("jobs");
        let mut store = JobStore::open(root.clone()).unwrap();
        assert!(JobStore::open(root.clone()).is_err());
        let job = create(&store, dir.path());
        let plan = store.start(&job.id, None).unwrap();
        fixture(&plan.report, false, 0);
        let queued = create(&store, dir.path());
        assert!(store.start(&queued.id, None).is_err());
        assert_eq!(
            store.request_cancel(&job.id).unwrap().state,
            JobState::CancelRequested
        );
        drop(store);
        // A crash before publishing a job directory must not block recovery
        // of admitted jobs. Leave the staging directory untouched.
        let pending = root.join(".pending-orphan");
        fs::create_dir(&pending).unwrap();
        let store = JobStore::open(root).unwrap();
        assert_eq!(store.list().unwrap().len(), 2);
        assert!(pending.is_dir());
        assert_eq!(store.get(&job.id).unwrap().state, JobState::Interrupted);
        assert_eq!(store.get(&queued.id).unwrap().state, JobState::Interrupted);
        assert!(plan.report.is_file());
        assert!(store.open_evidence(&job.id).is_err());
        assert!(store.get("../job").is_err());
    }

    #[test]
    fn finished_reports_are_classified_and_bound_to_original_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("jobs");
        let mut store = JobStore::open(root.clone()).unwrap();
        for (success, affected, suppressed, expected) in [
            (true, false, 0, JobState::Completed),
            (false, false, 0, JobState::Incomplete),
            (true, true, 0, JobState::Incomplete),
            (true, false, 10, JobState::Incomplete),
        ] {
            let job = create(&store, dir.path());
            let plan = store.start(&job.id, None).unwrap();
            fixture(&plan.report, affected, suppressed);
            let final_job = store
                .finish(&job.id, exited(success), ScanOutput::default())
                .unwrap();
            assert_eq!(final_job.state, expected);
            let (_, identity, path) = store.open_evidence(&job.id).unwrap();
            assert_eq!(path, plan.report);
            assert!(
                serde_json::to_value(&identity)
                    .unwrap()
                    .get("withheld_fine_motion_runs")
                    .is_none(),
                "ordinary zero-scope histories keep the prior wire shape"
            );
            assert_eq!(
                identity.evidence_hash,
                final_job.report.unwrap().evidence_hash
            );
            let mut file = OpenOptions::new().append(true).open(path).unwrap();
            file.write_all(b"\n").unwrap();
            drop(file);
            assert!(store.open_evidence(&job.id).is_err());
        }
        drop(store);
        let reopened = JobStore::open(root).unwrap();
        assert_eq!(reopened.list().unwrap().len(), 4);
    }

    #[test]
    fn withheld_motion_marks_finished_search_limited_and_is_legacy_compatible() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("jobs");
        let mut store = JobStore::open(root.clone()).unwrap();
        let job = create(&store, dir.path());
        let plan = store.start(&job.id, None).unwrap();
        fixture(&plan.report, false, 0);
        let mut raw: serde_json::Value =
            serde_json::from_slice(&fs::read(&plan.report).unwrap()).unwrap();
        raw["withheld_fine_motion_runs"] = json!(5);
        fs::write(&plan.report, serde_json::to_vec(&raw).unwrap()).unwrap();
        let finished = store
            .finish(&job.id, exited(true), ScanOutput::default())
            .unwrap();
        assert_eq!(finished.state, JobState::Incomplete);
        assert_eq!(
            finished.report.as_ref().unwrap().withheld_fine_motion_runs,
            5
        );
        let (_, identity, _) = store.open_evidence(&job.id).unwrap();
        assert_eq!(identity.withheld_fine_motion_runs, 5);
        drop(store);
        let store = JobStore::open(root).unwrap();
        assert_eq!(
            store
                .get(&job.id)
                .unwrap()
                .report
                .unwrap()
                .withheld_fine_motion_runs,
            5
        );
        let mut identity = serde_json::to_value(identity).unwrap();
        identity
            .as_object_mut()
            .unwrap()
            .remove("withheld_fine_motion_runs");
        assert_eq!(
            serde_json::from_value::<ReportIdentity>(identity)
                .unwrap()
                .withheld_fine_motion_runs,
            0
        );
    }

    #[test]
    fn crop_scope_limitation_survives_history_and_exit_zero() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("jobs");
        let mut store = JobStore::open(root.clone()).unwrap();
        for (unresolved, budget_limited, expected) in [
            (false, false, JobState::Completed),
            (true, false, JobState::Incomplete),
            (true, true, JobState::Incomplete),
            (false, true, JobState::Incomplete),
        ] {
            let job = create(&store, dir.path());
            let plan = store.start(&job.id, None).unwrap();
            fixture(&plan.report, false, 0);
            let mut raw: serde_json::Value =
                serde_json::from_slice(&fs::read(&plan.report).unwrap()).unwrap();
            raw["crop_adaptive"] = json!({"unresolved":unresolved,"budget_limited":budget_limited});
            fs::write(&plan.report, serde_json::to_vec(&raw).unwrap()).unwrap();
            let finished = store
                .finish(&job.id, exited(true), ScanOutput::default())
                .unwrap();
            assert_eq!(finished.state, expected);
            let scope = finished.report.unwrap().crop_adaptive.unwrap();
            assert_eq!(scope.unresolved, unresolved);
            assert_eq!(scope.budget_limited, budget_limited);
        }
        drop(store);
        let reopened = JobStore::open(root).unwrap();
        assert_eq!(
            reopened
                .list()
                .unwrap()
                .iter()
                .filter(|j| j.state == JobState::Incomplete)
                .count(),
            3
        );
    }

    #[test]
    fn requested_decoder_tuning_is_durable_and_old_job_schema_is_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("jobs");
        let mut store = JobStore::open(root.clone()).unwrap();
        let tuning = DecodeTuning {
            decoder_threads: 2,
            stream_grids: true,
            decode_jobs: Some(3),
            resume: false,
        };
        let job = store
            .create(vec![dir.path().into()], ScanOptions::default(), tuning)
            .unwrap();
        let record_path = store.dir(&job.id).unwrap().join(RECORD);
        let wire: serde_json::Value =
            serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        assert!(wire.get("tuning").is_none(), "old job schema unchanged");
        assert_eq!(
            store.details(store.get(&job.id).unwrap()).tuning,
            Some(tuning)
        );
        let plan = store.start(&job.id, None).unwrap();
        assert_eq!(plan.tuning, tuning);
        fixture(&plan.report, false, 0);
        store
            .finish(&job.id, exited(true), ScanOutput::default())
            .unwrap();
        drop(store);
        let store = JobStore::open(root).unwrap();
        let details = store.details(store.get(&job.id).unwrap());
        assert_eq!(details.tuning, Some(tuning));
        assert!(details.tuning_warning.is_none());
        let path = record_path.with_file_name(TUNING);
        fs::remove_file(&path).unwrap();
        let legacy = store.details(store.get(&job.id).unwrap());
        assert!(legacy.tuning.is_none() && legacy.tuning_warning.is_none());
        assert!(store.open_evidence(&job.id).is_ok());
        fs::write(&path, b"broken").unwrap();
        assert!(
            store
                .details(store.get(&job.id).unwrap())
                .tuning_warning
                .is_some()
        );
        assert!(
            store.open_evidence(&job.id).is_ok(),
            "corrupt supplementary settings must not invalidate original evidence"
        );
        assert_eq!(fs::read(path).unwrap(), b"broken");
    }

    #[test]
    fn missing_invalid_or_mismatched_tuning_cannot_start_worker() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = JobStore::open(dir.path().join("jobs")).unwrap();
        let job = create(&store, dir.path());
        let path = store.dir(&job.id).unwrap().join(TUNING);
        fs::remove_file(&path).unwrap();
        assert!(store.start(&job.id, None).is_err());
        fs::write(&path, b"{}").unwrap();
        assert!(store.start(&job.id, None).is_err());
        assert_eq!(store.get(&job.id).unwrap().state, JobState::Queued);
    }

    #[test]
    fn canceled_failed_and_missing_reports_remain_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = JobStore::open(dir.path().join("jobs")).unwrap();
        for (exit, write_report, expected) in [
            (Ok(WorkerExit::Canceled), true, JobState::Canceled),
            (Err("cleanup failure".into()), true, JobState::Failed),
            (exited(true), false, JobState::Failed),
        ] {
            let job = create(&store, dir.path());
            let plan = store.start(&job.id, None).unwrap();
            if write_report {
                fixture(&plan.report, false, 0);
            }
            let finished = store.finish(&job.id, exit, ScanOutput::default()).unwrap();
            assert_eq!(finished.state, expected);
            assert!(finished.report.is_none());
            assert!(store.open_evidence(&job.id).is_err());
            assert!(store.start(&job.id, None).is_err());
        }
    }

    #[test]
    fn corrupt_history_is_preserved_and_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("jobs");
        let store = JobStore::open(root.clone()).unwrap();
        let job = create(&store, dir.path());
        let path = root.join(job.id).join(RECORD);
        drop(store);
        fs::write(&path, b"broken").unwrap();
        assert!(JobStore::open(root).is_err());
        assert_eq!(fs::read(path).unwrap(), b"broken");
    }
}
