#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use uncopy_desktop::{library_input, review_scope, sessions, strict_json};
use uncopy_review::{frame, model};

mod decoder;
mod gallery;
mod inspection;
mod pair_import;
mod report_access;
mod scan_commands;
mod spatial_replay;

use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use tauri::Manager;

#[derive(Serialize)]
struct Opened {
    report: model::Evidence,
    report_id: u32,
    path: String,
    key: String,
    evidence_hash: String,
    saved: Option<sessions::Stored>,
    review_issue: Option<String>,
    nearby_review: Option<Value>,
    warning: Option<String>,
    media: Vec<gallery::Choice>,
}

fn session_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|p| p.join("reviews-v1"))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_report(app: tauri::AppHandle) -> Result<Option<Opened>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Visual evidence", &["json", "gz"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let root = session_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let path = file.path();
        let (report, key, evidence_hash) = library_input::load(path)?;
        let scope = review_scope::ReviewScope::library(&report)?;
        let read = scope.read_saved(&root, &key);
        let saved = read.saved;
        let review_issue = read.issue;
        let mut warning = None;
        let nearby_review = if saved.is_none() && review_issue.is_none() {
            let candidate = path.with_file_name("uncopy-review.json");
            if candidate != path && candidate.is_file() {
                match sessions::read_json(&candidate) {
                    Ok(value) => Some(value),
                    Err(error) => {
                        warning = Some(format!("Nearby review could not be read: {error}"));
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };
        let report_id = report_access::REPORTS.register(path, &evidence_hash, &key, scope)?;
        if review_issue.is_some() {
            report_access::REPORTS.restrict_writes(report_id)?;
        }
        Ok(Some(Opened {
            report,
            report_id,
            path: path.to_string_lossy().into_owned(),
            key,
            evidence_hash,
            saved,
            review_issue,
            nearby_review,
            warning,
            media: Vec::new(),
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
struct OpenedPair {
    report: Value,
    report_id: u32,
    key: String,
    saved: Option<sessions::Stored>,
    review_issue: Option<String>,
}

fn pair_session_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|p| p.join("pair-reviews-v1"))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_pair_report(app: tauri::AppHandle) -> Result<Option<OpenedPair>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Unified pair evidence", &["json"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let root = pair_session_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let (report, key) = pair_import::load(file.path())?;
        let scope = review_scope::ReviewScope::pair(&report)?;
        let read = scope.read_saved(&root, &key);
        let saved = read.saved;
        let review_issue = read.issue;
        let report_id = report_access::REPORTS.register_pair(file.path(), &key, scope)?;
        if review_issue.is_some() {
            report_access::REPORTS.restrict_writes(report_id)?;
        }
        Ok(Some(OpenedPair {
            report,
            report_id,
            key,
            saved,
            review_issue,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn read_pair_review(
    app: tauri::AppHandle,
    report_id: u32,
) -> Result<Option<sessions::Stored>, String> {
    let root = pair_session_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let key = report_access::REPORTS.session_key(report_id, report_access::ReportKind::Pair)?;
        sessions::read(&root, &key)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn save_pair_review(
    app: tauri::AppHandle,
    report_id: u32,
    revision: u64,
    data: Value,
) -> Result<u64, String> {
    let root = pair_session_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        report_access::REPORTS.save_review(
            &root,
            report_id,
            report_access::ReportKind::Pair,
            revision,
            data,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn locate_pair_source(
    expected_hash: String,
    expected_bytes: u64,
) -> Result<Option<gallery::Choice>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Choose source matching the report")
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || {
        gallery::GALLERY
            .register_pair(file.path(), &expected_hash, expected_bytes)
            .map(Some)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn revalidate_pair_sources(
    sources: [gallery::HistoricalBinding; 2],
) -> Result<[String; 2], String> {
    tauri::async_runtime::spawn_blocking(move || {
        gallery::GALLERY.revalidate_pair_sources([&sources[0], &sources[1]])
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn read_review_session(
    app: tauri::AppHandle,
    report_id: u32,
) -> Result<Option<sessions::Stored>, String> {
    let root = session_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let key =
            report_access::REPORTS.session_key(report_id, report_access::ReportKind::Library)?;
        sessions::read(&root, &key)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn save_review_session(
    app: tauri::AppHandle,
    report_id: u32,
    revision: u64,
    data: Value,
) -> Result<u64, String> {
    let root = session_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        report_access::REPORTS.save_review(
            &root,
            report_id,
            report_access::ReportKind::Library,
            revision,
            data,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_reviews() -> Result<Option<Value>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Review JSON", &["json"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || sessions::read_json(file.path()).map(Some))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_verification() -> Result<Option<Value>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Verification sidecar JSON", &["json"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || sessions::read_json(file.path()).map(Some))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn compress_library_report(report_id: u32, expected: String) -> Result<Option<u64>, String> {
    // Refuse unknown/revoked handles even before the native destination picker.
    report_access::REPORTS.resolve(report_id, &expected)?;
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_file_name("uncopy-library.json.gz")
        .add_filter("Compressed visual evidence", &["gz"])
        .save_file()
        .await
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || {
        let source = report_access::REPORTS.resolve(report_id, &expected)?;
        library_input::compress(&source, file.path(), &expected).map(Some)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn forget_report(report_id: u32) {
    report_access::REPORTS.forget(report_id);
}

async fn export_recovery(
    app: tauri::AppHandle,
    report_id: u32,
    kind: report_access::ReportKind,
) -> Result<bool, String> {
    report_access::REPORTS.recovery_key(report_id, kind)?;
    let root = match kind {
        report_access::ReportKind::Library => session_root(&app)?,
        report_access::ReportKind::Pair => pair_session_root(&app)?,
    };
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Save exact recovery copy of unavailable review")
        .set_file_name("uncopy-review-recovery.bak")
        .add_filter("Raw recovery backup", &["bak"])
        .save_file()
        .await
    else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move || {
        let key = report_access::REPORTS.recovery_key(report_id, kind)?;
        sessions::copy_recovery(&root, &key, file.path()).map(|_| true)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn export_library_recovery(app: tauri::AppHandle, report_id: u32) -> Result<bool, String> {
    export_recovery(app, report_id, report_access::ReportKind::Library).await
}
#[tauri::command]
async fn export_pair_recovery(app: tauri::AppHandle, report_id: u32) -> Result<bool, String> {
    export_recovery(app, report_id, report_access::ReportKind::Pair).await
}
#[tauri::command]
async fn export_reviews(data: Value) -> Result<bool, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_file_name("uncopy-review.json")
        .add_filter("Review JSON", &["json"])
        .save_file()
        .await
    else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move || {
        sessions::export(file.path(), &data).map(|()| true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn still(
    source_id: u32,
    seconds: f64,
    transform: String,
    region: Option<model::Region>,
) -> Result<tauri::ipc::Response, String> {
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        // Preserve native pixels up to 4K in either orientation.
        let filter =
            "scale='min(iw,3840)':'min(ih,3840)':force_original_aspect_ratio=decrease,setsar=1";
        gallery::GALLERY.use_verified(source_id, |path| {
            frame::decode(
                path,
                seconds,
                1,
                &format!("{}{filter}", decoder::filters(region, &transform)?),
                &[
                    "-c:v",
                    "png",
                    "-pix_fmt",
                    "rgb24",
                    "-compression_level",
                    "1",
                    "-f",
                    "image2pipe",
                ],
                48 << 20,
                false,
            )
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
async fn thumbnail(
    source_id: u32,
    seconds: f64,
    transform: String,
    region: Option<model::Region>,
) -> Result<tauri::ipc::Response, String> {
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let prefix = decoder::filters(region, &transform)?;
        let filter = format!("{prefix}scale=160:90:force_original_aspect_ratio=decrease,pad=160:90:(ow-iw)/2:(oh-ih)/2");
        gallery::GALLERY.use_verified(source_id, |path| frame::decode(path, seconds, 1, &filter, &["-c:v","mjpeg","-threads","1","-q:v","4","-f","image2pipe"], 256 << 10, false))
    }).await.map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[derive(serde::Deserialize)]
struct Preview {
    session: String,
    lane: usize,
    source_id: u32,
    seconds: f64,
    count: usize,
    step: f64,
    transform: String,
    region: Option<model::Region>,
}

#[tauri::command]
async fn preview(request: Preview) -> Result<tauri::ipc::Response, String> {
    let prefix = decoder::filters(request.region, &request.transform)?;
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let session = request.session;
        let result = gallery::GALLERY.use_verified(request.source_id, |path| {
            decoder::Block {
                session: session.clone(),
                lane: request.lane,
                source_id: request.source_id,
                path: path.into(),
                prefix,
                seconds: request.seconds,
                count: request.count,
                step: request.step,
            }
            .read()
        });
        if result.is_err() {
            decoder::stop(&session);
        }
        result
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn stop_preview(session: String) {
    decoder::stop(&session);
}

#[tauri::command]
async fn frame_times(source_id: u32, seconds: f64) -> Result<Vec<f64>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        gallery::GALLERY.use_verified(source_id, |path| inspection::frame_times(path, seconds))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn audio_clip(
    source_id: u32,
    seconds: f64,
    duration: f64,
) -> Result<tauri::ipc::Response, String> {
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        gallery::GALLERY.use_verified(source_id, |path| {
            inspection::audio_clip(path, seconds, duration)
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
async fn quality(source_id: u32, start: f64, end: f64) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        gallery::GALLERY.use_verified(source_id, |path| {
            let path = PathBuf::from(path);
            if !frame::local_source(&path) {
                return Err("Source is not an available absolute local file.".to_owned());
            }
            let q = uncopy_core::inspect_quality(&path, start, end).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({
                "width": q.width,
                "height": q.height,
                "samples": q.sampled_frames,
                "sharpness": q.sharpness,
                "blockEdges": q.block_edges,
                "factor": q.possible_upscale,
                "grid": q.detail_grid(),
                "transitions": q.transitions,
                "repeated": q.repeated,
            }))
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn choose_library_media(single: bool) -> Result<Vec<gallery::Choice>, String> {
    let picker =
        rfd::AsyncFileDialog::new().set_title("Choose the original local recordings for previews.");
    let files = if single {
        picker.pick_file().await.into_iter().collect()
    } else {
        picker.pick_files().await.unwrap_or_default()
    };
    let paths = files
        .into_iter()
        .map(|file| file.path().to_path_buf())
        .collect();
    tauri::async_runtime::spawn_blocking(move || gallery::GALLERY.register(paths))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn require_library_identities(identities: Vec<(u32, String)>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || gallery::GALLERY.constrain_historical(&identities))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn forget_library_media(ids: Vec<u32>) {
    gallery::GALLERY.forget(&ids);
}

#[tauri::command]
async fn library_playback(ids: [u32; 2]) -> Result<[String; 2], String> {
    tauri::async_runtime::spawn_blocking(move || gallery::GALLERY.playback(ids))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn library_thumbnail(
    app: tauri::AppHandle,
    id: u32,
    job: String,
) -> Result<tauri::ipc::Response, String> {
    let root = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("gallery-v1");
    let bytes =
        tauri::async_runtime::spawn_blocking(move || gallery::GALLERY.thumbnail(id, job, &root))
            .await
            .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn cancel_library_thumbnail(job: String) {
    gallery::GALLERY.cancel(&job);
}

#[tauri::command]
async fn spatial_samples(
    request: spatial_replay::Replay,
) -> Result<Vec<[spatial_replay::Raster; 2]>, String> {
    tauri::async_runtime::spawn_blocking(move || request.render())
        .await
        .map_err(|e| e.to_string())?
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main")
                && let Some(icon) = app.default_window_icon()
            {
                window.set_icon(icon.clone())?;
            }
            Ok(())
        })
        .manage(scan_commands::ScanState::default())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.state::<scan_commands::ScanState>().blocks_close()
            {
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            open_report,
            scan_commands::scan_status,
            scan_commands::scan_history,
            scan_commands::scan_detail,
            scan_commands::start_scan,
            scan_commands::cancel_scan,
            scan_commands::open_scan_report,
            compress_library_report,
            forget_report,
            choose_library_media,
            require_library_identities,
            forget_library_media,
            library_playback,
            library_thumbnail,
            cancel_library_thumbnail,
            open_pair_report,
            spatial_samples,
            read_pair_review,
            save_pair_review,
            locate_pair_source,
            revalidate_pair_sources,
            preview,
            stop_preview,
            still,
            thumbnail,
            frame_times,
            audio_clip,
            quality,
            read_review_session,
            save_review_session,
            import_reviews,
            import_verification,
            export_library_recovery,
            export_pair_recovery,
            export_reviews
        ])
        .run(tauri::generate_context!())
        .expect("could not launch Uncopy");
}
