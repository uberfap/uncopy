#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[path = "../../../gui/src/frame.rs"]
#[allow(dead_code)] // The legacy GUI uses the fixed-size frame wrapper.
mod frame;
#[path = "../../../gui/src/model.rs"]
mod model;

mod sessions;

use serde::Serialize;
use serde_json::Value;
use std::{fs::File, io::BufReader, path::PathBuf};
use tauri::Manager;

#[derive(Serialize)]
struct Opened {
    report: model::Evidence,
    path: String,
    key: String,
    saved: Option<sessions::Stored>,
    nearby_review: Option<Value>,
    warning: Option<String>,
}

fn session_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map(|p| p.join("reviews-v1")).map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_report(app: tauri::AppHandle) -> Result<Option<Opened>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Visual evidence", &["json"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let root = session_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let path = file.path();
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut reader = sessions::HashReader::new(file);
        let report = model::load_reader(BufReader::new(&mut reader))?;
        let key = reader.finish();
        let saved = sessions::read(&root, &key)?;
        let mut warning = None;
        let nearby_review = if saved.is_none() {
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
        Ok(Some(Opened {
            report,
            path: path.to_string_lossy().into_owned(),
            key,
            saved,
            nearby_review,
            warning,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn save_review_session(app: tauri::AppHandle, key: String, revision: u64, data: Value) -> Result<u64, String> {
    let root = session_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || sessions::save(&root, &key, revision, data))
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
async fn export_reviews(data: Value) -> Result<bool, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_file_name("uncopy-review.json")
        .add_filter("Review JSON", &["json"])
        .save_file()
        .await
    else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move || sessions::export(file.path(), &data).map(|()| true))
        .await
        .map_err(|e| e.to_string())?
}

// Only fixed filters can enter the graph, never text from a report.
fn orientation(transform: &str) -> &'static str {
    match transform {
        "Rotate90Clockwise" => "transpose=clock,",
        "Rotate180" => "hflip,vflip,",
        "Rotate270Clockwise" => "transpose=cclock,",
        "ReflectHorizontal" => "hflip,",
        "ReflectVertical" => "vflip,",
        "ReflectMainDiagonal" => "transpose=clock,hflip,",
        "ReflectAntiDiagonal" => "transpose=clock,vflip,",
        _ => "",
    }
}

#[tauri::command]
async fn still(path: String, seconds: f64, transform: String) -> Result<tauri::ipc::Response, String> {
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        // Preserve native pixels up to 4K in either orientation.
        let filter = "scale='min(iw,3840)':'min(ih,3840)':force_original_aspect_ratio=decrease,setsar=1";
        frame::decode(
            &path, seconds, 1, &format!("{}{filter}", orientation(&transform)),
            &["-c:v", "png", "-pix_fmt", "rgb24", "-compression_level", "1", "-f", "image2pipe"],
            48 << 20, false,
        )
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

fn playback(path: &str, seconds: f64, count: usize, step: f64, transform: &str) -> Result<Vec<u8>, String> {
    if !(1..=4).contains(&count) || !(0.001..=2.0).contains(&step) {
        return Err("Invalid preview cadence.".into());
    }
    let scale = "scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,setsar=1";
    let filter = if count == 1 {
        scale.to_owned()
    } else {
        format!("fps={:.9}:start_time=0:round=near,{scale}", 1.0 / step)
    };
    frame::decode(
        path, seconds, count, &format!("{}{filter}", orientation(transform)),
        &["-pix_fmt", "rgba", "-f", "rawvideo"],
        count * 1280 * 720 * 4, true,
    )
}

#[tauri::command]
async fn preview(path: String, seconds: f64, count: usize, step: f64, transform: String) -> Result<tauri::ipc::Response, String> {
    let bytes = tauri::async_runtime::spawn_blocking(move || playback(&path, seconds, count, step, &transform))
        .await
        .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![open_report, preview, still, save_review_session, import_reviews, export_reviews])
        .run(tauri::generate_context!())
        .expect("could not launch Uncopy");
}
