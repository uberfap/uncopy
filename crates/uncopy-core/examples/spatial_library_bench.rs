//! Generated page-stream stress test. Pass --native for encoded verification.
#[path = "spatial_library_bench/native.rs"]
mod native;

use std::{io, path::Path, time::Instant};
use uncopy_core::spatial_features::{
    SpatialFrame,
    library::{Limits, TargetPage, shortlist},
    sketches::{PageKey, SketchPage},
};

fn texture(mut seed: u32) -> SpatialFrame {
    let pixels = (0..4096)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        })
        .collect();
    SpatialFrame::new(64, 64, pixels).unwrap()
}

fn materialize(
    root: &Path,
    query: &[SpatialFrame],
    seed: u32,
    encoded: bool,
) -> io::Result<Vec<(u64, PageKey)>> {
    let mut keys = Vec::new();
    for file in 0..32u32 {
        let count = if file == 1 { 480 } else { 96 };
        let mut frames: Vec<_> = (0..count)
            .map(|i| texture(seed + 1000 * (file + 1) + i))
            .collect();
        match file {
            1 => {
                // Both the page seam and the last possible start.
                frames[245..265].clone_from_slice(query);
                frames[460..].clone_from_slice(query);
            }
            9 => {
                for start in [0, 24, 48, 72] {
                    frames[start..start + 20].clone_from_slice(query);
                }
            }
            26 => frames[13..33].clone_from_slice(query),
            _ if file % 8 == 3 => frames.fill(texture(seed + 50000 + file)),
            _ if file % 8 == 5 => {
                // One copied frame amid independent changes.
                frames[31] = query[10].clone();
            }
            _ => {}
        }
        if encoded {
            frames = native::round_trip(root, u64::from(file), &frames)?;
        }
        let mut start = 0;
        while start + query.len() <= frames.len() {
            let end = frames.len().min(start + 256);
            let page = SketchPage::extract(start as f64 * 0.25, &frames[start..end])?;
            page.save(root)?;
            keys.push((u64::from(file), page.key()));
            start = end - query.len() + 1;
        }
    }
    Ok(keys)
}

fn main() -> io::Result<()> {
    if std::env::args_os().nth(1).is_some_and(|s| s == "--native") {
        return native::run();
    }
    println!(
        "seed,files,pages,shard_pages,workers,shards,eligible,supported,per_file_omitted,global_omitted,suppressed_buckets,peak_postings,retained,known_retained,prepare_us,index_us,vote_us,search_wall_us"
    );
    for seed in [42, 173] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let frames: Vec<_> = (0..20).map(|i| texture(seed + i)).collect();
        let query = SketchPage::extract(0.0, &frames)?;
        let started = Instant::now();
        let keys = materialize(root, &frames, seed, false)?;
        let prepare = started.elapsed();
        for shard_pages in [2, 8] {
            let mut reference = None;
            for workers in [1, 3] {
                let started = Instant::now();
                let pages = keys.iter().map(|&(file, key)| {
                    Ok(TargetPage {
                        file,
                        page: SketchPage::load(root, key)?,
                    })
                });
                let limits = Limits {
                    shard_pages,
                    per_file: 2,
                    global: 36,
                    workers,
                };
                let (report, times) = shortlist(&query, pages, limits)?;
                let wall = started.elapsed();
                if let Some(expected) = &reference {
                    assert_eq!(&report, expected);
                }
                let retained = &report.candidates;
                let found = |file, start: usize| {
                    let time = start as f64 * 0.25;
                    retained
                        .iter()
                        .any(|c| c.file == file && c.target_seconds == time)
                };
                assert!(found(1, 245) && found(1, 460) && found(26, 13));
                let repeats = [0, 24, 48, 72].map(|i| found(9, i));
                assert_eq!(repeats.into_iter().filter(|&hit| hit).count(), 2);
                assert!(report.omitted_per_file > 0 && report.omitted_global > 0);
                assert!(report.suppressed_buckets > 0);
                assert_eq!(report.eligible_starts, 31 * 77 + 461);
                assert_eq!(
                    report.supported_starts,
                    retained.len() + report.omitted_per_file + report.omitted_global
                );
                println!(
                    "{seed},32,{},{shard_pages},{workers},{},{},{},{},{},{},{},{},5,{},{},{},{}",
                    report.pages,
                    report.shards,
                    report.eligible_starts,
                    report.supported_starts,
                    report.omitted_per_file,
                    report.omitted_global,
                    report.suppressed_buckets,
                    report.peak_stored_postings,
                    retained.len(),
                    prepare.as_micros(),
                    times.index.as_micros(),
                    times.retrieval.as_micros(),
                    wall.as_micros()
                );
                reference = Some(report);
            }
        }
    }
    Ok(())
}
