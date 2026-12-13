//! Explicit bounded pairwise spatial search with native evidence.
//! The caller selects schedules and a private cache, not a whole-library
//! scan. No conversion of sampled native timestamps to continuous coverage.
use super::{
    cache::ScheduledWindow,
    inventory::SpatialInventory,
    library::{self, Candidate, Limits, Shortlist, TargetPage},
    library_verification::{
        NativeQuery, NativeTime, Outcome, VerificationLimits, VerificationStats,
    },
    sketches::SketchPage,
};
use crate::excerpts::content_identity;
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    PostingBaseline,
    SequenceDense,
}

#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub query_start: f64,
    pub query_samples: usize,
    pub target_start: f64,
    pub target_samples: usize,
    pub raster_size: usize,
    pub attempts: usize,
    pub target_frames: usize,
    pub profile: Profile,
}

#[derive(Debug)]
pub struct Attempt {
    pub candidate: Candidate,
    pub outcome: Outcome,
}

/// Source-bound snapshot of approximate retrieval and independent native
/// verification. The original reports retain geometry, time bases, target
/// assignments and failed diagnostics. Absence of a hit is inconclusive.
#[derive(Debug)]
pub struct PairSearch {
    query: PathBuf,
    target: PathBuf,
    query_digest: [u8; 32],
    target_digest: [u8; 32],
    request: Request,
    pub query_times: Vec<NativeTime>,
    pub shortlist: Shortlist,
    pub attempts: Vec<Attempt>,
    pub stats: VerificationStats,
}

impl PairSearch {
    pub fn query(&self) -> &Path {
        &self.query
    }

    pub fn target(&self) -> &Path {
        &self.target
    }

    pub fn query_digest(&self) -> [u8; 32] {
        self.query_digest
    }

    pub fn target_digest(&self) -> [u8; 32] {
        self.target_digest
    }

    pub fn request(&self) -> Request {
        self.request
    }

    pub fn revalidate(&self) -> io::Result<()> {
        if content_identity(&self.query)?.hash_key() != self.query_digest
            || content_identity(&self.target)?.hash_key() != self.target_digest
        {
            return Err(io::Error::other("spatial pair source changed"));
        }
        Ok(())
    }
}

fn validate(request: Request) -> io::Result<(ScheduledWindow, ScheduledWindow)> {
    if !(5..=32).contains(&request.query_samples)
        || !(request.query_samples..=4096).contains(&request.target_samples)
        || !(1..=32).contains(&request.attempts)
        || !(request.query_samples..=256).contains(&request.target_frames)
    {
        return Err(io::Error::other("invalid bounded pair search request"));
    }
    Ok((
        ScheduledWindow::new(
            request.query_start,
            request.query_samples,
            request.raster_size,
            64,
        )?,
        ScheduledWindow::new(
            request.target_start,
            request.target_samples,
            request.raster_size,
            64,
        )?,
    ))
}

/// Explicit research adapter. Up to 4096 target samples and 32 native
/// attempts; no automatic search over every file or track. Both profiles
/// retain strict native checks. Cache writes are limited to the caller's
/// private trusted cache. Source hashes are checked before and after.
pub fn search(
    query: &Path,
    target: &Path,
    cache: &Path,
    request: Request,
) -> io::Result<PairSearch> {
    let (query_grid, target_grid) = validate(request)?;
    let query = query.canonicalize()?;
    let target = target.canonicalize()?;
    if query == target || !query.is_file() || !target.is_file() {
        return Err(io::Error::other("expected distinct regular media files"));
    }
    let query_identity = content_identity(&query)?;
    let target_identity = content_identity(&target)?;
    let inventory = SpatialInventory::open(cache)?;
    let q = inventory.prepare_fixed_sketch_only(&query, query_grid)?;
    let t = inventory.prepare_fixed_sketch_only(&target, target_grid)?;
    if q.pages.len() != 1 {
        return Err(io::Error::other("expected one spatial query page"));
    }
    let page = SketchPage::load(cache, q.pages[0])?;
    let pages = t.pages.iter().map(|&key| {
        Ok(TargetPage {
            file: 1,
            page: SketchPage::load(cache, key)?,
        })
    });
    let limits = Limits {
        shard_pages: 8,
        per_file: request.attempts,
        global: request.attempts,
        workers: 1,
    };
    let (mut shortlist, _) = match request.profile {
        Profile::PostingBaseline => library::shortlist_fixed(&page, pages, limits, None)?,
        Profile::SequenceDense => library::shortlist_sequence(&page, pages, limits)?,
    };
    if request.profile == Profile::PostingBaseline {
        shortlist.prioritize(&page, |key| SketchPage::load(cache, key))?;
    }
    let native = NativeQuery::decode(&query, &page, request.raster_size)?;
    let query_times = native.query_times();
    let budget = VerificationLimits {
        attempts: request.attempts,
        target_frames: request.target_frames,
    };
    let mut attempts = Vec::new();
    let resolve = |file| {
        if file == 1 {
            Ok(target.clone())
        } else {
            Err(io::Error::other("unexpected spatial target identity"))
        }
    };
    let observe = |candidate: &Candidate, outcome| {
        attempts.push(Attempt {
            candidate: candidate.clone(),
            outcome,
        });
    };
    let stats = match request.profile {
        Profile::PostingBaseline => native.verify(&shortlist, budget, resolve, observe)?,
        Profile::SequenceDense => native.verify_with_dense(&shortlist, budget, resolve, observe)?,
    };
    q.source.revalidate(&query)?;
    t.source.revalidate(&target)?;
    if content_identity(&query)? != query_identity || content_identity(&target)? != target_identity
    {
        return Err(io::Error::other("spatial pair changed during analysis"));
    }
    Ok(PairSearch {
        query,
        target,
        query_digest: query_identity.hash_key(),
        target_digest: target_identity.hash_key(),
        request,
        query_times,
        shortlist,
        attempts,
        stats,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_budgets_are_rejected_before_io() {
        let request = Request {
            query_start: 0.0,
            query_samples: 20,
            target_start: 0.0,
            target_samples: 40,
            raster_size: 64,
            attempts: 4,
            target_frames: 128,
            profile: Profile::SequenceDense,
        };
        assert!(validate(request).is_ok());
        for bad in [
            Request {
                query_samples: 4,
                ..request
            },
            Request {
                target_samples: 4097,
                ..request
            },
            Request {
                attempts: 33,
                ..request
            },
            Request {
                target_frames: 19,
                ..request
            },
            Request {
                query_start: f64::NAN,
                ..request
            },
        ] {
            assert!(validate(bad).is_err());
        }
    }
}
