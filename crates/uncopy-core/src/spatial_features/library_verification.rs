//! Independent verification of ranked library offsets on the native PTS timeline.
//! Resolve file IDs against the same source inventory used to build the pages.
use super::{
    library::{Candidate, Shortlist},
    native_refinement::{
        AutoNativeReport, refine_native_auto, refine_native_auto_with_dense,
        refine_native_auto_with_pool,
    },
    sketches::{PageKey, SketchPage},
    timestamps::{
        MAX_NATIVE_FRAMES, TimestampedFrame, decode_target_window, decode_timestamped_spatial_batch,
    },
};
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Exact timestamp on FFmpeg's normalized filter timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeTime {
    pub pts: i64,
    pub time_base_num: u32,
    pub time_base_den: u32,
}

fn times(frames: &[TimestampedFrame]) -> Vec<NativeTime> {
    frames
        .iter()
        .map(|f| NativeTime {
            pts: f.pts,
            time_base_num: f.time_base_num,
            time_base_den: f.time_base_den,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Verified,
    /// At least one full temporal assignment was evaluated, none passed.
    Rejected,
    /// No complete monotonic timing assignment within the search bounds.
    Unaligned,
}

/// The target indices in each refinement refer to this window's timestamps.
/// Model diagnostics include alternative alignments and failed strict checks.
#[derive(Debug, PartialEq)]
pub struct WindowEvidence {
    pub seek_seconds: f64,
    pub target_times: Vec<NativeTime>,
    pub refinement: AutoNativeReport,
}

impl WindowEvidence {
    pub fn verdict(&self) -> Verdict {
        if self.refinement.best.is_some() {
            Verdict::Verified
        } else if self
            .refinement
            .models
            .iter()
            .any(|model| model.report.distinct_alignments > 0)
        {
            Verdict::Rejected
        } else {
            Verdict::Unaligned
        }
    }
}

#[derive(Debug)]
pub enum Outcome {
    Checked(Box<WindowEvidence>),
    Unavailable(io::Error),
    DecodeFailed(io::Error),
    RefinementFailed(io::Error),
    BudgetSkipped,
}

#[derive(Clone, Copy, Debug)]
pub struct VerificationLimits {
    /// 0–256 attempts in shortlist order. Failures consume the budget.
    pub attempts: usize,
    /// Maximum dense target frames per attempt, up to 256.
    pub target_frames: usize,
}

#[derive(Debug, Default)]
pub struct VerificationStats {
    pub verified: usize,
    pub rejected: usize,
    pub unaligned: usize,
    pub failed: usize,
    pub skipped: usize,
    pub target_frames: usize,
    pub shorter_windows: usize,
    pub target_decode: Duration,
    pub refinement: Duration,
}

/// Reuse one sparse native query across multiple target windows. The caller
/// must bind the page and path to the same current media and raster profile.
pub struct NativeQuery {
    key: PageKey,
    origin: f64,
    size: usize,
    frames: Vec<TimestampedFrame>,
}

#[derive(Clone, Copy)]
enum Fallback {
    None,
    Dense,
    Pool,
}

impl NativeQuery {
    pub fn decode(path: &Path, page: &SketchPage, size: usize) -> io::Result<Self> {
        let count = page.sample_count();
        if !(5..=32).contains(&count) {
            return Err(io::Error::other("invalid native query length"));
        }
        let origin = page.origin_seconds();
        let frames = decode_timestamped_spatial_batch(path, origin, count, size)?;
        Ok(Self {
            key: page.key(),
            origin,
            size,
            frames,
        })
    }

    pub fn query_times(&self) -> Vec<NativeTime> {
        times(&self.frames)
    }

    /// Stream one result per candidate without retaining a library of
    /// decoded rasters or model reports. Invalid schedules fail before I/O.
    /// Individual failures are reported to the callback and do not stop
    /// later attempts. Only a verified outcome supplies positive evidence.
    pub fn verify(
        &self,
        shortlist: &Shortlist,
        limits: VerificationLimits,
        resolve: impl FnMut(u64) -> io::Result<PathBuf>,
        observe: impl FnMut(&Candidate, Outcome),
    ) -> io::Result<VerificationStats> {
        self.verify_inner(shortlist, limits, resolve, observe, Fallback::None)
    }

    /// Experimental direct-registration fallback. Identical successful
    /// baseline outcomes are preserved. The fallback runs only on misses.
    pub fn verify_with_dense(
        &self,
        shortlist: &Shortlist,
        limits: VerificationLimits,
        resolve: impl FnMut(u64) -> io::Result<PathBuf>,
        observe: impl FnMut(&Candidate, Outcome),
    ) -> io::Result<VerificationStats> {
        self.verify_inner(shortlist, limits, resolve, observe, Fallback::Dense)
    }

    /// Experimental multi-anchor descriptor fallback, independent of dense
    /// registration. Successful baseline evidence is returned unchanged.
    pub fn verify_with_pool(
        &self,
        shortlist: &Shortlist,
        limits: VerificationLimits,
        resolve: impl FnMut(u64) -> io::Result<PathBuf>,
        observe: impl FnMut(&Candidate, Outcome),
    ) -> io::Result<VerificationStats> {
        self.verify_inner(shortlist, limits, resolve, observe, Fallback::Pool)
    }

    fn verify_inner(
        &self,
        shortlist: &Shortlist,
        limits: VerificationLimits,
        mut resolve: impl FnMut(u64) -> io::Result<PathBuf>,
        mut observe: impl FnMut(&Candidate, Outcome),
        fallback: Fallback,
    ) -> io::Result<VerificationStats> {
        if shortlist.query_key != Some(self.key)
            || limits.attempts > 256
            || !(self.frames.len()..=MAX_NATIVE_FRAMES).contains(&limits.target_frames)
            || shortlist.candidates.len() > 4096
            || shortlist.candidates.iter().any(|c| {
                !c.target_seconds.is_finite()
                    || c.target_seconds < 0.0
                    || c.target_seconds - self.origin != c.approximate_offset_seconds
            })
        {
            return Err(io::Error::other("invalid native verification request"));
        }
        let mut stats = VerificationStats::default();
        for (i, candidate) in shortlist.candidates.iter().enumerate() {
            let outcome = if i >= limits.attempts {
                Outcome::BudgetSkipped
            } else {
                match resolve(candidate.file) {
                    Ok(path) => {
                        self.check(&path, candidate, limits.target_frames, &mut stats, fallback)
                    }
                    Err(error) => Outcome::Unavailable(error),
                }
            };
            match &outcome {
                Outcome::Checked(window) => match window.verdict() {
                    Verdict::Verified => stats.verified += 1,
                    Verdict::Rejected => stats.rejected += 1,
                    Verdict::Unaligned => stats.unaligned += 1,
                },
                Outcome::BudgetSkipped => stats.skipped += 1,
                _ => stats.failed += 1,
            }
            observe(candidate, outcome);
        }
        Ok(stats)
    }

    fn check(
        &self,
        path: &Path,
        candidate: &Candidate,
        limit: usize,
        stats: &mut VerificationStats,
        fallback: Fallback,
    ) -> Outcome {
        let offset = candidate.approximate_offset_seconds;
        let seek = (self.frames[0].seconds() + offset - 0.125).max(0.0);
        let started = Instant::now();
        let target = decode_target_window(path, seek, limit, self.size);
        stats.target_decode += started.elapsed();
        let target = match target {
            Ok(frames) => frames,
            Err(error) => return Outcome::DecodeFailed(error),
        };
        stats.target_frames += target.len();
        stats.shorter_windows += usize::from(target.len() < limit);
        let started = Instant::now();
        let result = match fallback {
            Fallback::None => refine_native_auto(&self.frames, &target, offset),
            Fallback::Dense => refine_native_auto_with_dense(&self.frames, &target, offset),
            Fallback::Pool => refine_native_auto_with_pool(&self.frames, &target, offset),
        };
        stats.refinement += started.elapsed();
        match result {
            Ok(refinement) => Outcome::Checked(Box::new(WindowEvidence {
                seek_seconds: seek,
                target_times: times(&target),
                refinement,
            })),
            Err(error) => Outcome::RefinementFailed(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial_features::{SpatialFrame, parse_pgm_batch, parse_pgm_window};

    #[test]
    fn shorter_windows_require_intact_rasters_and_respect_the_cap() {
        let frame = b"P5\n2 1\n255\nAB";
        assert!(parse_pgm_batch(frame, 2, 64).is_err());
        assert_eq!(parse_pgm_window(frame, 2, 64).unwrap().len(), 1);
        assert!(parse_pgm_window(&[], 2, 64).is_err());
        assert!(parse_pgm_window(&frame.repeat(2), 1, 64).is_err());
        let mut partial = frame.repeat(2);
        partial.pop();
        assert!(parse_pgm_window(&partial, 2, 64).is_err());
    }

    #[test]
    fn validate_before_io_and_count_unavailable_and_skipped_separately() {
        let query = NativeQuery {
            key: PageKey::from_bytes([1; 32]),
            origin: 1.0,
            size: 64,
            frames: (0..5)
                .map(|i| TimestampedFrame {
                    pts: i + 4,
                    time_base_num: 1,
                    time_base_den: 4,
                    frame: SpatialFrame::new(1, 1, vec![0]).unwrap(),
                })
                .collect(),
        };
        let candidate = Candidate {
            file: 7,
            page_key: query.key,
            page_start_index: 0,
            consistency_score: None,
            target_seconds: 0.5,
            approximate_offset_seconds: -0.5,
            descriptor_score: 1,
            coarse_score: 1,
            file_rank: 1,
        };
        let mut list = Shortlist {
            query_key: Some(query.key),
            candidates: vec![candidate; 3],
            ..Default::default()
        };
        let limits = VerificationLimits {
            attempts: 2,
            target_frames: 20,
        };
        let mut calls = 0;
        let mut results = Vec::new();
        let stats = query
            .verify(
                &list,
                limits,
                |_| {
                    calls += 1;
                    Err(io::ErrorKind::NotFound.into())
                },
                |_, outcome| results.push(outcome),
            )
            .unwrap();
        assert_eq!(calls, 2);
        assert_eq!((stats.failed, stats.skipped, stats.rejected), (2, 1, 0));
        assert!(matches!(results[0], Outcome::Unavailable(_)));
        assert!(matches!(results[2], Outcome::BudgetSkipped));
        list.candidates[2].approximate_offset_seconds = f64::NAN;
        let result = query.verify(&list, limits, |_| unreachable!(), |_, _| unreachable!());
        assert!(result.is_err());
    }
}
