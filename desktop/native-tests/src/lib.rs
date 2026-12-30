//! Test the actual native backend source without Tauri/WebView dependencies.
//! This is an acceptance harness, not a second implementation or an app build.
#![allow(dead_code)]
use uncopy_review::{frame, model};

#[path = "../../src-tauri/src/decoder.rs"]
mod decoder;
#[path = "../../src-tauri/src/gallery.rs"]
mod gallery;
#[path = "../../src-tauri/src/inspection.rs"]
mod inspection;
#[path = "../../src-tauri/src/library_input.rs"]
pub mod library_input;
#[path = "../../src-tauri/src/pair_import.rs"]
mod pair_import;
#[path = "../../src-tauri/src/report_access.rs"]
mod report_access;
#[path = "../../src-tauri/src/review_scope.rs"]
pub mod review_scope;
#[path = "../../src-tauri/src/scan_controller.rs"]
mod scan_controller;
#[path = "../../src-tauri/src/scan_jobs.rs"]
mod scan_jobs;
#[path = "../../src-tauri/src/scan_worker.rs"]
mod scan_worker;
#[path = "../../src-tauri/src/sessions.rs"]
pub mod sessions;
#[path = "../../src-tauri/src/spatial_replay.rs"]
mod spatial_replay;
#[path = "../../src-tauri/src/strict_json.rs"]
pub mod strict_json;
