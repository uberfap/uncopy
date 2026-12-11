//! Duplicate detection for local media libraries.

mod exact;

pub use exact::{DuplicateGroup, FileSelection, ScanIssue, ScanReport, scan, scan_exact};
