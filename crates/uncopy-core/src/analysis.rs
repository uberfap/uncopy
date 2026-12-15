//! One explicit pair, independent analysis stages and original provenance.
//! No automatic deletion, exhaustive-match guarantee or new legacy format.
use crate::{
    AudioProgress, AudioSearchOptions, AudioSearchReport, CacheValidation, DecodeOptions,
    ExcerptOptions, ExcerptReport, ScanExecution, ScanProgress, ScanReport, audio_tracks,
    excerpts::{content_identity, content_snapshot},
    pair_analysis::{self, PairAnalysis},
    scan_audio_intervals_with_progress, scan_excerpts_with_decoder,
    spatial_features::pair_search::{self, PairSearch},
    track_analysis, tracks,
};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug)]
pub struct SpatialOptions<'a> {
    /// Private cache controlled by the caller.
    pub cache: &'a Path,
    pub request: pair_search::Request,
}

/// Stages are explicit. Default performs only exact comparison; callers
/// choose slower approximate matching, probing or spatial research.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    pub exact: bool,
    pub visual: Option<ExcerptOptions>,
    /// Reuse the ordinary library fingerprint cache, with strict source validation.
    pub visual_cache: Option<&'a Path>,
    pub visual_decoder: DecodeOptions,
    /// Independent file workers for visual analysis (1–32).
    pub visual_jobs: usize,
    pub audio: bool,
    /// Reuse the acoustic interval fingerprint cache, with strict validation.
    pub audio_cache: Option<&'a Path>,
    pub audio_workers: usize,
    pub tracks: bool,
    /// Also inventory and compare full decoded audio streams.
    pub audio_track_limit: Option<usize>,
    pub spatial: Option<SpatialOptions<'a>>,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            exact: true,
            visual: None,
            visual_cache: None,
            visual_decoder: DecodeOptions::default(),
            visual_jobs: 1,
            audio: false,
            audio_cache: None,
            audio_workers: 1,
            tracks: false,
            audio_track_limit: None,
            spatial: None,
        }
    }
}

/// Owned source-bound results. Probe and spatial failures are retained
/// independently, not silently replaced by empty successful reports.
#[derive(Debug)]
pub struct Analysis {
    left: PathBuf,
    right: PathBuf,
    left_digest: [u8; 32],
    right_digest: [u8; 32],
    byte_lengths: (u64, u64),
    audio_track_limit: Option<usize>,
    spatial_request: Option<pair_search::Request>,
    exact: Option<ScanReport>,
    visual: Option<ExcerptReport>,
    audio: Option<AudioSearchReport>,
    left_tracks: Option<io::Result<tracks::Inventory>>,
    right_tracks: Option<io::Result<tracks::Inventory>>,
    spatial: Option<io::Result<PairSearch>>,
    audio_tracks: Option<io::Result<audio_tracks::Report>>,
}

impl Analysis {
    pub fn left(&self) -> &Path {
        &self.left
    }

    pub fn right(&self) -> &Path {
        &self.right
    }

    pub fn digests(&self) -> ([u8; 32], [u8; 32]) {
        (self.left_digest, self.right_digest)
    }

    pub fn byte_lengths(&self) -> (u64, u64) {
        self.byte_lengths
    }

    pub fn audio_track_limit(&self) -> Option<usize> {
        self.audio_track_limit
    }

    pub fn exact(&self) -> Option<&ScanReport> {
        self.exact.as_ref()
    }

    pub fn visual(&self) -> Option<&ExcerptReport> {
        self.visual.as_ref()
    }

    pub fn audio(&self) -> Option<&AudioSearchReport> {
        self.audio.as_ref()
    }

    pub fn left_tracks(&self) -> Option<&io::Result<tracks::Inventory>> {
        self.left_tracks.as_ref()
    }

    pub fn right_tracks(&self) -> Option<&io::Result<tracks::Inventory>> {
        self.right_tracks.as_ref()
    }

    pub fn spatial_request(&self) -> Option<pair_search::Request> {
        self.spatial_request
    }

    pub fn spatial(&self) -> Option<&io::Result<PairSearch>> {
        self.spatial.as_ref()
    }

    pub fn audio_tracks(&self) -> Option<&io::Result<audio_tracks::Report>> {
        self.audio_tracks.as_ref()
    }

    pub fn revalidate(&self) -> io::Result<()> {
        if content_identity(&self.left)?.hash_key() != self.left_digest
            || content_identity(&self.right)?.hash_key() != self.right_digest
        {
            return Err(io::Error::other("analysis source changed"));
        }
        Ok(())
    }

    /// Build a borrowed pair view, preserving the original report indices.
    /// This revalidates the current files. Spatial results are available
    /// separately; sparse points are not converted into continuous coverage.
    pub fn pair(&self) -> io::Result<PairAnalysis<'_>> {
        self.revalidate()?;
        pair_analysis::analyze_pair(
            &self.left,
            &self.right,
            self.exact.as_ref(),
            self.visual.as_ref(),
            self.audio.as_ref(),
        )
    }

    /// None means probing was not requested. An error means a requested
    /// inventory was unavailable or stale, not that tracks were absent.
    pub fn track_comparison(&self) -> io::Result<Option<track_analysis::Comparison<'_>>> {
        // Successful inventories are bound to these canonical paths,
        // lengths and digests at construction. compare() rehashes both
        // sources itself immediately before producing its findings.
        if let (Some(Ok(left)), Some(Ok(right))) = (&self.left_tracks, &self.right_tracks) {
            return track_analysis::compare(left, right).map(Some);
        }
        self.revalidate()?;
        if self.left_tracks.is_none() && self.right_tracks.is_none() {
            Ok(None)
        } else {
            Err(io::Error::other(
                "track inventory unavailable; inspect probe results",
            ))
        }
    }
}

/// Run only the requested stages for two distinct regular local files.
/// Hash both files before and after the entire analysis. This detects
/// ordinary concurrent modifications, not an adversarial transient edit
/// restored before the final hash. Reported issues and budgets still
/// constrain evidence, even when both content hashes remain unchanged.
pub fn analyze(left: &Path, right: &Path, options: Options<'_>) -> io::Result<Analysis> {
    analyze_inner(left, right, options, None)
}

/// Forward stage transitions and the original matcher progress events.
/// Visual events can be emitted from decoder workers.
#[derive(Clone, Debug)]
pub enum Progress {
    Stage(&'static str),
    Visual(ScanProgress),
    Audio(AudioProgress),
}

pub fn analyze_with_progress(
    left: &Path,
    right: &Path,
    options: Options<'_>,
    observer: &(dyn Fn(Progress) + Sync),
) -> io::Result<Analysis> {
    analyze_inner(left, right, options, Some(observer))
}

fn analyze_inner(
    left: &Path,
    right: &Path,
    options: Options<'_>,
    observer: Option<&(dyn Fn(Progress) + Sync)>,
) -> io::Result<Analysis> {
    let stage = |name| {
        if let Some(observer) = observer {
            observer(Progress::Stage(name));
        }
    };
    if options
        .audio_track_limit
        .is_some_and(|limit| !(1..=audio_tracks::MAX_TRACKS_PER_SIDE).contains(&limit))
    {
        return Err(io::Error::other("invalid audio track budget"));
    }
    if !(1..=32).contains(&options.visual_jobs) || !(1..=8).contains(&options.audio_workers) {
        return Err(io::Error::other("invalid pair worker count"));
    }
    let left = left.canonicalize()?;
    let right = right.canonicalize()?;
    if left == right || !left.is_file() || !right.is_file() {
        return Err(io::Error::other("expected distinct regular media files"));
    }
    stage("Hash source files");
    let (before_left, left_meta) = content_snapshot(&left)?;
    let (before_right, right_meta) = content_snapshot(&right)?;
    let paths = [&left, &right];
    let exact = options.exact.then(|| {
        stage("Exact comparison");
        crate::exact::hashed_pair([
            (&left, &left_meta, before_left.hash_key()),
            (&right, &right_meta, before_right.hash_key()),
        ])
    });
    let visual = options.visual.map(|config| {
        stage("Visual intervals");
        let progress = |event| {
            if let Some(observer) = observer {
                observer(Progress::Visual(event));
            }
        };
        scan_excerpts_with_decoder(
            paths,
            config,
            options.visual_cache,
            CacheValidation::Strict,
            ScanExecution {
                jobs: options.visual_jobs,
                progress: observer.map(|_| &progress as &crate::ProgressObserver<'_>),
            },
            options.visual_decoder,
        )
    });
    let audio = options.audio.then(|| {
        stage("Acoustic intervals");
        scan_audio_intervals_with_progress(
            paths,
            AudioSearchOptions {
                cache_dir: options.audio_cache,
                workers: options.audio_workers,
                validation: CacheValidation::Strict,
                ..Default::default()
            },
            |event| {
                if let Some(observer) = observer {
                    observer(Progress::Audio(event));
                }
            },
        )
    });
    let probe_tracks = options.tracks || options.audio_track_limit.is_some();
    let left_tracks = probe_tracks.then(|| {
        stage("Inspect left tracks");
        tracks::inspect(&left)
    });
    let right_tracks = probe_tracks.then(|| {
        stage("Inspect right tracks");
        tracks::inspect(&right)
    });
    let audio_tracks = options.audio_track_limit.map(|limit| {
        stage("Compare decoded audio tracks");
        match (&left_tracks, &right_tracks) {
            (Some(Ok(a)), Some(Ok(b))) => audio_tracks::compare(a, b, limit),
            _ => Err(io::Error::other("audio track inventory unavailable")),
        }
    });
    let spatial = options.spatial.map(|config| {
        stage("Experimental spatial search");
        pair_search::search(&left, &right, config.cache, config.request)
    });
    stage("Revalidate source files");
    if content_identity(&left)? != before_left || content_identity(&right)? != before_right {
        return Err(io::Error::other("source changed during analysis"));
    }
    let analysis = Analysis {
        left,
        right,
        left_digest: before_left.hash_key(),
        right_digest: before_right.hash_key(),
        byte_lengths: (before_left.byte_len(), before_right.byte_len()),
        audio_track_limit: options.audio_track_limit,
        spatial_request: options.spatial.map(|config| config.request),
        exact,
        visual,
        audio,
        left_tracks,
        right_tracks,
        spatial,
        audio_tracks,
    };
    // A successfully returned probe or spatial report must be bound to
    // this same pair snapshot; failed stages remain explicit errors.
    for (probe, path, digest, bytes) in [
        (
            &analysis.left_tracks,
            &analysis.left,
            analysis.left_digest,
            analysis.byte_lengths.0,
        ),
        (
            &analysis.right_tracks,
            &analysis.right,
            analysis.right_digest,
            analysis.byte_lengths.1,
        ),
    ] {
        if let Some(Ok(inventory)) = probe
            && (inventory.path() != path
                || inventory.digest() != digest
                || inventory.byte_len() != bytes)
        {
            return Err(io::Error::other("track inventory identity mismatch"));
        }
    }
    if let Some(Ok(spatial)) = &analysis.spatial
        && (spatial.query_digest(), spatial.target_digest()) != analysis.digests()
    {
        return Err(io::Error::other("spatial evidence identity mismatch"));
    }
    Ok(analysis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pair_analysis::{ByteEvidence, Scope};
    use std::fs;

    #[test]
    fn exact_only_pair_needs_no_media_tools_and_detects_stale_sources() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.mp4");
        let b = dir.path().join("b.mp4");
        fs::write(&a, b"same bytes").unwrap();
        fs::copy(&a, &b).unwrap();
        let stages = std::sync::Mutex::new(Vec::new());
        let report = analyze_with_progress(&a, &b, Options::default(), &|event| {
            if let Progress::Stage(name) = event {
                stages.lock().unwrap().push(name);
            }
        })
        .unwrap();
        assert_eq!(
            stages.into_inner().unwrap(),
            [
                "Hash source files",
                "Exact comparison",
                "Revalidate source files"
            ]
        );
        let pair = report.pair().unwrap();
        assert!(matches!(pair.bytes, ByteEvidence::IdenticalGroup { .. }));
        assert_eq!(pair.left.visual_scope, Scope::NotAnalyzed);
        assert_eq!(pair.left.audio_scope, Scope::NotAnalyzed);
        assert!(report.track_comparison().unwrap().is_none());
        assert!(report.spatial().is_none());
        assert!(report.audio_tracks().is_none());
        fs::write(&a, b"new bytes!").unwrap();
        assert!(report.pair().is_err());
    }

    #[test]
    fn exact_snapshot_preserves_scanner_order_and_storage_identity() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.bin");
        let b = dir.path().join("b.bin");
        let link = dir.path().join("link.bin");
        fs::write(&a, b"abc").unwrap();
        fs::copy(&a, &b).unwrap();
        fs::hard_link(&a, &link).unwrap();
        for other in [&b, &link] {
            let actual = analyze(other, &a, Options::default()).unwrap();
            let expected = crate::scan_exact([other, &a]);
            let groups = &actual.exact().unwrap().groups;
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].paths, expected.groups[0].paths);
            assert_eq!(groups[0].size_bytes, expected.groups[0].size_bytes);
            assert_eq!(groups[0].distinct_files, expected.groups[0].distinct_files);
        }
        for bytes in [b"def".as_slice(), b"abcd"] {
            fs::write(&b, bytes).unwrap();
            let actual = analyze(&a, &b, Options::default()).unwrap();
            assert!(actual.exact().unwrap().groups.is_empty());
            assert!(matches!(
                actual.pair().unwrap().bytes,
                ByteEvidence::NoGroupReported
            ));
        }
        let skipped = analyze(
            &a,
            &b,
            Options {
                exact: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(skipped.exact().is_none());
        assert!(matches!(
            skipped.pair().unwrap().bytes,
            ByteEvidence::NotAnalyzed
        ));
    }

    #[test]
    fn changed_input_invalidates_prehashed_pair_before_return() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::write(&a, b"abc").unwrap();
        fs::copy(&a, &b).unwrap();
        let result = analyze_with_progress(&a, &b, Options::default(), &|event| {
            if let Progress::Stage("Exact comparison") = event {
                fs::write(&b, b"def").unwrap();
            }
        });
        assert!(result.is_err());
    }

    #[test]
    fn directories_and_same_path_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        fs::write(&path, b"file").unwrap();
        assert!(analyze(&path, &path, Options::default()).is_err());
        assert!(analyze(&path, dir.path(), Options::default()).is_err());
    }
}
