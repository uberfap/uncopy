#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[path = "../../../gui/src/frame.rs"]
mod frame;
#[path = "../../../gui/src/model.rs"]
mod model;

#[tauri::command]
async fn open_report() -> Result<Option<model::Evidence>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Visual evidence", &["json"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || model::load(file.path()))
        .await
        .map_err(|e| e.to_string())?
        .map(Some)
}

#[tauri::command]
async fn preview(path: String, seconds: f64) -> Result<tauri::ipc::Response, String> {
    let bytes = tauri::async_runtime::spawn_blocking(move || frame::frame(&path, seconds))
        .await
        .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![open_report, preview])
        .run(tauri::generate_context!())
        .expect("could not launch Uncopy");
}
