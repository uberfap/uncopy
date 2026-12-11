//! Duplicate detection for local media libraries.

mod exact;

pub use exact::{DuplicateGroup, ScanIssue, ScanReport, scan_exact};
