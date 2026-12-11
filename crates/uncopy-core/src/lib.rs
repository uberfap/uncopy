//! Duplicate detection for local media libraries.

mod audio;
mod exact;

pub use audio::compare_audio;

pub use exact::{DuplicateGroup, FileSelection, ScanIssue, ScanReport, scan, scan_exact};
