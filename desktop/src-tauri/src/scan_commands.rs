//! Native scan entrypoints. Paths are obtained from the OS picker, never
//! supplied by the WebView, and output locations belong to the job store.
use crate::{Opened, session_root};
use serde::Deserialize;
use std::sync::Mutex;
use tauri::Manager;
use uncopy_desktop::{
    scan_controller::{JobSummary, ScanController, Status, sibling_worker},
    scan_jobs::{JobDetails, JobState},
    scan_worker::{DecodeTuning, ScanOptions},
};

#[derive(Default)]
pub struct ScanState(Mutex<Option<ScanController>>);

impl ScanState {
    pub fn blocks_close(&self) -> bool {
        self.0.try_lock().map_or(true, |controller| {
            controller
                .as_ref()
                .is_some_and(ScanController::blocks_close)
        })
    }

    fn controller(&self, app: &tauri::AppHandle) -> Result<ScanController, String> {
        let mut guard = self.0.lock().map_err(|_| "Scan state unavailable.")?;
        if let Some(controller) = guard.as_ref() {
            return Ok(controller.clone());
        }
        let root = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("scan-jobs-v1");
        let cache = app
            .path()
            .app_cache_dir()
            .map_err(|e| e.to_string())?
            .join("scan-fingerprints-v1");
        let executable = sibling_worker(&std::env::current_exe().map_err(|e| e.to_string())?)?;
        let controller = ScanController::new(root, executable, Some(cache))?;
        *guard = Some(controller.clone());
        Ok(controller)
    }
}

async fn with_controller<T: Send + 'static>(
    app: tauri::AppHandle,
    work: impl FnOnce(ScanController) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let controller = app.state::<ScanState>().controller(&app)?;
        work(controller)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    Files,
    Folder,
}

#[tauri::command]
pub async fn scan_status(app: tauri::AppHandle) -> Result<Status, String> {
    with_controller(app, |controller| controller.status()).await
}

#[tauri::command]
pub async fn scan_history(app: tauri::AppHandle) -> Result<Vec<JobSummary>, String> {
    with_controller(app, |controller| controller.history()).await
}

#[tauri::command]
pub async fn scan_detail(app: tauri::AppHandle, id: String) -> Result<JobDetails, String> {
    with_controller(app, move |controller| controller.detail(&id)).await
}

#[tauri::command]
pub async fn start_scan(
    app: tauri::AppHandle,
    kind: InputKind,
    options: ScanOptions,
    tuning: Option<DecodeTuning>,
) -> Result<Option<String>, String> {
    let tuning = tuning.unwrap_or_default();
    tuning.validate(&options, true)?;
    // Refuse to show a picker if the trusted worker is unavailable. The
    // controller rechecks active state after the picker returns.
    let ready = with_controller(app.clone(), |controller| {
        let status = controller.status()?;
        Ok(status.worker_available && status.active.is_none() && status.fault.is_none())
    })
    .await?;
    if !ready {
        return Err("Scan worker unavailable, busy, or history requires recovery.".into());
    }
    let picker = rfd::AsyncFileDialog::new().set_title("Choose media to analyze read-only");
    let files = match kind {
        InputKind::Files => picker.pick_files().await.unwrap_or_default(),
        InputKind::Folder => picker.pick_folder().await.into_iter().collect(),
    };
    if files.is_empty() {
        return Ok(None);
    }
    let inputs = files.iter().map(|file| file.path().to_path_buf()).collect();
    with_controller(app, move |controller| {
        controller.start(inputs, options, tuning).map(Some)
    })
    .await
}

#[tauri::command]
pub async fn cancel_scan(app: tauri::AppHandle, id: String) -> Result<(), String> {
    with_controller(app, move |controller| controller.cancel(&id)).await
}

#[tauri::command]
pub async fn open_scan_report(app: tauri::AppHandle, id: String) -> Result<Opened, String> {
    let root = session_root(&app)?;
    with_controller(app, move |controller| {
        let job = controller.detail(&id)?.record;
        let (report, identity, path) = controller.open_evidence(&id)?;
        let scope=crate::review_scope::ReviewScope::library(&report)?;
        let read=scope.read_saved(&root,&identity.session_key);
        let saved=read.saved;
        let review_issue=read.issue;
        let warning = (job.state == JobState::Incomplete).then(|| {
            "This scan produced incomplete visual evidence. Review its diagnostics in Scan history; absence of a match is not proof of unrelated content.".into()
        });
        let path_label=path.to_str().ok_or("Invalid report path.")?.to_owned();
        let media = crate::gallery::GALLERY.register_scan(&job.inputs, &report)?;
        let report_id=match crate::report_access::REPORTS.register(&path,&identity.evidence_hash,&identity.session_key,scope){
            Ok(id)=>id,
            Err(error)=>{
                crate::gallery::GALLERY.forget(&media.iter().map(|item|item.id).collect::<Vec<_>>());
                return Err(error);
            }
        };
        if review_issue.is_some(){
            if let Err(error)=crate::report_access::REPORTS.restrict_writes(report_id){
                crate::report_access::REPORTS.forget(report_id);
                crate::gallery::GALLERY.forget(&media.iter().map(|item|item.id).collect::<Vec<_>>());
                return Err(error);
            }
        }
        Ok(Opened {
            report,
            report_id,
            path: path_label,
            key: identity.session_key,
            evidence_hash: identity.evidence_hash,
            saved,
            review_issue,
            nearby_review: None,
            warning,
            media,
        })
    })
    .await
}
