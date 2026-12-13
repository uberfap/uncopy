//! Encode the original library fixtures, then verify every retained offset.
use super::{
    Limits, PageKey, SketchPage, SpatialFrame, TargetPage, materialize, shortlist, texture,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};
use uncopy_core::spatial_features::{
    cache::ScheduledWindow,
    library::{Candidate, Shortlist},
    library_verification::{NativeQuery, Outcome, Verdict, VerificationLimits},
};

const QUERY: u64 = 32;

fn path(root: &Path, file: u64) -> PathBuf {
    root.join(format!("{file}.mkv"))
}

pub(super) fn round_trip(
    root: &Path,
    file: u64,
    frames: &[SpatialFrame],
) -> io::Result<Vec<SpatialFrame>> {
    let source = root.join("frames.gray");
    let pixels: Vec<_> = frames
        .iter()
        .flat_map(|f| f.pixels().iter().copied())
        .collect();
    fs::write(&source, pixels)?;
    let target = path(root, file);
    let status = Command::new("ffmpeg")
        .args([
            "-nostdin", "-v", "error", "-f", "rawvideo", "-pix_fmt", "gray",
        ])
        .args(["-video_size", "64x64", "-framerate", "4", "-i"])
        .arg(&source)
        .args(["-threads", "1", "-c:v", "ffv1"])
        .arg(&target)
        .status()?;
    if !status.success() {
        return Err(io::Error::other("generated FFV1 encode failed"));
    }
    let decoded = ScheduledWindow::new(0.0, frames.len(), 64, 64)?.decode(&target)?;
    assert!(decoded == frames, "lossless fixture changed");
    Ok(decoded)
}

fn known(candidate: &Candidate) -> bool {
    let i = (candidate.target_seconds * 4.0) as usize;
    matches!(
        (candidate.file, i),
        (1, 245 | 460) | (9, 0 | 24 | 48 | 72) | (26, 13)
    )
}

fn search(
    root: &Path,
    keys: &[(u64, PageKey)],
    query: &SketchPage,
    per_file: usize,
    global: usize,
) -> io::Result<Shortlist> {
    let pages = keys.iter().map(|&(file, key)| {
        Ok(TargetPage {
            file,
            page: SketchPage::load(root, key)?,
        })
    });
    let limits = Limits {
        shard_pages: 8,
        per_file,
        global,
        workers: 3,
    };
    Ok(shortlist(query, pages, limits)?.0)
}

fn measure(
    root: &Path,
    seed: u32,
    query: &NativeQuery,
    list: &Shortlist,
    profile: &str,
    attempts: usize,
    expected: usize,
) -> io::Result<()> {
    let limits = VerificationLimits {
        attempts,
        target_frames: 32,
    };
    let mut final_start = false;
    let mut verified = Vec::new();
    let started = Instant::now();
    let stats = query.verify(
        list,
        limits,
        |file| Ok(path(root, file)),
        |candidate, outcome| {
            let window = match outcome {
                Outcome::Checked(window) => window,
                Outcome::BudgetSkipped => return,
                other => panic!("unexpected verification failure {candidate:?} {other:?}"),
            };
            let positive = known(candidate);
            assert_eq!(
                window.verdict() == Verdict::Verified,
                positive,
                "{candidate:?}"
            );
            if let Some(hit) = window.refinement.best {
                let t = candidate.target_seconds;
                assert!((hit.refinement.offset_seconds - t).abs() < 0.001);
                assert!(hit.refinement.sequence.accepted);
                assert_eq!(hit.refinement.sequence.contradictory_transitions, 0);
                assert_eq!(hit.refinement.paired_target_indices.len(), 20);
                for (i, &j) in hit.refinement.paired_target_indices.iter().enumerate() {
                    let pts = window.target_times[j];
                    let scale = pts.time_base_num as f64 / pts.time_base_den as f64;
                    let seconds = pts.pts as f64 * scale;
                    assert_eq!(seconds, t + i as f64 * 0.25);
                }
                if candidate.file == 1 && t == 115.0 {
                    final_start = true;
                    assert_eq!(window.target_times.len(), 20);
                }
                verified.push((candidate.file, t));
            }
        },
    )?;
    let elapsed = started.elapsed();
    assert!(final_start);
    assert_eq!(stats.verified, expected);
    assert_eq!(stats.verified + stats.rejected, attempts);
    assert_eq!(stats.skipped + attempts, list.candidates.len());
    assert_eq!(stats.failed + stats.unaligned, 0);
    assert!(verified.contains(&(1, 61.25)) && verified.contains(&(26, 3.25)));
    println!(
        "{seed},{profile},{},{attempts},{},{},{},{},{},{},{},{},{},{}",
        list.candidates.len(),
        stats.verified,
        stats.rejected,
        stats.unaligned,
        stats.failed,
        stats.skipped,
        stats.shorter_windows,
        stats.target_frames,
        stats.target_decode.as_micros(),
        stats.refinement.as_micros(),
        elapsed.as_micros()
    );
    Ok(())
}

pub(super) fn run() -> io::Result<()> {
    println!(
        "seed,profile,retained,attempts,verified,rejected,unaligned,failed,skipped,short_windows,frames,target_decode_us,refine_us,verify_wall_us"
    );
    for seed in [42, 173] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let frames: Vec<_> = (0..20).map(|i| texture(seed + i)).collect();
        let frames = round_trip(root, QUERY, &frames)?;
        let query = SketchPage::extract(0.0, &frames)?;
        let keys = materialize(root, &frames, seed, true)?;
        let native = NativeQuery::decode(&path(root, QUERY), &query, 64)?;
        assert_eq!(native.query_times().len(), 20);
        let baseline = search(root, &keys, &query, 2, 36)?;
        measure(root, seed, &native, &baseline, "baseline", 36, 5)?;
        let mut wide = search(root, &keys, &query, 4, 112)?;
        measure(root, seed, &native, &wide, "wide", 112, 7)?;
        let started = Instant::now();
        wide.prioritize(&query, |key| SketchPage::load(root, key))?;
        let reorder = started.elapsed();
        eprintln!("seed={seed} reorder_us={}", reorder.as_micros());
        measure(root, seed, &native, &wide, "prioritized", 12, 7)?;
    }
    Ok(())
}
