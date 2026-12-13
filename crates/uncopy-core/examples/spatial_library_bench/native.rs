//! Encode the original library fixtures, then verify every retained offset.
use super::{
    Limits, PageKey, SketchPage, SpatialFrame, TargetPage, materialize, shortlist, texture,
};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use uncopy_core::spatial_features::{
    cache::ScheduledWindow,
    library::{Candidate, Shortlist},
    library_verification::{NativeQuery, Outcome, Verdict, VerificationLimits, WindowEvidence},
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
    encode(root, file, frames, "4")?;
    let target = path(root, file);
    let decoded = ScheduledWindow::new(0.0, frames.len(), 64, 64)?.decode(&target)?;
    assert!(decoded == frames, "lossless fixture changed");
    Ok(decoded)
}

fn encode(root: &Path, file: u64, frames: &[SpatialFrame], rate: &str) -> io::Result<()> {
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
        .args(["-video_size", "64x64", "-framerate", rate, "-i"])
        .arg(&source)
        .args(["-threads", "1", "-c:v", "ffv1"])
        .arg(&target)
        .status()?;
    if !status.success() {
        return Err(io::Error::other("generated FFV1 encode failed"));
    }
    Ok(())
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

type Evidence = BTreeMap<(u64, u64), Box<WindowEvidence>>;

fn measure(
    root: &Path,
    seed: u32,
    query: &NativeQuery,
    list: &Shortlist,
    trial: (&str, usize, usize),
    reorder: Duration,
) -> io::Result<Evidence> {
    let (profile, attempts, expected) = trial;
    let limits = VerificationLimits {
        attempts,
        target_frames: 32,
    };
    let mut final_start = false;
    let mut checked = Evidence::new();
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
            if let Some(hit) = &window.refinement.best {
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
            }
            let key = (candidate.file, candidate.target_seconds.to_bits());
            assert!(checked.insert(key, window).is_none());
        },
    )?;
    let elapsed = started.elapsed();
    assert!(final_start);
    assert_eq!(stats.verified, expected);
    assert_eq!(stats.verified + stats.rejected, attempts);
    assert_eq!(stats.skipped + attempts, list.candidates.len());
    assert_eq!(stats.failed + stats.unaligned, 0);
    for key in [(1, 61.25f64.to_bits()), (26, 3.25f64.to_bits())] {
        assert_eq!(checked[&key].verdict(), Verdict::Verified);
    }
    println!(
        "{seed},{profile},{},{attempts},{},{},{},{},{},{},{},{},{},{},{}",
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
        elapsed.as_micros(),
        reorder.as_micros()
    );
    Ok(checked)
}

pub(super) fn run() -> io::Result<()> {
    println!(
        "seed,profile,retained,attempts,verified,rejected,unaligned,failed,skipped,short_windows,frames,target_decode_us,refine_us,verify_wall_us,reorder_us"
    );
    for seed in [42, 173] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let frames: Vec<_> = (0..20).map(|i| texture(seed + i)).collect();
        let frames = round_trip(root, QUERY, &frames)?;
        let query = SketchPage::extract(0.0, &frames)?;
        controls(root, seed)?;
        let keys = materialize(root, &frames, seed, true)?;
        let native = NativeQuery::decode(&path(root, QUERY), &query, 64)?;
        assert_eq!(native.query_times().len(), 20);
        let baseline = search(root, &keys, &query, 2, 36)?;
        let trial = ("baseline", 36, 5);
        let first = measure(root, seed, &native, &baseline, trial, Duration::ZERO)?;
        let mut wide = search(root, &keys, &query, 4, 112)?;
        let trial = ("wide", 112, 7);
        let all = measure(root, seed, &native, &wide, trial, Duration::ZERO)?;
        let started = Instant::now();
        wide.prioritize(&query, |key| SketchPage::load(root, key))?;
        let reorder = started.elapsed();
        let trial = ("prioritized", 12, 7);
        let limited = measure(root, seed, &native, &wide, trial, reorder)?;
        for (key, result) in first.into_iter().chain(limited) {
            assert_eq!(all[&key], result);
        }
    }
    Ok(())
}

// The hard controls are separate from the 32-file matrix. Each has one
// eligible start. Require retrieval too, so no negative passes by omission.
fn controls(root: &Path, seed: u32) -> io::Result<()> {
    let background = texture(seed + 81000);
    let sequence = |base| {
        (0..20)
            .map(|i| {
                let frame = texture(base + i);
                let mut pixels = background.pixels().to_vec();
                for y in 12..52 {
                    let row = y * 64 + 12..y * 64 + 52;
                    pixels[row.clone()].copy_from_slice(&frame.pixels()[row]);
                }
                SpatialFrame::new(64, 64, pixels).unwrap()
            })
            .collect::<Vec<_>>()
    };
    let frames = round_trip(root, 33, &sequence(seed + 82000))?;
    let query = SketchPage::extract(0.0, &frames)?;
    let native = NativeQuery::decode(&path(root, 33), &query, 64)?;
    let mut decoy = sequence(seed + 83000);
    for i in [0, 10, 19] {
        decoy[i] = frames[i].clone();
    }
    let frozen = vec![frames[0].clone(); 20];
    let mut almost = frozen.clone();
    almost[10] = frames[10].clone();
    let mut shifted = frames.clone();
    shifted.rotate_left(1);
    let rotated: Vec<_> = frames
        .iter()
        .map(|f| {
            let pixels = (0..4096)
                .map(|i| f.pixels()[(63 - i % 64) * 64 + i / 64])
                .collect();
            SpatialFrame::new(64, 64, pixels).unwrap()
        })
        .collect();
    let targets = [
        sequence(seed + 84000),
        decoy,
        frozen,
        almost,
        shifted,
        rotated,
    ];
    let mut keys = Vec::new();
    for (i, target) in targets.iter().enumerate() {
        let file = 34 + i as u64;
        let decoded = round_trip(root, file, target)?;
        let page = SketchPage::extract(0.0, &decoded)?;
        page.save(root)?;
        keys.push((file, page.key()));
    }
    let mut list = search(root, &keys, &query, 1, 6)?;
    assert_eq!(list.candidates.len(), 6);
    list.prioritize(&query, |key| SketchPage::load(root, key))?;
    let limits = VerificationLimits {
        attempts: 6,
        target_frames: 48,
    };
    let stats = native.verify(
        &list,
        limits,
        |file| Ok(path(root, file)),
        |candidate, outcome| {
            let Outcome::Checked(window) = outcome else {
                panic!("unexpected failure on control {}", candidate.file);
            };
            eprintln!("control={} outcome={:?}", candidate.file, window.verdict());
            if candidate.file == 39 {
                let hit = window.refinement.best.expect("missed rotation");
                assert!(hit.model.a.abs() < 0.05 && (hit.model.b - 1.0).abs() < 0.05);
                assert!((hit.model.tx - 63.0).abs() < 1.0 && hit.model.ty.abs() < 1.0);
            } else {
                assert_eq!(window.verdict(), Verdict::Rejected);
            }
        },
    )?;
    assert_eq!((stats.verified, stats.rejected), (1, 5));

    // Repeat every native frame twice. The short decode budget cannot cover
    // the query. A larger budget should expose multiple valid assignments.
    let doubled: Vec<_> = frames.iter().flat_map(|f| [f.clone(), f.clone()]).collect();
    encode(root, 40, &doubled, "8")?;
    let scheduled = ScheduledWindow::new(0.0, 20, 64, 20)?.decode(&path(root, 40))?;
    assert!(scheduled == frames);
    let page = SketchPage::extract(0.0, &scheduled)?;
    page.save(root)?;
    let mut repeated = search(root, &[(40, page.key())], &query, 1, 1)?;
    let limited = VerificationLimits {
        attempts: 1,
        target_frames: 24,
    };
    let short = native.verify(&repeated, limited, |id| Ok(path(root, id)), |_, _| {})?;
    assert_eq!((short.unaligned, short.rejected), (1, 0));
    // A missing file before a good one must not erase the later result.
    let mut missing = repeated.candidates[0].clone();
    missing.file = 41;
    repeated.candidates.insert(0, missing);
    let complete = native.verify(
        &repeated,
        limits,
        |file| Ok(path(root, file)),
        |candidate, outcome| match outcome {
            Outcome::DecodeFailed(_) => assert_eq!(candidate.file, 41),
            Outcome::Checked(window) => {
                let hit = window.refinement.best.unwrap();
                assert_eq!(candidate.file, 40);
                assert!(hit.strict_passing_alignments >= 2);
            }
            _ => panic!("unexpected outcome"),
        },
    )?;
    assert_eq!((complete.failed, complete.verified), (1, 1));
    Ok(())
}
