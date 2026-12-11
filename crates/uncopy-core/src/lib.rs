//! Duplicate detection for local media libraries.

mod audio;
mod exact;

pub use audio::compare_audio;

pub use exact::{DuplicateGroup, FileSelection, ScanIssue, ScanReport, scan, scan_exact};

mod video;
pub use video::{VideoReport, VisualMatch, scan_videos};

mod spatial;
pub use spatial::VisualRegion;

mod excerpts;
pub use excerpts::{
    ExcerptReport, ExcerptSampling, IntervalMatch, VisualInterval, VisualRelationship,
    VisualTransform, scan_excerpts, scan_excerpts_with_sampling,
};
